//! Write cost of the store, in the shape of the runs of the requirement note: create, then overwrite with uniform
//! and skewed keys, with a cache larger than the tree and with a cache a quarter of it.
//!
//! It runs on the simulated device, which is memory: updates per second show CPU cost only. The bytes and the page
//! reads per update do not depend on the device.
//!
//! `cargo run --release -p bt-kv --example bench`

use bt_io::sim::{Executor, Rng, SimClock, SimDevice};
use bt_kv::{Config, Stats, Store};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const OBJECTS: u64 = 200_000;
const UPDATES: u64 = 200_000;
/// A 4 KiB overwrite in the reference store changes about three records of about this size together.
const VALUE: usize = 200;

fn key(kind: u8, id: u64) -> [u8; 9] {
    let mut k = [kind; 9];
    k[1..].copy_from_slice(&id.to_be_bytes());
    k
}

/// Run `updates` commits of three puts each from eight tasks, with the background task. `pick` chooses the object.
fn run(store: &Store<Rc<SimDevice>>, updates: u64, pick: &dyn Fn(&mut Rng) -> u64) -> (Stats, f64, u64) {
    let clock = SimClock::new();
    clock.set_auto_advance(true);
    let before = store.stats();
    let payload = Cell::new(0u64);
    let left = Cell::new(8);
    let start = Instant::now();
    let mut ex = Executor::new(1);
    ex.spawn(store.run(&clock));
    for task in 0..8 {
        let (payload, left) = (&payload, &left);
        ex.spawn(async move {
            let mut rng = Rng::new(task);
            for _ in 0..updates / 8 {
                let id = pick(&mut rng);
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
        });
    }
    ex.run();
    drop(ex);
    let (after, secs) = (store.stats(), start.elapsed().as_secs_f64());
    let d = Stats {
        freeze_max_micros: after.freeze_max_micros,
        page_reads: after.page_reads - before.page_reads,
        tree_bytes: after.tree_bytes - before.tree_bytes,
        log_bytes: after.log_bytes - before.log_bytes,
    };
    (d, secs, payload.get())
}

fn main() {
    // the cap of the delta chains in MiB: `BT_DELTA_CAP_MB=0` turns leaf deltas off
    let cap_mb: usize = std::env::var("BT_DELTA_CAP_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16);
    eprintln!("delta cap: {cap_mb} MiB");
    println!("| Run | Cache | Updates/s (CPU only) | Payload B | Log B | Tree B | Tree / payload | Page reads |");
    println!("|---|---|---|---|---|---|---|---|");
    // a rank with most of the weight on a small part of the objects
    let skew =
        |rng: &mut Rng| ((rng.below(1 << 20) as f64 / (1u64 << 20) as f64).powi(8) * OBJECTS as f64) as u64 % OBJECTS;
    let uniform = |rng: &mut Rng| rng.below(OBJECTS);
    for (label, cache_pages) in [("larger than the tree", 1 << 16), ("a quarter of the tree", 0)] {
        let dev = Rc::new(SimDevice::new(4096, 1 << 19, 0));
        let mut cfg = Config {
            page_size: 8192,
            cache_pages: 1 << 16,
            delta_cap: cap_mb << 20,
            log_blocks: 1 << 14,
            id: 1,
            checkpoint_interval: Duration::from_secs(5),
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
        {
            let store = bt_io::sim::block_on(Store::create(dev.clone(), cfg)).unwrap();
            if cache_pages != 0 {
                report("Create", run(&store, OBJECTS, &create), OBJECTS);
            } else {
                run(&store, OBJECTS, &create);
            }
        }
        if cache_pages == 0 {
            // size the cache from the tree as it is: a quarter of its pages
            let store = bt_io::sim::block_on(Store::open(dev.clone(), cfg, |_, _| {})).unwrap();
            bt_io::sim::block_on(store.check()).unwrap();
            let pages = (1u64 << 18) - store.free_pages();
            cfg.cache_pages = (pages / 4).max(64) as usize;
        }
        let store = bt_io::sim::block_on(Store::open(dev, cfg, |_, _| {})).unwrap();
        report("Overwrite, uniform", run(&store, UPDATES, &uniform), UPDATES);
        report("Overwrite, skewed", run(&store, UPDATES, &skew), UPDATES);
        eprintln!(
            "  delta pages, chain bytes, chains not folded: {:?}; longest freeze: {} us",
            store.delta_stats(),
            store.stats().freeze_max_micros
        );
    }
}
