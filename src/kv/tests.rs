use super::*;
use crate::io::sim::{Executor, Rng, SimDevice, block_on, poll_once};
use crate::io::{Geometry, IoResult};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;
use tape::Taped;

mod tape;

type Model = BTreeMap<Vec<u8>, Vec<u8>>;
type Dev = Rc<Taped>;

const CFG: Config = Config {
    page_size: 4096,
    cache_pages: 4096,
    delta_cap: 16 << 20,
    log_blocks: 2048,
    id: 1,
    checkpoint_interval: Duration::from_secs(5),
    checkpoint_log_percent: Config::LOG_SHARE,
    checkpoint_dirty_percent: Config::DIRTY_SHARE,
};

fn dev(seed: u64) -> Dev {
    Rc::new(Taped::new(SimDevice::new(512, 1 << 17, seed)))
}

fn create(d: &Dev) -> Store<Dev> {
    block_on(Store::create(d.clone(), CFG)).unwrap()
}

fn open(d: &Dev) -> Store<Dev> {
    d.opening();
    let s = block_on(Store::open(d.clone(), CFG, |_, _| {})).unwrap();
    d.opened(&s);
    s
}

/// Commit, and put it on the tape of the device.
async fn commit(d: &Dev, s: &Store<Dev>, b: Batch) -> Result<Lsn> {
    let lsn = s.commit_with(b, |lsn| d.applied(lsn)).await?;
    d.returned(lsn);
    Ok(lsn)
}

fn key(n: u64) -> Vec<u8> {
    format!("key{n:06}").into_bytes()
}

/// A random batch, applied to `model` too.
fn batch(s: &Store<Dev>, rng: &mut Rng, model: &mut Model, keys: u64) -> Batch {
    let mut b = s.batch(&[]);
    for _ in 0..1 + rng.below(6) {
        let k = key(rng.below(keys));
        if rng.below(4) == 0 {
            b.del(&k);
            model.remove(&k);
        } else {
            let v = rng.bytes_below(600);
            b.put(&k, &v);
            model.insert(k, v);
        }
    }
    b
}

fn assert_same(s: &Store<Dev>, model: &Model) {
    assert_eq!(block_on(s.check()), Ok(model.len()));
    let mut got = Model::new();
    let all = |k: &[u8], v: &[u8]| {
        got.insert(k.to_vec(), v.to_vec());
        ControlFlow::Continue(())
    };
    block_on(s.scan(&mut Cursor::new(b"", None), all)).unwrap();
    assert_eq!(&got, model);
}

#[test]
fn a_committed_batch_survives_a_restart_without_a_checkpoint() {
    let d = dev(1);
    let s = create(&d);
    let (mut rng, mut model) = (Rng::new(1), Model::new());
    for n in 1..=200 {
        let b = batch(&s, &mut rng, &mut model, 300);
        assert_eq!(block_on(s.commit(b)), Ok(n));
    }
    assert_eq!(s.checkpointed_lsn(), 0);
    assert_same(&open(&Rc::new(d.restart())), &model);
}

#[test]
fn a_checkpoint_lets_the_log_forget_and_recovery_replays_only_what_is_after_it() {
    let d = dev(1);
    let s = create(&d);
    let (mut rng, mut model) = (Rng::new(2), Model::new());
    for _ in 0..300 {
        let b = batch(&s, &mut rng, &mut model, 300);
        block_on(s.commit(b)).unwrap();
    }
    let used = CFG.log_blocks - s.log_free_blocks();
    block_on(s.checkpoint()).unwrap();
    assert_eq!(s.checkpointed_lsn(), 300);
    assert!(s.log_free_blocks() > CFG.log_blocks - used / 10, "the log was released");
    for n in 0..7u8 {
        let mut b = s.batch(&[n]);
        b.put(b"after", &[n]);
        model.insert(b"after".to_vec(), vec![n]);
        block_on(s.commit(b)).unwrap();
    }
    let mut replayed = Vec::new();
    let again = block_on(Store::open(d.clone(), CFG, |lsn, payload| {
        replayed.push((lsn, payload.to_vec()))
    }))
    .unwrap();
    let want: Vec<_> = (0..7u8).map(|n| (301 + u64::from(n), vec![n])).collect();
    assert_eq!(
        replayed, want,
        "the hook gets the payload of each replayed batch, in order"
    );
    assert_same(&again, &model);
    assert_eq!(again.last_lsn(), 307);
}

#[test]
fn a_batch_is_visible_before_it_is_durable() {
    let d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    let mut commit = std::pin::pin!(s.commit(b));
    assert!(poll_once(commit.as_mut()).is_none(), "the log write is in flight");
    // another task reads it already
    assert_eq!(block_on(s.get(b"k")).unwrap().as_deref(), Some(&b"v"[..]));
    assert_eq!(s.last_lsn(), 1);
    // a crash now loses it: it was never durable
    assert_eq!(block_on(open(&Rc::new(d.restart())).get(b"k")), Ok(None));
    // a reader that must not show it early waits
    let mut wait = std::pin::pin!(s.durable(1));
    assert!(poll_once(wait.as_mut()).is_none());
    assert_eq!(block_on(commit), Ok(1));
    assert_eq!(block_on(wait), Ok(()));
    assert_eq!(
        block_on(open(&Rc::new(d.restart())).get(b"k")).unwrap().as_deref(),
        Some(&b"v"[..])
    );
}

#[test]
fn a_check_after_a_failed_log_write_fails() {
    let d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"k1", b"v");
    d.crash_at_write(1);
    assert!(matches!(block_on(s.commit(b)), Err(Error::Io(_))));
    assert_eq!(block_on(s.check()), Err(Error::Poisoned), "`k1` is not durable");
}

/// A store where the commit of `k1` returned, and the commit of `k2` was dropped while it wrote the log.
fn with_a_dropped_commit(d: &Dev) -> Store<Dev> {
    let s = create(d);
    let mut b = s.batch(&[]);
    b.put(b"k1", b"v");
    assert_eq!(block_on(s.commit(b)), Ok(1));
    let mut b = s.batch(&[]);
    b.put(b"k2", b"v");
    let mut commit = Box::pin(s.commit(b));
    assert!(poll_once(commit.as_mut()).is_none(), "the log write is in flight");
    drop(commit);
    s
}

#[test]
fn a_commit_that_is_dropped_at_its_log_write_poisons_the_store() {
    let d = dev(1);
    let s = with_a_dropped_commit(&d);
    let mut b = s.batch(&[]);
    b.put(b"k3", b"v");
    assert_eq!(block_on(s.commit(b)), Err(Error::Poisoned), "a later commit ends");
    assert_eq!(block_on(s.durable(2)), Err(Error::Poisoned));
    // `k2` is in the tree and will never be durable
    assert_eq!(block_on(s.get(b"k2")), Err(Error::Poisoned));
    assert_eq!(block_on(s.check()), Err(Error::Poisoned));
}

#[test]
fn a_checkpoint_after_a_dropped_log_write_fails() {
    let s = with_a_dropped_commit(&dev(1));
    assert_eq!(block_on(s.checkpoint()), Err(Error::Poisoned), "it ends");
}

#[test]
fn a_checkpoint_that_waits_for_a_dropped_log_write_fails() {
    let d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"k1", b"v");
    let mut commit = Box::pin(s.commit(b));
    assert!(poll_once(commit.as_mut()).is_none(), "the log write is in flight");
    let mut checkpoint = std::pin::pin!(s.checkpoint());
    for _ in 0..100 {
        assert!(poll_once(checkpoint.as_mut()).is_none(), "it waits for that write");
    }
    drop(commit);
    assert!(matches!(block_on(checkpoint), Err(Error::Io(_))), "it is woken");
    assert_eq!(block_on(s.checkpoint()), Err(Error::Poisoned));
}

#[test]
fn a_commit_that_waits_for_a_dropped_log_write_fails() {
    let d = dev(1);
    let s = create(&d);
    let batch = |k: &[u8]| {
        let mut b = s.batch(&[]);
        b.put(k, b"v");
        b
    };
    let mut first = Box::pin(s.commit(batch(b"k1")));
    assert!(poll_once(first.as_mut()).is_none(), "the log write is in flight");
    let mut second = std::pin::pin!(s.commit(batch(b"k2")));
    assert!(poll_once(second.as_mut()).is_none(), "it waits for that write");
    drop(first);
    assert!(matches!(block_on(second), Err(Error::Io(_))), "it is woken");
    assert_eq!(block_on(s.commit(batch(b"k3"))), Err(Error::Poisoned));
}

#[test]
fn a_store_opened_after_a_dropped_log_write_has_every_durable_batch() {
    let d = dev(1);
    let s = with_a_dropped_commit(&d);
    drop(s);
    // on the same device, and on what a crash leaves of it
    for d in [d.clone(), Rc::new(d.restart())] {
        let again = open(&d);
        assert_eq!(block_on(again.get(b"k1")).unwrap().as_deref(), Some(&b"v"[..]));
        let mut b = again.batch(&[]);
        b.put(b"k3", b"v");
        assert_eq!(
            block_on(again.commit(b)),
            Ok(2),
            "the simulated device drops the write of `k2`"
        );
    }
}

/// The same commits and checkpoints, with a crash at the `nth` write. Returns the device after the crash, the model
/// after each commit, and how many commits were acknowledged; `None` if no crash happened.
fn crash_run(nth: u64) -> Option<(Taped, Vec<Model>, usize)> {
    let d = dev(nth);
    let s = create(&d);
    d.record(CFG);
    d.crash_at_write(nth);
    let (mut rng, mut model) = (Rng::new(3), Model::new());
    let mut states = vec![model.clone()];
    let mut acked = 0;
    for n in 0..120 {
        let b = batch(&s, &mut rng, &mut model, 200);
        states.push(model.clone());
        if block_on(commit(&d, &s, b)).is_err() {
            break;
        }
        acked = n + 1;
        if n % 25 == 24 && block_on(s.checkpoint()).is_err() {
            break;
        }
    }
    d.is_dead().then(|| (d.restart(), states, acked))
}

#[test]
fn a_crash_at_any_write_keeps_every_acknowledged_commit() {
    let mut traces = Vec::new();
    for nth in 1.. {
        let Some((after, states, acked)) = crash_run(nth) else {
            break;
        };
        let d = Rc::new(after);
        let s = open(&d);
        // the store holds the commits 1..=m for some m: all acknowledged ones, and maybe one that was not
        let m = s.last_lsn() as usize;
        assert!(
            m >= acked && m <= acked + 1,
            "write {nth}: {acked} acknowledged, {m} recovered"
        );
        assert_same(&s, &states[m]);
        // and it works on: commit, checkpoint, restart
        let mut model = states[m].clone();
        let mut rng = Rng::new(nth);
        for _ in 0..10 {
            let b = batch(&s, &mut rng, &mut model, 200);
            block_on(commit(&d, &s, b)).unwrap();
        }
        block_on(s.checkpoint()).unwrap();
        assert_same(&open(&d), &model);
        traces.push(d.trace());
    }
    assert!(traces.len() > 100, "{} crash points", traces.len());
    tape::save("a_crash_at_any_write_keeps_every_acknowledged_commit", &traces);
}

#[test]
fn commits_in_flight_are_recovered_in_lsn_order() {
    for seed in 0..10 {
        let d = dev(seed);
        let s = create(&d);
        let log = RefCell::new(Vec::new());
        let mut ex = Executor::new(seed);
        for w in 0..5u64 {
            let (s, log) = (&s, &log);
            ex.spawn(async move {
                let mut rng = Rng::new(100 * seed + w);
                for _ in 0..30 {
                    let mut scratch = Model::new();
                    let b = batch(s, &mut rng, &mut scratch, 100);
                    let copy = b.clone();
                    let lsn = s.commit(b).await.unwrap();
                    log.borrow_mut().push((lsn, copy));
                }
            });
        }
        let s2 = &s;
        ex.spawn(async move {
            for _ in 0..4 {
                s2.checkpoint().await.unwrap();
                for _ in 0..40 {
                    s2.get(b"x").await.unwrap();
                }
            }
        });
        ex.run();
        drop(ex);
        let mut log = log.into_inner();
        log.sort_by_key(|(lsn, _)| *lsn);
        assert_eq!(
            log.iter().map(|(lsn, _)| *lsn).collect::<Vec<_>>(),
            (1..=150).collect::<Vec<_>>()
        );
        let mut model = Model::new();
        for (_, b) in &log {
            for op in b.ops().unwrap() {
                match op {
                    crate::tree::Op::Put { key, val } => model.insert(key.to_vec(), val.to_vec()),
                    crate::tree::Op::Del { key } => model.remove(key),
                    crate::tree::Op::DelRange { .. } => unreachable!(),
                };
            }
        }
        assert_same(&s, &model);
        assert_same(&open(&Rc::new(d.restart())), &model);
    }
}

#[test]
fn a_full_log_makes_a_commit_wait_for_a_checkpoint_and_not_fail() {
    let d = dev(1);
    let s = create(&d);
    let mut model = Model::new();
    // several times what the log ring holds, and nobody calls checkpoint
    for n in 0..4000u64 {
        let mut b = s.batch(&[]);
        b.put(&key(n % 500), &[n as u8; 900]);
        model.insert(key(n % 500), vec![n as u8; 900]);
        assert_eq!(block_on(s.commit(b)), Ok(n + 1));
    }
    assert!(
        s.checkpointed_lsn() > 3000,
        "checkpoints made room: {}",
        s.checkpointed_lsn()
    );
    assert_same(&open(&Rc::new(d.restart())), &model);
}

#[test]
fn a_batch_larger_than_the_log_is_refused() {
    let small = Config { log_blocks: 300, ..CFG };
    let s = block_on(Store::create(dev(1), small)).unwrap();
    let mut b = s.batch(&[]);
    for n in 0..200 {
        b.put(&key(n), &[0; 900]);
    }
    assert!(matches!(block_on(s.commit(b)), Err(Error::BatchTooLarge)));
    assert_eq!(block_on(s.get(&key(0))), Ok(None));
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    assert_eq!(block_on(s.commit(b)), Ok(1), "the store works on");
}

/// A batch over its size limit, with a good put and a key that no page takes. It fits in the log, so without the limit
/// the error is `KeyTooLong`.
fn over_the_limit(s: &Store<Dev>) -> Batch {
    let mut b = s.batch(&[]);
    b.put(b"k", b"v").put(&[0; 5000], b"");
    b.limit(b.as_bytes().len() - 1);
    b
}

#[test]
fn a_commit_refuses_a_batch_that_reaches_the_size_limit() {
    let s = create(&dev(1));
    assert_eq!(block_on(s.commit(over_the_limit(&s))), Err(Error::BatchTooLarge));
    assert_eq!((s.last_lsn(), block_on(s.get(b"k"))), (0, Ok(None)));
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    assert_eq!(block_on(s.commit(b)), Ok(1), "the store works on");
}

#[test]
fn an_unlogged_apply_refuses_a_batch_that_reaches_the_size_limit() {
    let s = create(&dev(1));
    assert_eq!(
        block_on(s.apply_unlogged(&over_the_limit(&s))),
        Err(Error::BatchTooLarge)
    );
    assert_eq!(block_on(s.get(b"k")), Ok(None));
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    assert_eq!(block_on(s.apply_unlogged(&b)), Ok(()), "the store works on");
}

#[test]
fn a_batch_that_breaks_a_rule_is_refused_and_not_logged() {
    let d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"a", b"1").del_range(b"a", b"c").put(b"b", b"2");
    assert!(matches!(block_on(s.commit(b)), Err(Error::BadBatch(_))));
    assert_eq!((s.last_lsn(), block_on(s.get(b"a"))), (0, Ok(None)));
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    assert_eq!(block_on(s.commit(b)), Ok(1), "the store works on");
    assert_eq!(block_on(open(&Rc::new(d.restart())).get(b"a")), Ok(None));
}

#[test]
fn a_store_created_again_with_the_same_id_has_nothing_of_the_old_one() {
    let d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"old", b"1");
    block_on(s.commit(b)).unwrap();
    drop(s);
    // formatted again with the same configuration, and opened before its first commit
    drop(create(&d));
    let s = open(&Rc::new(d.restart()));
    assert_eq!((s.last_lsn(), block_on(s.get(b"old"))), (0, Ok(None)));
}

fn assert_ring_is_clear(d: &Dev) {
    let (at, blocks) = Layout::of(d.geometry(), CFG).unwrap().log;
    for block in at..at + blocks {
        let (r, b) = block_on(d.read_at(block, d.alloc(512)));
        r.unwrap();
        assert!(b.iter().all(|&x| x == 0), "block {block}");
    }
}

#[test]
fn a_store_created_again_has_no_unit_of_the_old_log_in_its_ring() {
    let d = dev(1);
    let s = create(&d);
    for n in 1..=20 {
        let mut b = s.batch(&[]);
        b.put(b"old", &[1; 600]);
        assert_eq!(block_on(s.commit(b)), Ok(n));
    }
    drop(s);
    drop(create(&d));
    assert_ring_is_clear(&d);
}

#[test]
fn a_create_that_a_crash_ends_leaves_the_old_store_a_new_one_or_none() {
    let mut none = 0;
    // the log of the old store starts at the first block of the ring, or after a checkpoint
    for (nth, checkpoint) in (1..200).flat_map(|nth| [(nth, 0), (nth, 20)]) {
        let d = dev(nth);
        let s = create(&d);
        for n in 1..=40 {
            let mut b = s.batch(&[]);
            b.put(&key(n), &[1; 600]);
            assert_eq!(block_on(s.commit(b)), Ok(n));
            if n == checkpoint {
                block_on(s.checkpoint()).unwrap();
            }
        }
        drop(s);
        d.crash_at_write(nth);
        if block_on(Store::create(d.clone(), CFG)).is_ok() {
            break;
        }
        let d = Rc::new(d.restart());
        match block_on(Store::open(d.clone(), CFG, |_, _| {})) {
            // only the superblock in block 0 was missing: the copy is there, so all the rest is
            Ok(s) if s.last_lsn() == 0 => assert_ring_is_clear(&d),
            Ok(s) => assert_eq!((s.last_lsn(), block_on(s.check())), (40, Ok(40)), "write {nth}"),
            Err(Error::NotAStore(_)) => none += 1,
            Err(e) => panic!("write {nth}: {e}"),
        }
    }
    assert!(none > 10, "{none}");
}

#[test]
fn a_log_that_a_smaller_cache_cannot_replay_is_a_bad_configuration() {
    let d = dev(1);
    let s = create(&d);
    // 200 puts of 100 bytes fit in one unit of this log
    for part in 0..100 {
        let mut b = s.batch(&[]);
        for n in part * 200..(part + 1) * 200 {
            b.put(&key(n), &[1; 100]);
        }
        block_on(s.commit(b)).unwrap();
    }
    block_on(s.checkpoint()).unwrap();
    // one batch over many leaves, in the log only
    let mut b = s.batch(&[]);
    for n in (0..20_000).step_by(100) {
        b.put(&key(n), &[2; 100]);
    }
    block_on(s.commit(b)).unwrap();
    drop(s);
    let d = Rc::new(d.restart());
    let small = Config { cache_pages: 64, ..CFG };
    let r = block_on(Store::open(d.clone(), small, |_, _| {}));
    assert!(matches!(r, Err(Error::BadConfig(_))), "{:?}", r.err());
    assert_eq!(
        block_on(open(&d).get(&key(100))),
        Ok(Some(vec![2; 100])),
        "the cache it was written with"
    );
}

#[test]
fn errors_inside_map_to_what_a_caller_can_act_on() {
    use crate::{tree, wal};
    let cases = [
        (Error::from(tree::Error::BadBatch("x")), Error::BadBatch("x")),
        (Error::from(tree::Error::Poisoned), Error::Poisoned),
        (Error::from(tree::Error::BadConfig("x")), Error::BadConfig("x")),
        (Error::from(wal::Error::Full), Error::LogFull),
        (
            Error::from(wal::Error::TooLarge { len: 2, max: 1 }),
            Error::BatchTooLarge,
        ),
        (Error::from(wal::Error::BadDevice("x")), Error::BadConfig("x")),
        (Error::from(wal::Error::Corrupt("x".into())), Error::Corrupt("x".into())),
        (
            Error::from(wal::Error::Io(crate::io::Error::Dead)),
            Error::Io(crate::io::Error::Dead),
        ),
    ];
    for (got, want) in cases {
        assert_eq!(got, want);
    }
    // in replay, a record the tree refuses was a good batch when it was logged: the log is damaged
    assert!(matches!(super::in_log(tree::Error::BadBatch("x")), Error::Corrupt(_)));
    assert_eq!(super::in_log(tree::Error::NoSpace), Error::NoSpace);
    assert!(matches!(super::in_log(tree::Error::BatchTooLarge), Error::BadConfig(_)));
}

#[test]
fn many_dirty_pages_make_a_commit_wait_for_a_checkpoint() {
    let cfg = Config {
        cache_pages: 256,
        log_blocks: 1 << 15,
        ..CFG
    };
    let s = block_on(Store::create(dev(1), cfg)).unwrap();
    let mut rng = Rng::new(4);
    let mut most = 0;
    for _ in 0..3000 {
        let mut b = s.batch(&[]);
        b.put(&key(rng.below(100_000)), &[0; 600]);
        block_on(s.commit(b)).unwrap();
        most = most.max(s.dirty_pages());
    }
    assert!(most <= 256 / 2 + 8, "{most} dirty pages with a cache of 256");
    assert!(s.checkpointed_lsn() > 0);
}

#[test]
fn run_makes_checkpoints_when_they_are_due() {
    use crate::io::sim::SimClock;
    for seed in 0..4 {
        let d = dev(seed);
        let s = create(&d);
        let clock = SimClock::new();
        clock.set_auto_advance(true);
        let model = RefCell::new(Model::new());
        let after_load = std::cell::Cell::new(0);
        let mut ex = Executor::new(seed);
        ex.spawn(s.run(&clock));
        let (s2, model2, clock2, after2) = (&s, &model, &clock, &after_load);
        ex.spawn(async move {
            let mut rng = Rng::new(seed);
            for _ in 0..1500 {
                let b = batch(s2, &mut rng, &mut model2.borrow_mut(), 300);
                s2.commit(b).await.unwrap();
            }
            after2.set(s2.checkpointed_lsn());
            // quiet now: the timer makes the last checkpoint
            while s2.checkpointed_lsn() < s2.last_lsn() {
                crate::io::sim::yield_now().await;
            }
            assert!(clock2.now() >= Duration::from_secs(5));
            s2.stop();
        });
        ex.run();
        drop(ex);
        assert!(after_load.get() > 0, "the log trigger made checkpoints under load");
        assert_eq!(s.checkpointed_lsn(), 1500);
        assert!(s.log_free_blocks() == CFG.log_blocks, "nothing is left to replay");
        let mut replayed = 0;
        let again = block_on(Store::open(Rc::new(d.restart()), CFG, |_, _| replayed += 1)).unwrap();
        assert_eq!(replayed, 0);
        assert_same(&again, &model.borrow());
    }
}

#[test]
fn the_shares_that_start_a_checkpoint_are_settings() {
    // the same load on three stores: some of the log in use and some pages dirty, far from all
    let load = |log: u8, dirty: u8| {
        let cfg = Config {
            cache_pages: 256,
            checkpoint_log_percent: log,
            checkpoint_dirty_percent: dirty,
            ..CFG
        };
        let s = block_on(Store::create(dev(1), cfg)).unwrap();
        let (mut rng, mut model) = (Rng::new(1), Model::new());
        for _ in 0..300 {
            let b = batch(&s, &mut rng, &mut model, 300);
            block_on(s.commit(b)).unwrap();
        }
        let log_used = (CFG.log_blocks - s.log_free_blocks()) * 100 / CFG.log_blocks;
        let dirty = s.dirty_pages() * 100 / cfg.cache_pages;
        assert!(
            (2..50).contains(&log_used) && (2..50).contains(&dirty),
            "log {log_used} %, dirty {dirty} %"
        );
        s.wants_checkpoint()
    };
    assert!(!load(100, 50), "neither share is reached");
    assert!(load(2, 50), "the share of the log");
    assert!(load(100, 2), "the share of dirty pages");

    for (log, dirty) in [(0, 25), (101, 25), (50, 0), (50, 51)] {
        let cfg = Config {
            checkpoint_log_percent: log,
            checkpoint_dirty_percent: dirty,
            ..CFG
        };
        assert!(matches!(block_on(Store::create(dev(1), cfg)), Err(Error::BadConfig(_))));
        let d = dev(1);
        create(&d);
        assert!(matches!(
            block_on(Store::open(d, cfg, |_, _| {})),
            Err(Error::BadConfig(_))
        ));
    }
}

#[test]
fn a_large_cache_limit_does_not_overflow_the_dirty_share() {
    let cfg = Config {
        cache_pages: usize::MAX / 8,
        ..CFG
    };
    let s = block_on(Store::create(dev(1), cfg)).unwrap();
    let mut b = s.batch(&[]);
    b.put(&key(1), b"v");
    block_on(s.commit(b)).unwrap();
    assert!(!s.wants_checkpoint());
}

#[test]
fn open_refuses_a_device_that_is_not_this_store() {
    let d = dev(1);
    let not = block_on(Store::open(d.clone(), CFG, |_, _| {}));
    assert!(matches!(not, Err(Error::NotAStore(_))));
    create(&d);
    let other = Config { id: 2, ..CFG };
    assert!(matches!(
        block_on(Store::open(d.clone(), other, |_, _| {})),
        Err(Error::NotAStore(_))
    ));
    let small = Config {
        log_blocks: 1 << 17,
        ..CFG
    };
    assert!(matches!(block_on(Store::create(d, small)), Err(Error::BadConfig(_))));
}

#[test]
fn create_refuses_a_device_that_transfers_no_blocks() {
    let mut d = SimDevice::new(512, 1 << 17, 1);
    d.geo.max_transfer = 0;
    let r = block_on(Store::create(Rc::new(d), CFG));
    assert!(matches!(r, Err(Error::BadConfig(_))), "{:?}", r.err());
}

#[test]
fn a_create_that_is_refused_keeps_the_old_store() {
    let mut d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    block_on(s.commit(b)).unwrap(); // only in the log: no checkpoint follows
    drop(s);

    let small_cache = Config { cache_pages: 10, ..CFG };
    let large_page = Config {
        page_size: 65536,
        ..CFG
    };
    // seven pages are left for the tree
    let large_log = Config {
        log_blocks: (1 << 17) - SB_BLOCKS - 7 * 8,
        ..CFG
    };
    let small_log = Config { log_blocks: 100, ..CFG };
    let refused = [
        (small_cache, 256),
        (large_page, 256),
        (large_log, 256),
        (small_log, 256),
        (CFG, 4),
    ];
    for (cfg, max_transfer) in refused {
        Rc::get_mut(&mut d).unwrap().sim.geo.max_transfer = max_transfer;
        let r = block_on(Store::create(d.clone(), cfg));
        assert!(matches!(r, Err(Error::BadConfig(_) | Error::NoSpace)), "{:?}", r.err());
        Rc::get_mut(&mut d).unwrap().sim.geo.max_transfer = 256;
        assert_eq!(
            block_on(open(&d).check()),
            Ok(1),
            "{cfg:?}, max_transfer {max_transfer}"
        );
    }
}

#[test]
fn a_new_store_on_an_old_device_does_not_replay_the_old_log() {
    let d = dev(1);
    let old = create(&d);
    let mut b = old.batch(&[]);
    b.put(b"old", b"1");
    block_on(old.commit(b)).unwrap();
    drop(old);
    let cfg = Config { id: 2, ..CFG };
    block_on(Store::create(d.clone(), cfg)).unwrap();
    let new = block_on(Store::open(d, cfg, |_, _| panic!("nothing to replay"))).unwrap();
    assert_eq!(block_on(new.get(b"old")), Ok(None));
}

/// Tasks commit while checkpoints run, and the device dies at the `nth` write. Each task owns its keys and puts
/// number 0, 1, 2, ... in order, so after a restart its keys must be a run from 0 with every acknowledged one in it.
#[test]
fn a_crash_with_commits_and_checkpoints_in_flight_keeps_every_acknowledged_commit() {
    let mut traces = Vec::new();
    for nth in (1..2000).step_by(7) {
        let d = dev(nth);
        let s = create(&d);
        d.record(CFG);
        // requests in flight end in any order, so the crash finds any subset of them done
        d.delay_up_to(1 + nth % 7);
        d.crash_at_write(nth);
        let acked = RefCell::new([0u64; 4]);
        let mut ex = Executor::new(nth);
        for w in 0..4usize {
            let (d, s, acked) = (&d, &s, &acked);
            ex.spawn(async move {
                for i in 0..60u64 {
                    let mut b = s.batch(&[]);
                    b.put(format!("task{w}-{i:04}").as_bytes(), &[w as u8; 300]);
                    if commit(d, s, b).await.is_err() {
                        return;
                    }
                    acked.borrow_mut()[w] = i + 1;
                }
            });
        }
        let s2 = &s;
        ex.spawn(async move {
            while s2.checkpoint().await.is_ok() && s2.last_lsn() < 240 {
                crate::io::sim::yield_now().await;
            }
        });
        ex.run();
        drop(ex);
        if !d.is_dead() {
            break;
        }
        let after = open(&Rc::new(d.restart()));
        traces.push(d.trace());
        let mut found = [0u64; 4];
        let count = |k: &[u8], _: &[u8]| {
            let (w, i) = (
                usize::from(k[4] - b'0'),
                std::str::from_utf8(&k[6..]).unwrap().parse::<u64>().unwrap(),
            );
            assert_eq!(i, found[w], "write {nth}: the keys of task {w} are a run from 0");
            found[w] += 1;
            ControlFlow::Continue(())
        };
        block_on(after.scan(&mut Cursor::new(b"", None), count)).unwrap();
        for (w, (found, acked)) in found.iter().zip(acked.borrow().iter()).enumerate() {
            assert!(
                found >= acked,
                "write {nth}: task {w}: {found} found, {acked} acknowledged"
            );
        }
        assert!(block_on(after.check()).is_ok());
    }
    assert!(traces.len() > 30, "{} crash points", traces.len());
    tape::save(
        "a_crash_with_commits_and_checkpoints_in_flight_keeps_every_acknowledged_commit",
        &traces,
    );
}

#[test]
fn the_delta_cap_of_the_store_reaches_the_tree() {
    for (cap, deltas) in [(0, false), (16 << 20, true)] {
        let cfg = Config { delta_cap: cap, ..CFG };
        let d = dev(1);
        let s = block_on(Store::create(d.clone(), cfg)).unwrap();
        let mut model = Model::new();
        for round in 0..2u8 {
            // the second round changes a little of leaves that are on the device
            for n in (0..2000).step_by(if round == 0 { 1 } else { 50 }) {
                let mut b = s.batch(&[]);
                b.put(&key(n), &[round; 100]);
                model.insert(key(n), vec![round; 100]);
                block_on(s.commit(b)).unwrap();
            }
            block_on(s.checkpoint()).unwrap();
        }
        let (pages, bytes, _) = s.delta_stats();
        assert_eq!((pages > 0, bytes > 0), (deltas, deltas), "cap {cap}");
        let again = block_on(Store::open(Rc::new(d.restart()), cfg, |_, _| {})).unwrap();
        assert_same(&again, &model);
    }
}

// ---------------------------------------------------------------- the checkpoint hook

/// A caller with state of its own: a sum per bucket, which follows the batches. Every batch puts one key
/// `{bucket}-task{w}-{i}` and adds `i + 1` to the sum of its bucket; its payload says so, for replay. The sums live in
/// the tree as `{bucket}-sum`, put there by the checkpoint hook only.
const BUCKETS: u64 = 32;

#[derive(Default)]
struct Sums {
    sums: BTreeMap<u64, u64>,
    /// Buckets that changed since the hook last gave them.
    dirty: Vec<u64>,
    /// What the hook gave for the checkpoint that has not started yet.
    given: Vec<u64>,
    asked_again: u64,
}

impl Sums {
    fn add(&mut self, bucket: u64, amount: u64) {
        *self.sums.entry(bucket).or_default() += amount;
        self.dirty.push(bucket);
    }

    fn hook(&mut self, batch: &mut Batch, again: bool) {
        if again {
            self.asked_again += 1;
        } else {
            self.given.clear();
        }
        self.given.append(&mut self.dirty);
        for bucket in &self.given {
            batch.put(format!("{bucket:02}-sum").as_bytes(), &self.sums[bucket].to_le_bytes());
        }
    }
}

fn with_sums(s: &Store<Dev>) -> Rc<RefCell<Sums>> {
    let sums = Rc::new(RefCell::new(Sums::default()));
    let for_hook = sums.clone();
    s.set_checkpoint_hook(move |batch, again| for_hook.borrow_mut().hook(batch, again));
    sums
}

async fn sum_commit(d: &Dev, s: &Store<Dev>, sums: &RefCell<Sums>, w: u64, i: u64) -> Result<Lsn> {
    let (bucket, amount) = ((w * 7 + i * 5) % BUCKETS, i + 1);
    let mut b = s.batch(&[bucket as u8, amount as u8]);
    b.put(format!("{bucket:02}-task{w}-{i:04}").as_bytes(), &[w as u8; 300]);
    // the state changes in the step that applies the batch
    let lsn = s
        .commit_with(b, |lsn| {
            d.applied(lsn);
            sums.borrow_mut().add(bucket, amount)
        })
        .await?;
    d.returned(lsn);
    Ok(lsn)
}

/// Open after a crash or a stop, as the caller would: the sums in the tree, plus the payloads of the replayed batches.
/// They must be the sums of exactly the keys that are in the tree.
fn assert_sums_match_keys(d: &Dev, cfg: Config, what: &str) -> Store<Dev> {
    let mut sums = BTreeMap::new();
    let mut replayed = Vec::new();
    d.opening();
    let s = block_on(Store::open(d.clone(), cfg, |_, p| {
        replayed.push((u64::from(p[0]), u64::from(p[1])))
    }))
    .unwrap();
    d.opened(&s);
    let mut want = BTreeMap::new();
    let read = |k: &[u8], v: &[u8]| {
        let k = std::str::from_utf8(k).unwrap();
        let bucket: u64 = k[..2].parse().unwrap();
        if &k[3..] == "sum" {
            sums.insert(bucket, u64::from_le_bytes(v.try_into().unwrap()));
        } else {
            let i: u64 = k[k.len() - 4..].parse().unwrap();
            *want.entry(bucket).or_default() += i + 1;
        }
        ControlFlow::Continue(())
    };
    block_on(s.scan(&mut Cursor::new(b"", None), read)).unwrap();
    for (bucket, amount) in replayed {
        *sums.entry(bucket).or_default() += amount;
    }
    assert_eq!(sums, want, "{what}");
    s
}

#[test]
fn the_state_a_hook_puts_matches_the_batches_of_its_checkpoint() {
    // a cache so small that the hook often meets a page that is not in memory
    let cfg = Config { cache_pages: 64, ..CFG };
    let mut asked_again = 0;
    for seed in 0..6 {
        let d = dev(seed);
        let s = block_on(Store::create(d.clone(), cfg)).unwrap();
        let sums = with_sums(&s);
        let mut ex = Executor::new(seed);
        for w in 0..4u64 {
            let (d, s, sums) = (&d, &s, &sums);
            ex.spawn(async move {
                for i in 0..200 {
                    sum_commit(d, s, sums, w, i).await.unwrap();
                }
            });
        }
        let s2 = &s;
        ex.spawn(async move {
            while s2.last_lsn() < 800 {
                s2.checkpoint().await.unwrap();
                crate::io::sim::yield_now().await;
            }
        });
        ex.run();
        drop(ex);
        asked_again += sums.borrow().asked_again;
        // a stop without a last checkpoint: the batches after the latest checkpoint come back through replay
        let again = assert_sums_match_keys(&Rc::new(d.restart()), cfg, &format!("seed {seed}"));
        assert_eq!(again.last_lsn(), 800);
        // and with one: nothing is replayed, the tree alone holds the sums
        block_on(s.checkpoint()).unwrap();
        let mut replayed = 0;
        block_on(Store::open(Rc::new(d.restart()), cfg, |_, _| replayed += 1)).unwrap();
        assert_eq!(replayed, 0);
        assert_sums_match_keys(&Rc::new(d.restart()), cfg, &format!("seed {seed}, after a checkpoint"));
    }
    assert!(asked_again > 0, "the hook was asked again after a missing page");
}

#[test]
fn a_crash_at_any_write_keeps_the_state_of_a_hook_in_step_with_its_checkpoint() {
    let cfg = Config { cache_pages: 64, ..CFG };
    let mut traces = Vec::new();
    for nth in (1..3000).step_by(5) {
        let d = dev(nth);
        let s = block_on(Store::create(d.clone(), cfg)).unwrap();
        d.record(cfg);
        let sums = with_sums(&s);
        d.delay_up_to(1 + nth % 7);
        d.crash_at_write(nth);
        let mut ex = Executor::new(nth);
        for w in 0..4u64 {
            let (d, s, sums) = (&d, &s, &sums);
            ex.spawn(async move {
                for i in 0..60 {
                    if sum_commit(d, s, sums, w, i).await.is_err() {
                        return;
                    }
                }
            });
        }
        let s2 = &s;
        ex.spawn(async move {
            while s2.checkpoint().await.is_ok() && s2.last_lsn() < 240 {
                crate::io::sim::yield_now().await;
            }
        });
        ex.run();
        drop(ex);
        if !d.is_dead() {
            break;
        }
        let after = assert_sums_match_keys(&Rc::new(d.restart()), cfg, &format!("write {nth}"));
        traces.push(d.trace());
        assert!(block_on(after.check()).is_ok());
    }
    assert!(traces.len() > 30, "{} crash points", traces.len());
    tape::save(
        "a_crash_at_any_write_keeps_the_state_of_a_hook_in_step_with_its_checkpoint",
        &traces,
    );
}

#[test]
fn state_can_be_put_without_a_log_record() {
    let d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"logged", b"1");
    block_on(s.commit(b)).unwrap();
    let mut b = s.batch(&[]);
    b.put(b"state", b"1");
    block_on(s.apply_unlogged(&b)).unwrap();
    assert_eq!(s.last_lsn(), 1, "no record");
    assert_eq!(
        block_on(s.get(b"state")).unwrap().as_deref(),
        Some(&b"1"[..]),
        "visible"
    );
    // without a checkpoint it is gone after a restart; with one it is there
    let again = open(&Rc::new(d.restart()));
    assert_eq!(block_on(again.get(b"state")).unwrap(), None);
    assert_eq!(block_on(again.get(b"logged")).unwrap().as_deref(), Some(&b"1"[..]));
    block_on(s.checkpoint()).unwrap();
    let again = open(&Rc::new(d.restart()));
    assert_eq!(block_on(again.get(b"state")).unwrap().as_deref(), Some(&b"1"[..]));
}

#[test]
fn a_hook_batch_that_is_too_large_fails_the_checkpoint_and_loses_no_state() {
    let d = dev(1);
    let s = create(&d);
    let sums = Rc::new(RefCell::new(Sums::default()));
    let too_large = Rc::new(Cell::new(true));
    let (for_hook, limited) = (sums.clone(), too_large.clone());
    s.set_checkpoint_hook(move |batch, again| {
        for_hook.borrow_mut().hook(batch, again);
        if limited.get() {
            batch.limit(batch.as_bytes().len() - 1);
        }
    });
    for i in 0..5 {
        block_on(sum_commit(&d, &s, &sums, 0, i)).unwrap();
    }
    assert_eq!(block_on(s.checkpoint()), Err(Error::BatchTooLarge));
    assert_eq!((s.checkpointed_lsn(), sums.borrow().asked_again), (0, 0));
    for bucket in 0..BUCKETS {
        let sum = block_on(s.get(format!("{bucket:02}-sum").as_bytes()));
        assert_eq!(sum, Ok(None), "nothing was applied");
    }
    block_on(sum_commit(&d, &s, &sums, 1, 0)).expect("the store works on");
    too_large.set(false);
    // a hook asked with `false` here would forget the sums it gave to the checkpoint that failed
    block_on(s.checkpoint()).unwrap();
    assert_eq!((s.checkpointed_lsn(), sums.borrow().asked_again), (6, 1));
    drop(s);
    assert_sums_match_keys(&Rc::new(d.restart()), CFG, "after the checkpoint that worked");
}

#[test]
fn a_call_that_waits_for_a_refused_checkpoint_gets_the_error_and_run_goes_on() {
    use crate::io::sim::SimClock;
    let d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    for n in 0..200 {
        b.put(&key(n), &[1; 100]);
    }
    block_on(s.commit(b)).unwrap();
    block_on(s.checkpoint()).unwrap();
    // no leaf is in memory: the first ask waits for one, and the second call comes in
    let s = open(&Rc::new(d.restart()));
    let asks = Rc::new(Cell::new(0));
    let asked = asks.clone();
    s.set_checkpoint_hook(move |batch, _| {
        asked.set(asked.get() + 1);
        batch.put(&key(100), b"state");
        if (2..6).contains(&asked.get()) {
            batch.limit(0);
        }
    });
    let mut ex = Executor::new(1);
    for _ in 0..2 {
        ex.spawn(async { assert_eq!(s.checkpoint().await, Err(Error::BatchTooLarge)) });
    }
    ex.run();
    drop(ex);
    assert_eq!(
        asks.get(),
        3,
        "one call asked twice, and the one that waited asked once"
    );
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    assert_eq!(block_on(s.commit(b)), Ok(2));
    let clock = SimClock::new();
    clock.set_auto_advance(true);
    let mut ex = Executor::new(1);
    ex.spawn(s.run(&clock));
    ex.spawn(async {
        while s.checkpointed_lsn() < 2 && asks.get() < 10 {
            clock.sleep(Duration::from_secs(1)).await;
        }
        s.stop();
    });
    ex.run();
    drop(ex);
    assert_eq!(s.checkpointed_lsn(), 2, "two more were refused, then one worked");
}

#[test]
fn a_checkpoint_dropped_at_any_await_leaves_no_call_waiting() {
    let base = dev(1);
    let s = create(&base);
    for n in 0..200 {
        let mut b = s.batch(&[]);
        b.put(&key(n), &[1; 300]);
        block_on(s.commit(b)).unwrap();
    }
    block_on(s.checkpoint()).unwrap();
    let (mut works_on, mut poisoned) = (0, 0);
    for polls in 1.. {
        let d = Rc::new(base.restart());
        // no page is in memory: the checkpoint must load the leaf of the hook's key before its freeze
        let s = open(&d);
        let asks = Rc::new(Cell::new(0));
        let asked = asks.clone();
        s.set_checkpoint_hook(move |batch, _| {
            asked.set(asked.get() + 1);
            batch.put(&key(150), b"state");
        });
        let mut b = s.batch(&[]);
        for n in 0..50 {
            b.put(&key(n), &[2; 300]);
        }
        block_on(s.commit(b)).unwrap();
        let mut checkpoint = Box::pin(s.checkpoint());
        if (0..polls).any(|_| poll_once(checkpoint.as_mut()).is_some()) {
            break;
        }
        // both calls may wait for what the checkpoint holds
        let k = key(0);
        let mut get = std::pin::pin!(s.get(&k));
        let mut next = std::pin::pin!(s.checkpoint());
        let got = poll_once(get.as_mut());
        assert_eq!(poll_once(next.as_mut()), None);
        let asked = asks.get();
        drop(checkpoint);
        let got = got.unwrap_or_else(|| block_on(get));
        if s.usable().is_ok() {
            works_on += 1;
            assert_eq!(poisoned, 0, "nothing is lost only before the freeze");
            assert_eq!(got, Ok(Some(vec![2; 300])));
            assert_eq!(block_on(next), Ok(()));
            assert!(asks.get() > asked, "the hook is back in its place");
            assert_eq!(s.checkpointed_lsn(), 201);
            assert_eq!(block_on(s.get(&key(150))), Ok(Some(b"state".to_vec())));
        } else {
            poisoned += 1;
            assert!(matches!(got, Ok(Some(_)) | Err(Error::Poisoned)), "{got:?}");
            assert_eq!(block_on(next), Err(Error::Poisoned));
            assert_eq!(block_on(s.checkpoint()), Err(Error::Poisoned));
            assert_eq!(block_on(s.get(&k)), Err(Error::Poisoned));
            assert_eq!(block_on(s.commit(s.batch(&[]))), Err(Error::Poisoned));
        }
        // the commits are safe in both cases
        let s = open(&Rc::new(d.restart()));
        assert_eq!(block_on(s.check()), Ok(200));
        assert_eq!(block_on(s.get(&k)), Ok(Some(vec![2; 300])));
    }
    assert!(
        works_on > 0 && poisoned > 0,
        "{works_on} before the freeze, {poisoned} after"
    );
}

#[test]
fn a_commit_dropped_while_it_makes_a_checkpoint_leaves_no_call_waiting() {
    let d = dev(1);
    let s = block_on(Store::create(d.clone(), SMALL_LOG)).unwrap();
    let batch_of = |n| {
        let mut b = s.batch(&[]);
        b.put(&key(n), &[1; 900]);
        b
    };
    let mut n = 0;
    // commits, until one finds the log full
    loop {
        let mut commit = std::pin::pin!(s.commit(batch_of(n)));
        while !s.checkpointing.get() && poll_once(commit.as_mut()).is_none() {}
        if s.checkpointing.get() {
            break;
        }
        n += 1;
    }
    assert_eq!(block_on(s.checkpoint()), Err(Error::Poisoned));
    assert_eq!(block_on(s.commit(batch_of(n))), Err(Error::Poisoned));
    let s = block_on(Store::open(Rc::new(d.restart()), SMALL_LOG, |_, _| {})).unwrap();
    assert_eq!(block_on(s.check()), Ok(n as usize));
}

#[test]
fn a_checkpoint_dropped_while_it_waits_for_the_log_poisons_the_store() {
    let d = dev(1);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    let mut commit = std::pin::pin!(s.commit(b));
    assert_eq!(poll_once(commit.as_mut()), None, "the log write is in flight");
    {
        let mut checkpoint = std::pin::pin!(s.checkpoint());
        for _ in 0..1000 {
            assert_eq!(poll_once(checkpoint.as_mut()), None);
        }
    }
    assert_eq!(block_on(commit), Ok(1), "its log write goes on");
    assert_eq!(block_on(s.checkpoint()), Err(Error::Poisoned));
    assert_eq!(block_on(open(&Rc::new(d.restart())).get(b"k")), Ok(Some(b"v".to_vec())));
}

/// Change the superblock in `block` with `edit` and give it a checksum that fits again.
fn edit_superblock(d: &Dev, block: u64, edit: impl FnOnce(&mut [u8])) {
    let (r, mut b) = block_on(d.read_at(block, d.alloc(512)));
    r.unwrap();
    let bytes: &mut [u8] = b.as_mut();
    edit(bytes);
    let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let crc = crc32c(0, &bytes[4..len]);
    bytes[0..4].copy_from_slice(&crc.to_le_bytes());
    block_on(d.write_at(block, b)).0.unwrap();
}

#[test]
fn a_store_with_a_damaged_superblock_opens_from_the_copy() {
    let d = dev(21);
    let s = create(&d);
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    block_on(s.commit(b)).unwrap();
    drop(s);
    let (r, first) = block_on(d.read_at(0, d.alloc(512)));
    r.unwrap();
    let (r, copy) = block_on(d.read_at(1, d.alloc(512)));
    r.unwrap();
    let (first, copy): (&[u8], &[u8]) = (first.as_ref(), copy.as_ref());
    assert_eq!(first, copy, "block 1 is a copy of block 0");
    for block in [0, 1] {
        d.flip_byte(block, 60);
        assert_eq!(block_on(open(&d).get(b"k")).unwrap().as_deref(), Some(&b"v"[..]));
        d.flip_byte(block, 60);
    }
    d.flip_byte(0, 60);
    d.flip_byte(1, 9);
    let none = block_on(Store::open(d.clone(), CFG, |_, _| {}));
    assert!(matches!(none, Err(Error::NotAStore(_))), "both damaged");
}

/// The older root slot starts the replay at units that were released, and the last unit, never acknowledged, reaches
/// over that start. The first open has no room for it. A checkpoint makes room, and writes nothing to the log.
#[test]
fn a_batch_that_one_open_had_no_room_for_does_not_come_back_in_the_next() {
    let cfg = Config { log_blocks: 256, ..CFG };
    let d = dev(23);
    let log = Layout::of(d.geometry(), cfg).unwrap().log.0;
    let read = |block| {
        let (r, b) = block_on(d.read_at(block, d.alloc(512)));
        r.unwrap();
        b
    };
    let s = block_on(Store::create(d.clone(), cfg)).unwrap();
    let commit = |payload, last| {
        let mut b = s.batch(&vec![1; payload]);
        b.put(b"k", &[last]);
        block_on(s.commit(b)).unwrap();
    };
    // units of 16 blocks: replay starts at block 240 for the one checkpoint, and at 224 for the next
    for _ in 0..2 {
        for _ in 0..15 {
            commit(8000, 1);
        }
        block_on(s.checkpoint()).unwrap();
    }
    // One of 17 blocks. A crash lost the last block, which holds one byte, and the old byte there is the same.
    let old = read(log + 240);
    let bytes = 40 + u32_at(&read(log + 224 - 16), 28) as usize;
    commit(8000 + 16 * 512 + 1 - bytes, old[0]);
    assert_eq!(read(log + 240)[..2], [old[0], 0], "the last block holds one byte");
    block_on(d.write_at(log + 240, old)).0.unwrap();
    drop(s);
    damage_slot(&d, cfg, true);

    let open = || block_on(Store::open(d.clone(), cfg, |_, _| {})).unwrap();
    let s = open();
    assert_eq!((s.checkpointed_lsn(), s.last_lsn()), (15, 30));
    block_on(s.checkpoint()).unwrap();
    drop(s);
    assert_eq!(open().last_lsn(), 30);
}

#[test]
fn a_feature_bit_decides_whether_a_store_opens() {
    let d = dev(22);
    drop(create(&d));
    // (offset of the feature word, whether a store with an unknown bit in it opens)
    for (word, opens) in [(24, true), (32, false), (40, false)] {
        for block in [0, 1] {
            edit_superblock(&d, block, |b| b[word + 3] |= 0x10);
        }
        let r = block_on(Store::open(d.clone(), CFG, |_, _| {}));
        if opens {
            r.unwrap();
        } else {
            assert!(matches!(r, Err(Error::NotAStore(_))), "word at {word}");
        }
        for block in [0, 1] {
            edit_superblock(&d, block, |b| b[word + 3] &= !0x10);
        }
    }
    // a later superblock may be longer, and may use the room that is zero today
    edit_superblock(&d, 0, |b| {
        b[12..16].copy_from_slice(&200u32.to_le_bytes());
        b[150] = 7;
    });
    open(&d);
    // another version, or another checksum, is refused, also when the copy is good: block 0 is whole and says so
    edit_superblock(&d, 0, |b| b[8] = 9);
    let r = block_on(Store::open(d.clone(), CFG, |_, _| {}));
    assert!(matches!(r, Err(Error::NotAStore(_))));
    edit_superblock(&d, 0, |b| (b[8], b[80]) = (SB_VERSION as u8, 2));
    let r = block_on(Store::open(d.clone(), CFG, |_, _| {}));
    assert!(matches!(r, Err(Error::NotAStore(_))));
}

#[test]
fn the_log_and_the_tree_are_where_the_superblock_says() {
    let d = dev(23);
    drop(create(&d));
    let lay = Layout::of(d.geometry(), CFG).unwrap();
    assert_eq!((lay.log, lay.tree.0), ((2, CFG.log_blocks), 2 + CFG.log_blocks));
    let (r, b) = block_on(d.read_at(0, d.alloc(512)));
    r.unwrap();
    let b: &[u8] = b.as_ref();
    assert_eq!(read_superblock(b, d.geometry(), CFG), Ok(lay));
    // places that are not on the device, or that lie over each other, are refused without a panic
    for (at, value) in [
        (56, 1u64),
        (56, u64::MAX),
        (72, 5),
        (72, 1 << 17),
        (72, u64::MAX),
        (64, u64::MAX),
    ] {
        let mut bad = b.to_vec();
        bad[at..at + 8].copy_from_slice(&value.to_le_bytes());
        let cfg = Config {
            log_blocks: u64::from_le_bytes(bad[64..72].try_into().unwrap()),
            ..CFG
        };
        let r = read_superblock(&bad, d.geometry(), cfg);
        assert!(matches!(r, Err(Error::NotAStore(_))), "{value} at {at}");
    }
}

#[test]
fn the_meta_of_a_checkpoint_round_trips() {
    let pos = Position {
        block: 0x0102_0304_0506_0708,
        lsn: 0x1112_1314_1516_1718,
        prev_crc: 0x2122_2324,
    };
    let m = encode_meta(0x3132_3334_3536_3738, pos);
    assert_eq!(decode_meta(&m), Some((0x3132_3334_3536_3738, pos)));
    assert_eq!(decode_meta(&m[..27]), None);
    assert_eq!(decode_meta(&[0; 29]), None);
}

#[test]
fn a_checkpoint_that_starts_the_log_at_lsn_0_is_refused() {
    let d = dev(24);
    let s = create(&d);
    // no checkpoint of the store says this: the first LSN is 1
    let start = Position {
        lsn: 0,
        ..Position::START
    };
    block_on(s.tree.checkpoint(&encode_meta(0, start))).unwrap();
    drop(s);
    let r = block_on(Store::open(d, CFG, |_, _| {}));
    assert!(matches!(r, Err(Error::NotAStore(_))));
}

#[test]
fn a_checkpoint_that_starts_the_log_near_the_last_lsn_is_refused() {
    let d = dev(25);
    let s = create(&d);
    let start_at = |s: &Store<Dev>, lsn| {
        let start = Position { lsn, ..Position::START };
        block_on(s.tree.checkpoint(&encode_meta(lsn - 1, start))).unwrap();
    };
    // the highest start that is taken leaves LSNs for the commits after it
    start_at(&s, MAX_START_LSN);
    drop(s);
    let s = open(&d);
    assert_eq!(block_on(s.checkpoint()), Ok(()));
    for n in 0..3 {
        let mut b = s.batch(&[]);
        b.put(&key(n), b"v");
        assert_eq!(block_on(s.commit(b)), Ok(MAX_START_LSN + n));
    }
    drop(s);
    let s = open(&d);
    assert_eq!(s.last_lsn(), MAX_START_LSN + 2);
    // a checkpoint now would start the log above the limit: it fails, and the commits stay
    assert!(matches!(block_on(s.checkpoint()), Err(Error::Corrupt(_))));
    drop(s);
    let s = open(&d);
    assert_eq!(s.last_lsn(), MAX_START_LSN + 2);
    for n in 0..3 {
        assert_eq!(block_on(s.get(&key(n))).unwrap().as_deref(), Some(&b"v"[..]));
    }
    // a store that counts from 1 never writes these
    start_at(&s, MAX_START_LSN + 1);
    let r = block_on(Store::open(d.clone(), CFG, |_, _| {}));
    assert!(matches!(r, Err(Error::NotAStore(_))));
    start_at(&s, u64::MAX);
    let r = block_on(Store::open(d, CFG, |_, _| {}));
    assert!(matches!(r, Err(Error::NotAStore(_))));
}

#[test]
fn a_checkpoint_ahead_of_the_log_is_refused() {
    let d = dev(25);
    let s = create(&d);
    for n in 1..=3 {
        let mut b = s.batch(&[]);
        b.put(&key(n), b"v");
        assert_eq!(block_on(s.commit(b)), Ok(n));
    }
    block_on(s.tree.checkpoint(&encode_meta(3, Position::START))).unwrap();
    drop(s);
    let s = open(&d);
    assert_eq!(s.last_lsn(), 3, "the last record of the log is in the checkpoint");
    // no checkpoint of the store says this: the next commit would get LSN 4, and the open after it would skip it
    block_on(s.tree.checkpoint(&encode_meta(4, Position::START))).unwrap();
    drop(s);
    let r = block_on(Store::open(d, CFG, |_, _| panic!("nothing to replay")));
    assert_eq!(
        r.err(),
        Some(Error::Corrupt(
            "the checkpoint holds batch 4, but the log ends at 3".into()
        ))
    );
}

#[test]
fn a_checkpoint_that_starts_the_log_after_its_next_batch_is_refused() {
    let d = dev(26);
    let s = create(&d);
    let commit = |s: &Store<Dev>, n| {
        let mut b = s.batch(&[]);
        b.put(&key(n), b"v");
        assert_eq!(block_on(s.commit(b)), Ok(n));
    };
    commit(&s, 1);
    let next = s.wal.position_after(1);
    // replay may start right after the checkpoint
    block_on(s.tree.checkpoint(&encode_meta(1, next))).unwrap();
    commit(&s, 2);
    let late = s.wal.position_after(2);
    commit(&s, 3);
    drop(s);
    let s = open(&d);
    for n in 1..=3 {
        assert_eq!(block_on(s.get(&key(n))).unwrap().as_deref(), Some(&b"v"[..]));
    }
    // no checkpoint of the store says this: batch 2 would be in neither the tree nor the replay
    block_on(s.tree.checkpoint(&encode_meta(1, late))).unwrap();
    drop(s);
    let r = block_on(Store::open(d, CFG, |_, _| {}));
    assert_eq!(
        r.err(),
        Some(Error::Corrupt(
            "the checkpoint holds batch 1, but replay starts at 3".into()
        ))
    );
}

// ---------------------------------------------------------------- a device with a volatile cache

/// A read finds every write that came back; a power loss takes away writes that no sync covered. The process can die
/// in a sync, and then the cache stays.
struct Cached {
    cache: SimDevice,
    media: SimDevice,
    /// The writes that no sync covered, oldest first.
    unsynced: RefCell<Vec<(u64, Vec<u8>)>>,
    /// The process dies in the sync after this many more.
    syncs_left: Cell<u64>,
    /// A block that takes no write.
    bad: Cell<Option<u64>>,
}

impl Cached {
    fn new(seed: u64) -> Rc<Cached> {
        let cache = SimDevice::new(512, 1 << 14, seed);
        Rc::new(Cached {
            media: cache.restart(),
            cache,
            unsynced: RefCell::default(),
            syncs_left: Cell::new(u64::MAX),
            bad: Cell::new(None),
        })
    }

    fn open(self: &Rc<Self>) -> Store<Rc<Cached>> {
        self.syncs_left.set(u64::MAX);
        block_on(Store::open(self.clone(), CFG, |_, _| {})).unwrap()
    }

    /// What is on the media after a power loss that takes the `lost` oldest writes that no sync covered.
    fn power_loss(&self, lost: usize) -> Dev {
        let media = self.media.restart();
        for (block, buf) in self.unsynced.borrow().iter().skip(lost) {
            block_on(media.write_at(*block, buf.clone())).0.unwrap();
        }
        Rc::new(Taped::new(media))
    }
}

impl Device for Cached {
    type Buf = Vec<u8>;

    fn geometry(&self) -> Geometry {
        self.cache.geometry()
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        self.cache.alloc(len)
    }

    async fn read_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.cache.read_at(block, buf).await
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        if self.bad.get() == Some(block) {
            return (Err(crate::io::Error::Io("bad sector".into())), buf);
        }
        self.unsynced.borrow_mut().push((block, buf.clone()));
        self.cache.write_at(block, buf).await
    }

    async fn sync(&self) -> crate::io::Result<()> {
        let Some(left) = self.syncs_left.get().checked_sub(1) else {
            return Err(crate::io::Error::Dead);
        };
        self.syncs_left.set(left);
        for (block, buf) in self.unsynced.take() {
            self.media.write_at(block, buf).await.0?;
        }
        Ok(())
    }
}

#[test]
fn a_batch_that_open_found_in_the_cache_survives_a_power_loss() {
    let d = Cached::new(26);
    let s = block_on(Store::create(d.clone(), CFG)).unwrap();
    let mut b = s.batch(&[]);
    b.put(b"k", b"v");
    // the process dies after the unit is written, before it is synced
    d.syncs_left.set(0);
    assert!(block_on(s.commit(b)).is_err());
    drop(s);
    let s = d.open();
    assert_eq!(block_on(s.durable(1)), Ok(()));
    drop(s);
    let s = open(&d.power_loss(usize::MAX));
    assert_eq!(block_on(s.get(b"k")).unwrap().as_deref(), Some(&b"v"[..]));
}

#[test]
fn a_checkpoint_that_open_found_in_the_cache_survives_a_power_loss() {
    let d = Cached::new(27);
    let s = block_on(Store::create(d.clone(), CFG)).unwrap();
    let put = |s: &Store<Rc<Cached>>, v: u8| {
        let mut b = s.batch(&[]);
        for n in 0..100 {
            b.put(&key(n), &[v; 100]);
        }
        b
    };
    block_on(s.commit(put(&s, 1))).unwrap();
    block_on(s.checkpoint()).unwrap();
    block_on(s.commit(put(&s, 2))).unwrap();
    // the process dies after the root slot is written, before it is synced: the sync before it is that of the pages
    d.syncs_left.set(1);
    assert!(block_on(s.checkpoint()).is_err());
    drop(s);
    let s = d.open();
    assert_eq!(s.checkpointed_lsn(), 2);
    // the next checkpoint writes over pages of the first one, and dies before their sync
    block_on(s.apply_unlogged(&put(&s, 3))).unwrap();
    d.syncs_left.set(0);
    assert!(block_on(s.checkpoint()).is_err());
    drop(s);
    // the power loss takes the two oldest writes: without a sync in `open`, those are the root slot and its copy
    let s = open(&d.power_loss(2));
    assert_eq!(s.last_lsn(), 2);
    assert_eq!(block_on(s.check()), Ok(100));
    assert_eq!(block_on(s.get(&key(0))).unwrap().as_deref(), Some(&[2; 100][..]));
}

#[test]
fn a_root_slot_that_open_repaired_survives_a_power_loss() {
    // the copy is damaged, or it is whole and of another checkpoint with the same number
    for damaged in [true, false] {
        let d = Cached::new(28);
        drop(block_on(Store::create(d.clone(), CFG)).unwrap());
        // the newest checkpoint of a new store is number 2, in page 0
        let [slot, copy] = slot_blocks(&d, CFG, 0);
        let mut b = block_on(d.read_at(slot_blocks(&d, CFG, 1)[0], d.alloc(CFG.page_size))).1;
        b[16..24].copy_from_slice(&2u64.to_le_bytes());
        let crc = crate::io::crc32c(0, &b[4..]);
        b[..4].copy_from_slice(&(crc ^ u32::from(damaged)).to_le_bytes());
        block_on(d.write_at(copy, b.clone())).0.unwrap();
        // the first sync is the one before the reads, the second one that of the repair
        d.syncs_left.set(1);
        assert!(matches!(
            block_on(Store::open(d.clone(), CFG, |_, _| {})),
            Err(Error::Io(_))
        ));
        block_on(d.write_at(copy, b)).0.unwrap();
        drop(d.open());
        let after = d.power_loss(usize::MAX);
        let read = |at| block_on(after.read_at(at, d.alloc(CFG.page_size))).1;
        assert_eq!(read(copy), read(slot));
    }
}

/// Both pairs need a repair, and one of the two writes fails: the other one is synced all the same.
#[test]
fn a_repair_of_a_root_slot_is_synced_if_that_of_the_other_one_fails() {
    for bad in [0, 1] {
        let d = Cached::new(28);
        drop(block_on(Store::create(d.clone(), CFG)).unwrap());
        let copies = [0, 1].map(|slot| slot_blocks(&d, CFG, slot)[1]);
        for at in copies {
            block_on(d.write_at(at, vec![0; CFG.page_size])).0.unwrap();
        }
        d.bad.set(Some(copies[bad]));
        drop(d.open());
        let after = d.power_loss(usize::MAX);
        let read = |at| block_on(after.read_at(at, d.alloc(CFG.page_size))).1;
        let [slot, copy] = slot_blocks(&d, CFG, 1 - bad as u64);
        assert!(read(copy) == read(slot), "the repair is durable");
    }
}

#[test]
fn open_fails_if_its_sync_fails() {
    let d = Cached::new(28);
    drop(block_on(Store::create(d.clone(), CFG)).unwrap());
    d.syncs_left.set(0);
    let r = block_on(Store::open(d.clone(), CFG, |_, _| {}));
    assert!(matches!(r, Err(Error::Io(crate::io::Error::Dead))));
}

// ---------------------------------------------------------------- a call that is dropped

/// A device that keeps the write of a dropped call, as a ring does: it lands when the device quiesces.
struct Late {
    sim: SimDevice,
    /// Writes that were started.
    writes: Cell<u64>,
    /// The writes of dropped calls that have not landed yet.
    late: RefCell<Vec<(u64, Vec<u8>)>>,
    /// A sync came while such a write had not landed: it does not cover that write.
    synced_early: Cell<bool>,
    /// `quiesce` fails.
    broken: Cell<bool>,
}

/// A write in flight. If its call is dropped, the device keeps the write.
struct InFlight<'a>(&'a Late, Option<(u64, Vec<u8>)>);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.late.borrow_mut().extend(self.1.take());
    }
}

impl Late {
    fn new(seed: u64) -> Rc<Late> {
        Rc::new(Late {
            sim: SimDevice::new(512, 1 << 17, seed),
            writes: Cell::new(0),
            late: RefCell::default(),
            synced_early: Cell::default(),
            broken: Cell::default(),
        })
    }

    /// Poll `call` until it has started its `n`-th write, and drop it with that write in flight. `false`: the call
    /// ended before.
    fn drop_at_write<T>(&self, n: u64, call: impl Future<Output = T>) -> bool {
        let mut call = std::pin::pin!(call);
        let until = self.writes.get() + n;
        while self.writes.get() < until {
            if poll_once(call.as_mut()).is_some() {
                return false;
            }
        }
        true
    }
}

impl Device for Late {
    type Buf = Vec<u8>;

    fn geometry(&self) -> Geometry {
        self.sim.geometry()
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        self.sim.alloc(len)
    }

    async fn read_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.sim.read_at(block, buf).await
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.writes.set(self.writes.get() + 1);
        let mut flight = InFlight(self, Some((block, buf.clone())));
        let r = self.sim.write_at(block, buf).await;
        flight.1 = None;
        r
    }

    async fn sync(&self) -> crate::io::Result<()> {
        if !self.late.borrow().is_empty() {
            self.synced_early.set(true);
        }
        self.sim.sync().await
    }

    async fn quiesce(&self) -> crate::io::Result<()> {
        if self.broken.get() {
            return Err(crate::io::Error::Dead);
        }
        for (block, buf) in self.late.take() {
            self.sim.write_at(block, buf).await.0?;
        }
        Ok(())
    }
}

#[test]
fn the_write_of_a_dropped_commit_does_not_land_on_a_commit_of_the_next_open() {
    let d = Late::new(29);
    let s = block_on(Store::create(d.clone(), CFG)).unwrap();
    let mut a = s.batch(&[]);
    a.put(b"a", b"1");
    // dropped, as by a timeout, while its unit is being written
    assert!(d.drop_at_write(1, s.commit(a)));
    assert_eq!(d.late.borrow().len(), 1);
    drop(s);
    let s = block_on(Store::open(d.clone(), CFG, |_, _| {})).unwrap();
    let mut b = s.batch(&[]);
    b.put(b"b", b"2");
    block_on(s.commit(b)).unwrap();
    drop(s);
    // the device ends the dropped write at last, if `open` did not wait for it
    block_on(d.quiesce()).unwrap();
    let s = block_on(Store::open(d.clone(), CFG, |_, _| {})).unwrap();
    assert_eq!(
        block_on(s.get(b"b")).unwrap().as_deref(),
        Some(&b"2"[..]),
        "a durable commit is gone"
    );
    assert!(!d.synced_early.get(), "the sync of `open` covers the late write");
}

#[test]
fn open_and_create_fail_if_the_device_cannot_say_that_it_is_quiet() {
    let d = Late::new(31);
    drop(block_on(Store::create(d.clone(), CFG)).unwrap());
    let writes = d.writes.get();
    d.broken.set(true);
    let dead = |r| matches!(r, Err(Error::Io(crate::io::Error::Dead)));
    assert!(dead(block_on(Store::open(d.clone(), CFG, |_, _| {}))));
    assert!(dead(block_on(Store::create(d.clone(), CFG))));
    assert_eq!(d.writes.get(), writes, "nothing was written");
}

#[test]
fn a_write_of_a_dropped_create_does_not_land_on_the_store_of_the_next_create() {
    let mut n = 0;
    loop {
        n += 1;
        let d = Late::new(30);
        if !d.drop_at_write(n, Store::create(d.clone(), CFG)) {
            break;
        }
        let s = block_on(Store::create(d.clone(), CFG)).unwrap();
        let mut b = s.batch(&[]);
        b.put(b"b", b"2");
        block_on(s.commit(b)).unwrap();
        drop(s);
        // the device ends the dropped write at last, if `create` did not wait for it
        block_on(d.quiesce()).unwrap();
        let s = block_on(Store::open(d.clone(), CFG, |_, _| {})).unwrap_or_else(|e| panic!("write {n}: {e}"));
        assert_eq!(block_on(s.get(b"b")).unwrap().as_deref(), Some(&b"2"[..]), "write {n}");
        assert_eq!(block_on(s.check()), Ok(1), "write {n}");
    }
    assert!(n > 30, "every write of `create` was tried");
}

// ---------------------------------------------------------------- a damaged root slot

/// Commit the keys `1..=total`, one a commit, with a checkpoint after each LSN in `checkpoints`. From commit `large` on,
/// a commit has four values and not one.
fn numbered(d: &Dev, cfg: Config, checkpoints: &[u64], total: u64, large: u64) {
    let s = block_on(Store::create(d.clone(), cfg)).unwrap();
    for n in 1..=total {
        let mut b = s.batch(&[]);
        for i in 0..if n < large { 1 } else { 4 } {
            b.put(&key(1000 * i + n), &[n as u8; 600]);
        }
        assert_eq!(block_on(s.commit(b)), Ok(n));
        if checkpoints.contains(&n) {
            block_on(s.checkpoint()).unwrap();
        }
    }
    assert_eq!(s.checkpointed_lsn(), *checkpoints.last().unwrap());
}

/// The first block of the root slot in page `slot` (0 or 1) of the tree, and that of its copy.
fn slot_blocks(d: &impl Device, cfg: Config, slot: u64) -> [u64; 2] {
    let (at, blocks) = Layout::of(d.geometry(), cfg).unwrap().tree;
    let page = cfg.page_size as u64 / 512;
    [slot, blocks / page - 2 + slot].map(|p| at + p * page)
}

/// Damage the root slot of the newest checkpoint, or the one of the checkpoint before it: both copies.
fn damage_slot(d: &Dev, cfg: Config, newest: bool) {
    let slots = [0, 1].map(|slot| slot_blocks(d, cfg, slot));
    let seq = slots.map(|[at, _]| {
        let (r, b) = block_on(d.read_at(at, d.alloc(512)));
        r.unwrap();
        u64_at(&b, 16)
    });
    for at in slots[usize::from((seq[1] > seq[0]) == newest)] {
        d.flip_byte(at, 50);
    }
}

/// Give the root slot in `page` (0 or 1) of the tree another checkpoint number, and a checksum that fits.
fn number_slot(d: &Dev, cfg: Config, page: u64, seq: u64) {
    let at = Layout::of(d.geometry(), cfg).unwrap().tree.0 + page * (cfg.page_size as u64 / 512);
    let (r, mut b) = block_on(d.read_at(at, d.alloc(cfg.page_size)));
    r.unwrap();
    b[16..24].copy_from_slice(&seq.to_le_bytes());
    let crc = crate::io::crc32c(0, &b[4..]);
    b[..4].copy_from_slice(&crc.to_le_bytes());
    block_on(d.write_at(at, b)).0.unwrap();
}

#[test]
fn a_store_out_of_checkpoint_numbers_keeps_its_commits() {
    let d = dev(31);
    // the second checkpoint of `create` is the newest one, in page 0
    drop(create(&d));
    number_slot(&d, CFG, 1, u64::MAX - 2);
    number_slot(&d, CFG, 0, u64::MAX - 1);
    let s = open(&d);
    let mut b = s.batch(&[]);
    b.put(&key(1), b"v");
    assert_eq!(block_on(s.commit(b)), Ok(1));
    assert!(matches!(block_on(s.checkpoint()), Err(Error::Corrupt(_))));
    assert_eq!(block_on(s.checkpoint()), Err(Error::Poisoned));
    drop(s);
    let s = open(&d);
    assert_eq!(block_on(s.get(&key(1))).unwrap().as_deref(), Some(&b"v"[..]));
    drop(s);
    number_slot(&d, CFG, 1, u64::MAX - 1);
    number_slot(&d, CFG, 0, u64::MAX);
    let r = block_on(Store::open(d, CFG, |_, _| {}));
    assert!(matches!(r, Err(Error::Corrupt(_))));
}

const SMALL_LOG: Config = Config { log_blocks: 256, ..CFG };

#[test]
fn an_older_slot_with_a_number_that_is_too_high_is_an_error() {
    let d = dev(29);
    // checkpoint 4 (batch 60) is in page 0, 5 (batch 100) in page 1; the log that 4 needs is written over
    numbered(&d, SMALL_LOG, &[30, 60, 100], 200, u64::MAX);
    for seq in [50, u64::MAX - 1] {
        number_slot(&d, SMALL_LOG, 0, seq);
        let r = block_on(Store::open(d.clone(), SMALL_LOG, |_, _| {}));
        assert!(
            matches!(r, Err(Error::Corrupt(_))),
            "{seq}: {:?}",
            r.map(|s| s.last_lsn())
        );
    }
}

#[test]
fn a_damaged_newest_slot_after_the_log_wrapped_is_an_error() {
    let d = dev(29);
    numbered(&d, SMALL_LOG, &[60, 100], 200, u64::MAX);
    damage_slot(&d, SMALL_LOG, true);
    let r = block_on(Store::open(d, SMALL_LOG, |_, _| {}));
    assert!(matches!(r, Err(Error::Corrupt(_))), "{:?}", r.map(|s| s.last_lsn()));
}

/// The new units need a pad unit, which writes only its first block. So the unit where replay starts is still there,
/// and what is lost comes after it.
#[test]
fn a_damaged_newest_slot_is_an_error_also_if_the_replay_finds_a_unit() {
    let d = dev(29);
    numbered(&d, SMALL_LOG, &[50, 127, 147], 191, 148);
    damage_slot(&d, SMALL_LOG, true);
    let r = block_on(Store::open(d, SMALL_LOG, |_, _| {}));
    assert!(matches!(r, Err(Error::Corrupt(_))), "{:?}", r.map(|s| s.last_lsn()));
}

#[test]
fn a_damaged_newest_slot_loses_nothing_while_the_log_is_whole() {
    let d = dev(29);
    numbered(&d, CFG, &[60, 100], 200, u64::MAX);
    damage_slot(&d, CFG, true);
    let s = open(&d);
    assert_eq!((s.checkpointed_lsn(), s.last_lsn()), (60, 200));
    assert_eq!(block_on(s.check()), Ok(200));
}

#[test]
fn a_damaged_older_slot_does_no_harm() {
    let d = dev(29);
    numbered(&d, SMALL_LOG, &[60, 100], 200, u64::MAX);
    damage_slot(&d, SMALL_LOG, false);
    let s = block_on(Store::open(d, SMALL_LOG, |_, _| {})).unwrap();
    assert_eq!((s.checkpointed_lsn(), s.last_lsn()), (100, 200));
    assert_eq!(block_on(s.check()), Ok(200));
}

/// A crash that tears the slot of a checkpoint is like this too: the slot that is left has its whole log.
#[test]
fn a_damaged_older_slot_after_a_crash_keeps_every_acknowledged_commit() {
    for nth in 1.. {
        let Some((after, states, acked)) = crash_run(nth) else {
            break;
        };
        let d = Rc::new(Taped::new(after.sim.restart()));
        damage_slot(&d, CFG, false);
        let s = block_on(Store::open(d, CFG, |_, _| {})).unwrap();
        let m = s.last_lsn() as usize;
        assert!(
            m >= acked && m <= acked + 1,
            "write {nth}: {acked} acknowledged, {m} recovered"
        );
        assert_same(&s, &states[m]);
    }
}

#[test]
fn units_of_an_older_store_with_the_same_id_do_not_make_a_damaged_slot_an_error() {
    let d = dev(29);
    numbered(&d, SMALL_LOG, &[60, 100], 200, u64::MAX);
    numbered(&d, SMALL_LOG, &[2, 4], 6, u64::MAX);
    damage_slot(&d, SMALL_LOG, true);
    let s = block_on(Store::open(d, SMALL_LOG, |_, _| {})).unwrap();
    assert_eq!((s.checkpointed_lsn(), s.last_lsn()), (2, 6));
}

/// Commits until the log wrapped more than once, with a checkpoint now and then. Whatever one page of the root slots is
/// damaged, `open` has the latest checkpoint and every commit. It repairs that page, so the other one can go bad next.
#[test]
fn one_damaged_page_of_a_root_slot_loses_nothing_after_the_log_wrapped() {
    let d = dev(29);
    let s = block_on(Store::create(d.clone(), SMALL_LOG)).unwrap();
    for n in 1..=600 {
        let mut b = s.batch(&[]);
        b.put(&key(n), &[n as u8; 600]);
        assert_eq!(block_on(s.commit(b)), Ok(n));
        if n % 100 == 0 {
            block_on(s.checkpoint()).unwrap();
        }
        if n % 7 != 0 {
            continue;
        }
        for [a, b] in [0, 1].map(|slot| slot_blocks(&d, SMALL_LOG, slot)) {
            for pages in [[a, b], [b, a]] {
                let copy = Rc::new(d.restart());
                for at in pages {
                    copy.flip_byte(at, 50);
                    let found = block_on(Store::open(copy.clone(), SMALL_LOG, |_, _| {})).unwrap();
                    assert_eq!(
                        (found.checkpointed_lsn(), found.last_lsn()),
                        (s.checkpointed_lsn(), n),
                        "block {at}"
                    );
                    assert_eq!(block_on(found.check()), Ok(n as usize));
                }
            }
        }
    }
}

/// A crash between the two writes of a root slot leaves an old copy beside the new one. `open` writes it again.
#[test]
fn a_root_slot_written_only_once_is_repaired_and_no_commit_is_lost_without_an_error() {
    let read = |d: &Dev, at| {
        let (r, b) = block_on(d.read_at(at, d.alloc(SMALL_LOG.page_size)));
        r.unwrap();
        b
    };
    let open = |d: &Dev| block_on(Store::open(d.clone(), SMALL_LOG, |_, _| {}));
    // checkpoint 3 (batch 30) is in page 1, the next one in page 0, and so on: the one after batch 90 goes to `slot`
    for (checkpoints, slot) in [(&[30, 60][..], 1), (&[30, 45, 60], 0)] {
        for left in [0, 1] {
            let d = dev(29);
            numbered(&d, SMALL_LOG, checkpoints, 90, u64::MAX);
            let at = slot_blocks(&d, SMALL_LOG, slot);
            let old = read(&d, at[left]);
            let s = open(&d).unwrap();
            block_on(s.checkpoint()).unwrap();
            drop(s);
            assert_ne!(read(&d, at[left]), old, "the checkpoint is in this slot");
            block_on(d.write_at(at[left], old.clone())).0.unwrap();
            let s = open(&d).unwrap();
            assert_eq!((s.checkpointed_lsn(), s.last_lsn()), (90, 90), "the new copy counts");
            assert_eq!(read(&d, at[0]), read(&d, at[1]), "the old page is written again");
            for n in 91..=200 {
                let mut b = s.batch(&[]);
                b.put(&key(n), &[n as u8; 600]);
                assert_eq!(block_on(s.commit(b)), Ok(n));
            }
            // now the log that the checkpoint before needs is gone, and either page is enough
            for page in at {
                let bad = Rc::new(d.restart());
                bad.flip_byte(page, 50);
                let found = open(&bad).unwrap();
                assert_eq!((found.checkpointed_lsn(), found.last_lsn()), (90, 200));
            }
            // had the page stayed old, and the one new copy is damaged
            block_on(d.write_at(at[left], old)).0.unwrap();
            let bad = Rc::new(d.restart());
            bad.flip_byte(at[1 - left], 50);
            let before = at.map(|page| read(&bad, page));
            assert!(matches!(open(&bad), Err(Error::Corrupt(_))));
            assert_eq!(
                at.map(|page| read(&bad, page)),
                before,
                "a refused store stays as it was"
            );
        }
    }
}

/// A device on which some blocks cannot be read, and some cannot be written.
struct BadBlocks {
    dev: Dev,
    read: Vec<u64>,
    write: Vec<u64>,
}

impl Device for BadBlocks {
    type Buf = Vec<u8>;

    fn geometry(&self) -> crate::io::Geometry {
        self.dev.geometry()
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        self.dev.alloc(len)
    }

    async fn read_at(&self, block: u64, buf: Vec<u8>) -> crate::io::IoResult<Vec<u8>> {
        if self.read.contains(&block) {
            return (Err(crate::io::Error::Io("bad sector".into())), buf);
        }
        self.dev.read_at(block, buf).await
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> crate::io::IoResult<Vec<u8>> {
        if self.write.contains(&block) {
            return (Err(crate::io::Error::Io("bad sector".into())), buf);
        }
        self.dev.write_at(block, buf).await
    }

    async fn sync(&self) -> crate::io::Result<()> {
        self.dev.sync().await
    }
}

#[test]
fn a_root_slot_that_cannot_be_read_is_read_from_its_copy() {
    let d = dev(29);
    numbered(&d, SMALL_LOG, &[60, 100], 200, u64::MAX);
    let open = |blocks: &[u64]| {
        let bad = BadBlocks {
            dev: d.clone(),
            read: blocks.to_vec(),
            write: blocks.to_vec(),
        };
        block_on(Store::open(Rc::new(bad), SMALL_LOG, |_, _| {})).map(|s| (s.checkpointed_lsn(), s.last_lsn()))
    };
    for slot in [0, 1] {
        let at = slot_blocks(&d, SMALL_LOG, slot);
        assert_eq!(open(&at[..1]), Ok((100, 200)));
        assert_eq!(open(&at[1..]), Ok((100, 200)));
        // the read may work the next time: this is not taken for damage
        assert!(matches!(open(&at), Err(Error::Io(_))));
    }
}

/// Batch `n` of 600 bytes, for each `n`.
fn commit_all(s: &Store<Rc<BadBlocks>>, batches: std::ops::RangeInclusive<u64>) {
    for n in batches {
        let mut b = s.batch(&[]);
        b.put(&key(n), &[n as u8; 600]);
        assert_eq!(block_on(s.commit(b)), Ok(n));
    }
}

/// A store with 90 batches, whose last checkpoint is of batch 90 and only in page `1 - left` of root slot `slot`: a crash
/// came between the two writes. Also the two pages.
fn slot_written_once(slot: u64, left: usize) -> (Dev, [u64; 2]) {
    let d = dev(29);
    let checkpoints: &[u64] = if slot == 1 { &[30, 60] } else { &[30, 45, 60] };
    numbered(&d, SMALL_LOG, checkpoints, 90, u64::MAX);
    let at = slot_blocks(&d, SMALL_LOG, slot);
    let old = block_on(d.read_at(at[left], d.alloc(SMALL_LOG.page_size))).1;
    let s = block_on(Store::open(d.clone(), SMALL_LOG, |_, _| {})).unwrap();
    block_on(s.checkpoint()).unwrap();
    drop(s);
    block_on(d.write_at(at[left], old)).0.unwrap();
    (d, at)
}

/// The repair cannot write, so a slot from before the older one stays. Then the older one is damaged.
#[test]
fn a_slot_that_a_failed_repair_left_does_not_make_a_whole_newer_slot_an_error() {
    for (slot, left) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let (d, at) = slot_written_once(slot, left);
        let bad = BadBlocks {
            dev: d.clone(),
            read: vec![],
            write: vec![at[left]],
        };
        let s = block_on(Store::open(Rc::new(bad), SMALL_LOG, |_, _| {})).unwrap();
        commit_all(&s, 91..=100);
        block_on(s.checkpoint()).unwrap();
        commit_all(&s, 101..=200);
        drop(s);
        d.flip_byte(at[1 - left], 50);
        // the first `open` must not write what the second one refuses
        for _ in 0..2 {
            let s = block_on(Store::open(d.clone(), SMALL_LOG, |_, _| {})).unwrap();
            assert_eq!((s.checkpointed_lsn(), s.last_lsn()), (100, 200));
            assert_eq!(block_on(s.check()), Ok(200));
        }
        // had only the read failed, a later checkpoint than the one taken could be there, and come back
        let page = block_on(d.read_at(at[1 - left], d.alloc(SMALL_LOG.page_size))).1;
        assert_eq!(page, vec![0; SMALL_LOG.page_size]);
    }
}

/// One bad read hides a checkpoint that a crash left on one page, so the next one gets the same number. A crash comes
/// between the two writes of that one, too.
#[test]
fn two_checkpoints_with_the_same_number_are_never_in_one_root_slot() {
    for (slot, left) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let (d, at) = slot_written_once(slot, left);
        let bad = BadBlocks {
            dev: d.clone(),
            read: vec![at[1 - left]],
            write: vec![],
        };
        let s = block_on(Store::open(Rc::new(bad), SMALL_LOG, |_, _| {})).unwrap();
        assert_eq!(s.checkpointed_lsn(), 60, "the checkpoint before");
        commit_all(&s, 91..=100);
        let before = block_on(d.read_at(at[1 - left], d.alloc(SMALL_LOG.page_size))).1;
        block_on(s.checkpoint()).unwrap();
        drop(s);
        block_on(d.write_at(at[1 - left], before)).0.unwrap();
        let s = block_on(Store::open(d.clone(), SMALL_LOG, |_, _| {})).unwrap();
        assert_eq!((s.checkpointed_lsn(), s.last_lsn()), (100, 100));
        assert_eq!(block_on(s.check()), Ok(100));
    }
}
