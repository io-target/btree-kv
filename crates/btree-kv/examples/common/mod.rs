//! The write-cost benchmark, for any device and executor: `bench.rs` runs it in memory, `bench_uring.rs` on a drive.

use btree_kv::io::sim::Rng;
use btree_kv::io::{Clock, Device};
use btree_kv::kv::{Config, Stats, Store};
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

const OBJECTS: u64 = 200_000;
const UPDATES: u64 = 200_000;
/// A 4 KiB overwrite in the reference store changes about three records of about this size together.
const VALUE: usize = 200;
/// The device: 2 GiB of 4 KiB blocks.
pub const BLOCK: u32 = 4096;
/// Blocks of a store of 2 GiB, the default size.
pub const BLOCKS: u64 = 1 << 19;

/// Blocks of the device: `BT_STORE_GB` gibibytes, or [`BLOCKS`]. A larger device has a larger bitmap, which is what
/// this is for: the data of the benchmark does not grow with it.
pub fn blocks() -> u64 {
    let gb = std::env::var("BT_STORE_GB").ok().and_then(|v| v.parse::<u64>().ok());
    gb.filter(|&gb| gb > 0)
        .map_or(BLOCKS, |gb| gb << 30 >> BLOCK.trailing_zeros())
}

/// A number from the environment, or `default`.
fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

pub type Task<'a> = Pin<Box<dyn Future<Output = ()> + 'a>>;

/// What runs the tasks of the benchmark: the test executor on the simulated device, one that waits for the kernel on a
/// real one.
pub trait Runner {
    type Clock: Clock;
    fn clock(&self) -> Self::Clock;
    /// Run the tasks until all are done.
    fn run(&self, tasks: Vec<Task<'_>>);
    fn block_on<T>(&self, f: impl Future<Output = T>) -> T;
}

fn key(kind: u8, id: u64) -> [u8; 9] {
    let mut k = [kind; 9];
    k[1..].copy_from_slice(&id.to_be_bytes());
    k
}

/// Tasks that commit at the same time: `BT_TASKS`, 8 if it is not set. On a device, each commit waits for a log write,
/// so this is what lets commits share one.
fn tasks() -> u64 {
    std::env::var("BT_TASKS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(8)
}

/// `BT_WORKLOAD=osd`: each commit is shaped like a metadata-only transaction of the reference store, as its tree sees
/// it (traced with `bpftrace`: the number of gets, puts and deletes, and the lengths of their keys and values). The
/// default is three puts of [`VALUE`] bytes.
fn osd() -> bool {
    std::env::var("BT_WORKLOAD").is_ok_and(|v| v == "osd")
}

/// Objects to create: `BT_OBJECTS`, or [`OBJECTS`]. With many more the device of [`BLOCKS`] blocks is too small.
fn objects() -> u64 {
    std::env::var("BT_OBJECTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(OBJECTS)
}

/// Commits in each measured run: `BT_UPDATES`, or [`UPDATES`].
fn updates() -> u64 {
    std::env::var("BT_UPDATES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(UPDATES)
}

/// The objects of the `osd` workload are spread over this many groups, each with its own log of changes.
const GROUPS: u64 = 32;
/// A group keeps this many entries of its log; an update adds one and removes the oldest.
const LOG_KEPT: u64 = 300;

/// A key of `N` bytes: the kind, then `id`, then filler. `N` is at least 9.
fn long_key<const N: usize>(kind: u8, id: u64) -> [u8; N] {
    let mut k = [kind; N];
    k[1..9].copy_from_slice(&id.to_be_bytes());
    k
}

/// The key of an object's name, 88 bytes: names sort by a hash, so objects made one after the other are far apart.
fn name_key(id: u64) -> [u8; 88] {
    let h = id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    long_key(b'n', h ^ (h >> 29))
}

/// The key of entry `seq` in the log of `group`, 34 bytes.
fn log_key(group: u64, seq: u64) -> [u8; 34] {
    let mut k = [b'0'; 34];
    k[0] = b'l';
    k[1] = group as u8;
    k[2..10].copy_from_slice(&seq.to_be_bytes());
    k
}

/// One transaction of the `osd` workload on object `id`. The reads come first, as a store reads what it is about to
/// change. `create`: the object is new, so its name and the counters of its group are written too.
async fn osd_txn<D: Device + Clone>(store: &Store<D>, id: u64, seq: u64, create: bool) -> u64 {
    let group = id % GROUPS;
    let (name, node, ext) = (name_key(id), long_key::<11>(b'o', id), long_key::<17>(b'x', id));
    let stat = long_key::<10>(b'p', group);
    let found = store.get_with(&name, |_| ()).await.unwrap().is_some();
    assert_eq!(found, !create);
    store.get_with(&stat, |_| ()).await.unwrap();
    for _ in 0..2 {
        store.get_with(&node, |_| ()).await.unwrap();
        store.get_with(&ext, |_| ()).await.unwrap();
    }
    let mut b = store.batch(&[]);
    b.put(&node, &[b'o'; 251]).put(&ext, &[b'x'; 33]);
    if create {
        b.put(&name, &id.to_be_bytes())
            .put(&long_key::<15>(b'q', group), &[b'q'; 29])
            .put(&stat, &[b'p'; 13]);
    } else {
        b.put(&log_key(group, seq), &[b'l'; 181]);
        if seq >= LOG_KEPT {
            b.del(&log_key(group, seq - LOG_KEPT));
        }
    }
    let len = b.as_bytes().len() as u64;
    store.commit(b).await.unwrap();
    len
}

/// Run `updates` commits from [`tasks`] tasks, with the background task. `pick` chooses the object; `create`: the
/// objects are new (only the `osd` workload does something else for them).
fn run<D: Device + Clone>(
    store: &Store<D>,
    runner: &impl Runner,
    updates: u64,
    create: bool,
    pick: &dyn Fn(&mut Rng) -> u64,
) -> (Stats, f64, u64) {
    let osd = osd();
    let seqs = std::cell::RefCell::new(vec![0u64; GROUPS as usize]);
    let clock = runner.clock();
    let before = store.stats();
    let payload = Cell::new(0u64);
    let count = tasks();
    let left = Cell::new(count);
    let start = Instant::now();
    let mut tasks: Vec<Task<'_>> = vec![Box::pin(store.run(&clock))];
    for task in 0..count {
        let (payload, left, seqs) = (&payload, &left, &seqs);
        tasks.push(Box::pin(async move {
            let mut rng = Rng::new(task);
            for _ in 0..updates / count {
                let id = pick(&mut rng);
                if osd {
                    let seq = {
                        let seq = &mut seqs.borrow_mut()[(id % GROUPS) as usize];
                        *seq += 1;
                        *seq - 1
                    };
                    let len = osd_txn(store, id, seq, create).await;
                    payload.set(payload.get() + len);
                    continue;
                }
                let mut b = store.batch(&[]);
                for kind in *b"aeo" {
                    b.put(&key(kind, id), &[kind; VALUE]);
                }
                payload.set(payload.get() + b.as_bytes().len() as u64);
                store.commit(b).await.unwrap();
            }
            left.set(left.get() - 1);
            if left.get() == 0 {
                store.checkpoint().await.unwrap();
                store.stop();
            }
        }));
    }
    runner.run(tasks);
    let (after, secs) = (store.stats(), start.elapsed().as_secs_f64());
    let d = Stats {
        freeze_max_micros: after.freeze_max_micros,
        page_reads: after.page_reads - before.page_reads,
        tree_bytes: after.tree_bytes - before.tree_bytes,
        log_bytes: after.log_bytes - before.log_bytes,
    };
    (d, secs, payload.get())
}

/// The whole benchmark. `make` gives a fresh, empty device of [`BLOCKS`] blocks and what runs tasks on it; it is
/// called once for each cache size. `rate`: the heading of the updates-per-second column.
pub fn bench<D: Device + Clone, R: Runner>(rate: &str, make: impl Fn() -> (D, R)) {
    // the cap of the delta chains in MiB: `BT_DELTA_CAP_MB=0` turns leaf deltas off
    let cap_mb: usize = std::env::var("BT_DELTA_CAP_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16);
    // bytes of a tree page: `BT_PAGE_SIZE`, 8192 if it is not set. The cache keeps its size in bytes.
    let page_size: usize = std::env::var("BT_PAGE_SIZE")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&v| v > 0)
        .unwrap_or(8192);
    let large_cache = (1usize << 16) * 8192 / page_size;
    eprintln!("delta cap: {cap_mb} MiB, {} tasks, pages of {page_size} bytes", tasks());
    println!("| Run | Cache | {rate} | Payload B | Log B | Tree B | Tree / payload | Page reads |");
    println!("|---|---|---|---|---|---|---|---|");
    // a rank with most of the weight on a small part of the objects
    let skew = |rng: &mut Rng| {
        ((rng.below(1 << 20) as f64 / (1u64 << 20) as f64).powi(8) * objects() as f64) as u64 % objects()
    };
    let uniform = |rng: &mut Rng| rng.below(objects());
    for (label, cache_pages) in [("larger than the tree", large_cache), ("a quarter of the tree", 0)] {
        let (dev, runner) = make();
        let phase = Cell::new(Instant::now());
        // where the time of the whole run goes, the parts that are not measured as updates included
        let lap = |what: &str| {
            eprintln!(
                "  [{what}: {:.1} s]",
                phase.replace(Instant::now()).elapsed().as_secs_f64()
            )
        };
        let mut cfg = Config {
            page_size,
            cache_pages: large_cache,
            delta_cap: cap_mb << 20,
            // `BT_LOG_MB`: the log ring in MiB
            log_blocks: env_or("BT_LOG_MB", 64u64) << 20 >> BLOCK.trailing_zeros(),
            id: 1,
            checkpoint_interval: Duration::from_secs(env_or("BT_CKPT_SECS", 5u64)),
            // `BT_CKPT_LOG_PCT`, `BT_CKPT_DIRTY_PCT`: the shares of the log and of the cache that start a checkpoint
            checkpoint_log_percent: env_or("BT_CKPT_LOG_PCT", Config::LOG_SHARE),
            checkpoint_dirty_percent: env_or("BT_CKPT_DIRTY_PCT", Config::DIRTY_SHARE),
        };
        let next = Cell::new(0);
        let create = |_: &mut Rng| {
            next.set(next.get() + 1);
            next.get() - 1
        };
        let report = |name: &str, (d, secs, payload): (Stats, f64, u64), n: u64| {
            let per = |x: u64| x / n;
            let ratio = d.tree_bytes as f64 / payload as f64;
            let reads = d.page_reads as f64 / n as f64;
            let rate = n as f64 / secs / 1000.0;
            let (p, l, t) = (per(payload), per(d.log_bytes), per(d.tree_bytes));
            println!("| {name} | {label} | {rate:.0} K | {p} | {l} | {t} | {ratio:.1} | {reads:.2} |");
        };
        let empty = {
            let store = runner.block_on(Store::create(dev.clone(), cfg)).unwrap();
            let empty = store.free_pages();
            if cache_pages != 0 {
                report("Create", run(&store, &runner, objects(), true, &create), objects());
            } else {
                run(&store, &runner, objects(), true, &create);
            }
            empty
        };
        lap("create");
        // `BT_CREATE_ONLY`: stop here, to profile the create run alone
        if std::env::var("BT_CREATE_ONLY").is_ok() {
            return;
        }
        if cache_pages == 0 {
            // size the cache from the tree as it is: a quarter of its pages
            let store = runner.block_on(Store::open(dev.clone(), cfg, |_, _| {})).unwrap();
            // `BT_CACHE_PAGES` sets the size instead, to compare two builds whose trees differ in size
            let quarter = ((empty - store.free_pages()) / 4).max(64) as usize;
            cfg.cache_pages = std::env::var("BT_CACHE_PAGES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(quarter);
            eprintln!(
                "  cache: {} pages, the tree has {}",
                cfg.cache_pages,
                empty - store.free_pages()
            );
            lap("open");
        }
        let store = runner.block_on(Store::open(dev, cfg, |_, _| {})).unwrap();
        lap("open");
        report(
            "Overwrite, uniform",
            run(&store, &runner, updates(), false, &uniform),
            updates(),
        );
        lap("uniform");
        report(
            "Overwrite, skewed",
            run(&store, &runner, updates(), false, &skew),
            updates(),
        );
        lap("skewed");
        eprintln!(
            "  delta pages, chain bytes, chains not folded: {:?}; longest freeze: {} us",
            store.delta_stats(),
            store.stats().freeze_max_micros
        );
    }
}
