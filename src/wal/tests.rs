use super::*;
use crate::io::sim::{Executor, Rng, SimDevice, block_on, poll_once};
use crate::io::{Geometry, IoResult};
use std::cell::Cell;
use std::rc::Rc;
use tape::Tape;

mod tape;

const ID: u64 = 7;

fn dev(blocks: u64, seed: u64) -> Rc<SimDevice> {
    Rc::new(SimDevice::new(512, blocks, seed))
}

fn rec(n: u64, len: usize) -> Vec<u8> {
    let mut r = n.to_le_bytes().to_vec();
    r.resize(len.max(8), n as u8);
    r
}

#[test]
fn numbers_are_little_endian() {
    let b = [0, 1, 2, 3, 4, 5, 6, 7, 8];
    assert_eq!(u32_at(&b, 1), 0x0403_0201);
    assert_eq!(u64_at(&b, 1), 0x0807_0605_0403_0201);
}

type Records = Vec<(Lsn, Vec<u8>)>;

/// Open the log and return it with the records replayed from `start`.
fn replay(d: &Rc<SimDevice>, start: Position) -> (Wal<Rc<SimDevice>>, Records) {
    let mut got = Vec::new();
    let wal = block_on(Wal::open(d.clone(), ID, start, |lsn, r| got.push((lsn, r.to_vec())))).unwrap();
    (wal, got)
}

#[test]
fn a_write_that_is_dropped_makes_the_log_fail() {
    let d = dev(1024, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    assert_eq!(wal.append(rec(1, 8)), Ok(1));
    block_on(wal.durable(1)).unwrap();
    assert_eq!(wal.append(rec(2, 8)), Ok(2));
    let mut write = Box::pin(wal.durable(2));
    assert!(poll_once(write.as_mut()).is_none(), "the write is in flight");
    assert_eq!(wal.append(rec(3, 8)), Ok(3));
    let mut wait = std::pin::pin!(wal.durable(3));
    assert!(poll_once(wait.as_mut()).is_none(), "it waits for that write");
    assert!(!wal.failed());
    drop(write);
    assert!(wal.failed());
    assert!(
        matches!(block_on(wait), Err(Error::Io(_))),
        "the call that waited is woken"
    );
    assert!(
        matches!(block_on(wal.durable(2)), Err(Error::Io(_))),
        "a later call ends"
    );
    assert!(matches!(wal.append(rec(4, 8)), Err(Error::Io(_))));
    assert_eq!(wal.durable_lsn(), 1);

    let (_, got) = replay(&d, Position::START);
    assert_eq!(
        got,
        vec![(1, rec(1, 8))],
        "the simulated device drops the write of record 2"
    );
}

#[test]
fn records_come_back_in_order_with_their_lsn() {
    let d = dev(1024, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    let recs: Vec<_> = (1..=50).map(|n| rec(n, 10 + 37 * n as usize % 900)).collect();
    for (i, r) in recs.iter().enumerate() {
        assert_eq!(wal.append(r.clone()), Ok(i as u64 + 1));
        if i % 7 == 0 {
            block_on(wal.durable(i as u64 + 1)).unwrap();
        }
    }
    block_on(wal.durable(50)).unwrap();
    assert_eq!((wal.last_lsn(), wal.durable_lsn()), (50, 50));

    let (again, got) = replay(&d, Position::START);
    let want: Vec<_> = recs.into_iter().enumerate().map(|(i, r)| (i as u64 + 1, r)).collect();
    assert_eq!(got, want);
    assert_eq!(
        again.append(rec(51, 8)),
        Ok(51),
        "the log goes on after the last record"
    );
}

#[test]
fn an_empty_log_replays_nothing_and_a_record_that_is_not_durable_is_not_there() {
    let d = dev(1024, 1);
    assert!(replay(&d, Position::START).1.is_empty());
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    wal.append(rec(1, 100)).unwrap();
    assert_eq!(wal.durable_lsn(), 0);
    assert!(replay(&d, Position::START).1.is_empty(), "appended, but never written");
}

#[test]
fn records_appended_during_a_write_go_out_together() {
    for seed in 0..10 {
        let d = dev(4096, seed);
        let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
        let done = Cell::new(0);
        let mut ex = Executor::new(seed);
        for n in 1..=40u64 {
            let (wal, done) = (&wal, &done);
            ex.spawn(async move {
                let lsn = wal.append(rec(n, 100)).unwrap();
                wal.durable(lsn).await.unwrap();
                assert!(wal.durable_lsn() >= lsn);
                done.set(done.get() + 1);
            });
        }
        ex.run();
        drop(ex);
        assert_eq!(done.get(), 40);
        assert!(d.stats().writes < 20, "{} writes for 40 commits", d.stats().writes);
        assert_eq!(replay(&d, Position::START).1.len(), 40);
    }
}

#[test]
fn a_crash_keeps_every_durable_record_and_only_whole_records() {
    let mut traces = Vec::new();
    for nth in 1..60 {
        let d = dev(1024, nth);
        let tape = Rc::new(Tape::default());
        let wal = block_on(Wal::create(tape.on(&d), ID)).unwrap();
        tape.created();
        d.crash_at_write(nth);
        let mut rng = Rng::new(nth);
        let (mut appended, mut durable) = (Vec::new(), 0);
        for n in 1..=200u64 {
            let r = rec(n, 8 + rng.below(1500) as usize);
            if wal.append(r.clone()).is_err() {
                break;
            }
            tape.appended(&wal);
            appended.push(r);
            if rng.below(3) == 0 {
                match block_on(wal.durable(n)) {
                    Ok(()) => {
                        tape.durable(n);
                        durable = n as usize;
                    }
                    Err(e) => {
                        assert_eq!(e, Error::Io(crate::io::Error::Dead));
                        assert_eq!(wal.append(rec(0, 8)), Err(e), "a failed log takes nothing more");
                        break;
                    }
                }
            }
        }
        let d = Rc::new(d.restart());
        let (wal, got) = replay(&d, Position::START);
        tape.opened(&d, Position::START, &wal);
        assert!(got.len() >= durable, "{} durable, {} replayed", durable, got.len());
        for (i, (lsn, r)) in got.iter().enumerate() {
            assert_eq!((*lsn, r), (i as u64 + 1, &appended[i]), "a prefix of what was appended");
        }
        traces.push(tape.trace());
    }
    tape::save(
        "a_crash_keeps_every_durable_record_and_only_whole_records",
        1024,
        &traces,
    );
}

/// A device with a volatile write cache: a write is on `media` only after a sync. The power goes at the sync after
/// `syncs` good ones. For writes only: a read does not see what is in the cache.
struct Cached {
    media: Rc<SimDevice>,
    cache: RefCell<Vec<(u64, Vec<u8>)>>,
    syncs: Cell<u64>,
}

impl Device for Cached {
    type Buf = Vec<u8>;

    fn geometry(&self) -> Geometry {
        self.media.geometry()
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        self.media.alloc(len)
    }

    async fn read_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.media.read_at(block, buf).await
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.cache.borrow_mut().push((block, buf.clone()));
        (Ok(()), buf)
    }

    async fn sync(&self) -> crate::io::Result<()> {
        if self.syncs.get() == 0 {
            return Err(crate::io::Error::Dead);
        }
        self.syncs.set(self.syncs.get() - 1);
        for (block, buf) in self.cache.take() {
            self.media.write_at(block, buf).await.0?;
        }
        Ok(())
    }
}

/// Two runs append a record that needs a pad unit before it, and the power goes in each. Every way in which that can
/// happen: at the first or the second sync, and any of the writes since the last sync are kept, each whole or
/// not at all.
#[test]
fn a_crash_does_not_bring_back_a_record_that_the_crash_before_lost() {
    const LEN: usize = 60 * 512 - HDR - 4;
    let mut traces = Vec::new();
    for case in 0..64 {
        let d = dev(256, 1);
        let tape = Rc::new(Tape::default());
        let wal = block_on(Wal::create(tape.on(&d), ID)).unwrap();
        tape.created();
        for n in 1..=4 {
            wal.append(rec(n, LEN)).unwrap();
            tape.appended(&wal);
            block_on(wal.durable(n)).unwrap();
            tape.durable(n);
            tape.release(&wal, n - 1);
            assert_eq!(wal.free_blocks(), 196, "the unit at the position stays");
            tape.release(&wal, n);
        }
        let start = wal.position_after(4);
        assert_eq!(start.block, 240, "a unit of 60 blocks does not fit before the end");

        let mut had = Records::new();
        for (run, plan) in [(1, case % 8), (2, case / 8)] {
            let cached = Rc::new(Cached {
                media: d.clone(),
                cache: RefCell::default(),
                syncs: Cell::new(plan % 2),
            });
            let wal = block_on(Wal::open(tape.on(&cached), ID, start, |_, _| {})).unwrap();
            tape.opened(&d, start, &wal);
            let lsn = wal.append(rec(100 * run, LEN)).unwrap();
            tape.appended(&wal);
            let durable = block_on(wal.durable(lsn)).is_ok();
            if durable {
                tape.durable(lsn);
            }
            for (i, (block, buf)) in cached.cache.take().into_iter().enumerate() {
                if plan >> (1 + i) & 1 == 1 {
                    block_on(d.write_at(block, buf)).0.unwrap();
                }
            }

            let (wal, got) = replay(&d, start);
            tape.opened(&d, start, &wal);
            let least = had.len() + usize::from(durable);
            had.push((lsn, rec(100 * run, LEN)));
            assert!(got.len() >= least, "case {case}, run {run}: a durable record is gone");
            assert!(
                had.starts_with(&got),
                "case {case}, run {run}: a record that the run did not have"
            );
            had = got;
        }
        traces.push(tape.trace());
    }
    tape::save(
        "a_crash_does_not_bring_back_a_record_that_the_crash_before_lost",
        256,
        &traces,
    );
}

/// Two runs append a record of three blocks at the same place, and the power goes in each. The first crash loses the
/// last block of the unit. The second one, at the first or the second sync, keeps only the last block of the latest
/// write if that has three: it holds the same bytes in both units.
#[test]
fn a_crash_does_not_make_a_torn_unit_whole_with_the_next_unit_at_its_place() {
    let mut traces = Vec::new();
    for second in 0..2 {
        let d = dev(1024, 1);
        let tape = Rc::new(Tape::default());
        drop(block_on(Wal::create(d.clone(), ID)).unwrap());
        for (n, syncs, kept) in [(1, 0, 0..2), (2, second, 2..3)] {
            let cached = Rc::new(Cached {
                media: d.clone(),
                cache: RefCell::default(),
                syncs: Cell::new(syncs),
            });
            let mut got = 0;
            let wal = block_on(Wal::open(tape.on(&cached), ID, Position::START, |_, _| got += 1)).unwrap();
            tape.opened(&d, Position::START, &wal);
            assert_eq!(got, 0, "run {n}");
            let mut r = rec(n, 8);
            r.resize(1200, 9);
            wal.append(r).unwrap();
            tape.appended(&wal);
            block_on(wal.durable(1)).unwrap_err();
            let (at, buf) = cached.cache.take().pop().unwrap();
            for (i, block) in buf.chunks(512).enumerate().filter(|(i, _)| kept.contains(i)) {
                block_on(d.write_at(at + i as u64, block.to_vec())).0.unwrap();
            }
        }
        let (wal, got) = replay(&d, Position::START);
        tape.opened(&d, Position::START, &wal);
        assert!(got.is_empty(), "sync {second}: a record that the run did not have");
        traces.push(tape.trace());
    }
    tape::save(
        "a_crash_does_not_make_a_torn_unit_whole_with_the_next_unit_at_its_place",
        1024,
        &traces,
    );
}

#[test]
fn a_pad_unit_at_the_place_of_a_torn_unit_stays() {
    const LEN: usize = 60 * 512 - HDR - 4;
    let d = dev(256, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    for n in 1..=4 {
        wal.append(rec(n, LEN)).unwrap();
        block_on(wal.durable(n)).unwrap();
        wal.release(wal.position_after(n));
    }
    let start = wal.position_after(4);
    wal.append(rec(5, 1200)).unwrap();
    block_on(wal.durable(5)).unwrap();
    d.flip_byte(start.block + 2, 0);

    let (wal, got) = replay(&d, start);
    assert!(got.is_empty(), "the unit is torn");
    wal.append(rec(6, LEN)).unwrap();
    block_on(wal.durable(5)).unwrap();
    assert_eq!(wal.position_after(5).block, 60, "after a pad, the unit went to block 0");
    let (_, got) = replay(&d, start);
    assert!(got == [(5, rec(6, LEN))], "a durable record is gone");
}

#[test]
fn a_release_during_the_clear_of_a_torn_unit_leaves_the_pad_unit_its_place() {
    const LEN: usize = 60 * 512 - HDR - 4;
    let d = dev(256, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    for n in 1..=4 {
        wal.append(rec(n, LEN)).unwrap();
        block_on(wal.durable(n)).unwrap();
        wal.release(wal.position_after(n));
    }
    let start = wal.position_after(4);
    wal.append(rec(5, 1200)).unwrap();
    block_on(wal.durable(5)).unwrap();
    d.flip_byte(start.block + 2, 0);

    let (wal, got) = replay(&d, start);
    assert!(got.is_empty(), "the unit is torn");
    wal.append(rec(6, LEN)).unwrap();
    let mut write = std::pin::pin!(wal.durable(5));
    assert!(
        crate::io::sim::poll_once(write.as_mut()).is_none(),
        "the clear is being written"
    );
    let pos = wal.position_after(4);
    assert_eq!(pos.block, 0, "the place after the pad unit");
    wal.release(pos);
    block_on(write).unwrap();
    assert_eq!(replay(&d, pos).1, vec![(5, rec(6, LEN))]);
}

#[test]
fn the_ring_wraps_and_released_space_is_used_again() {
    let d = dev(300, 1);
    let mut wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    let mut rng = Rng::new(5);
    let mut live = Records::new();
    let mut tail = Position::START;
    for n in 1..=3000u64 {
        let r = rec(n, 8 + rng.below(2000) as usize);
        let lsn = loop {
            match wal.append(r.clone()) {
                Ok(lsn) => break lsn,
                Err(Error::Full) => {
                    // keep only the newest records
                    let keep_after = wal.durable_lsn().saturating_sub(3);
                    tail = wal.position_after(keep_after);
                    wal.release(tail);
                    live.retain(|(lsn, _)| *lsn >= tail.lsn);
                }
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(lsn, n);
        block_on(wal.durable(lsn)).unwrap();
        live.push((lsn, r));
        if n % 500 == 0 {
            // a restart in the middle: replay from the tail gives exactly the live records
            let (again, got) = replay(&d, tail);
            assert_eq!(got, live);
            wal = again;
        }
    }
    assert!(tail.lsn > 2000, "the tail moved: {tail:?}");
    assert!(
        d.stats().write_bytes > 10 * 300 * 512,
        "the ring was written many times over"
    );
}

#[test]
fn a_unit_after_the_end_of_the_replay_is_found() {
    // 60 blocks a unit: four and a pad unit fill the ring. The unit of record 5 goes over that of record 1.
    const LEN: usize = 60 * 512 - HDR - 4;
    let d = dev(256, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    let mut starts = vec![Position::START];
    for n in 1..=5 {
        wal.append(rec(n, LEN)).unwrap();
        block_on(wal.durable(n)).unwrap();
        starts.push(wal.position_after(n));
        wal.release(starts[n as usize]);
    }
    let later = |start| {
        let mut got = Vec::new();
        let wal = block_on(Wal::open(d.clone(), ID, start, |lsn, _| got.push(lsn))).unwrap();
        (got, block_on(wal.later_unit()).unwrap())
    };
    assert_eq!(later(starts[0]), (vec![], Some(5)), "its place was written over");
    assert_eq!(later(starts[1]), (vec![2, 3, 4, 5], None));
    // a log that ends early, whatever the reason
    d.flip_byte(starts[2].block + 1, 0);
    assert_eq!(later(starts[1]), (vec![2], Some(4)));
}

/// Units that are older than the end of the log, or are none.
#[test]
fn what_is_no_later_unit_is_not_taken_for_one() {
    const LEN: usize = 60 * 512 - HDR - 4;
    let d = dev(256, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    // a value with the bytes of a whole unit at the start of a block
    let unit = |lsn, bytes: &mut [u8], records: &[Vec<u8>]| {
        let at = Position { lsn, ..Position::START };
        let last = lsn.wrapping_add(records.len() as u64).wrapping_sub(1);
        encode(ID, bytes, &Unit { at, blocks: 1, last }, 0, records);
    };
    let mut value = rec(1, LEN);
    unit(1 << 40, &mut value[512 - HDR - 4..][..512], &[rec(7, 8)]);
    for (n, r) in (1..).zip([value, rec(2, LEN), rec(3, LEN), rec(4, LEN)]) {
        wal.append(r).unwrap();
        block_on(wal.durable(n)).unwrap();
        wal.release(wal.position_after(n));
    }
    let start = wal.position_after(4);
    // the pad unit at the end of the ring is durable, and the power takes the unit after it
    let (_, old) = block_on(d.read_at(0, d.alloc(60 * 512)));
    wal.append(rec(5, LEN)).unwrap();
    block_on(wal.durable(5)).unwrap();
    block_on(d.write_at(0, old)).0.unwrap();
    // LSNs that no log has
    let mut bad = vec![0; 1024];
    unit(u64::MAX, &mut bad[..512], &[rec(1, 8), rec(2, 8)]);
    unit(0, &mut bad[512..], &[]);
    block_on(d.write_at(250, bad)).0.unwrap();

    let (wal, got) = replay(&d, start);
    assert!(got.is_empty());
    let next = wal.position_after(4);
    assert_eq!((next.block, next.lsn), (0, 5), "after the pad unit");
    let (wal, _) = replay(&d, next);
    assert_eq!(wal.free_blocks(), 256, "the pad unit is in the free part");
    assert_eq!(block_on(wal.later_unit()), Ok(None));
}

#[test]
fn a_full_ring_refuses_and_a_release_makes_room() {
    let d = dev(256, 1);
    let wal = block_on(Wal::create(d, ID)).unwrap();
    let mut n = 0;
    while wal.append(rec(n, 3000)).is_ok() {
        n += 1;
        block_on(wal.durable(n)).unwrap();
    }
    assert!(n > 10, "{n}");
    assert_eq!(wal.append(rec(n, 3000)), Err(Error::Full));
    assert_eq!(wal.last_lsn(), n, "a refused record takes no LSN");
    wal.release(wal.position_after(n));
    assert_eq!(wal.free_blocks(), 256);
    assert_eq!(wal.append(rec(n, 3000)), Ok(n + 1));
}

/// What `state_ok` in `proof.rs` says of the blocks and the groups, after random steps.
#[test]
fn the_worst_case_always_fits_into_the_ring() {
    for seed in 0..20 {
        let wal = block_on(Wal::create(dev(256, seed), ID)).unwrap();
        let sh = wal.shape;
        assert!(
            sh.bs >= 512 && HDR + sh.max_unit <= MAX_UNIT_BLOCKS as usize * sh.bs,
            "{sh:?}"
        );
        let mut rng = Rng::new(seed);
        let (mut full, mut most_groups) = (0, 0);
        for n in 1..=2000 {
            let len = match rng.below(20) {
                0 => wal.max_record(),
                _ => 8 + rng.below(3000) as usize,
            };
            let room = wal.check_room(len);
            assert_eq!(wal.append(rec(n, len)).map(|_| ()), room);
            if room.is_err() {
                full += 1;
            }
            match rng.below(8) {
                0 => block_on(wal.durable(wal.last_lsn())).unwrap(),
                1 => wal.release(wal.position_after(wal.durable_lsn())),
                _ => {}
            }
            let st = wal.st.borrow();
            let worst: u64 = st.groups.iter().map(|g| 2 * wal.shape.unit_blocks(g.bytes)).sum();
            assert!(st.used + worst <= wal.shape.blocks, "{} used, {worst} waiting", st.used);
            assert!(st.groups.iter().all(|g| g.bytes <= wal.shape.max_unit));
            most_groups = most_groups.max(st.groups.len());
        }
        assert!(full > 0 && most_groups > 1, "{full} times full, {most_groups} groups");
    }
}

#[test]
fn a_record_larger_than_a_unit_is_refused() {
    let wal = block_on(Wal::create(dev(1024, 1), ID)).unwrap();
    let max = wal.max_record();
    assert_eq!(wal.append(vec![0; max]), Ok(1));
    assert!(matches!(wal.append(vec![0; max + 1]), Err(Error::TooLarge { .. })));
    // lengths where adding the four bytes of the length field would wrap
    for len in [usize::MAX - 4, usize::MAX - 3, usize::MAX] {
        assert_eq!(wal.check_room(len), Err(Error::TooLarge { len, max }));
    }
    block_on(wal.durable(1)).unwrap();
}

#[test]
fn units_of_another_log_are_not_replayed() {
    let d = dev(1024, 1);
    let old = block_on(Wal::create(d.clone(), 1)).unwrap();
    old.append(rec(1, 100)).unwrap();
    block_on(old.durable(1)).unwrap();
    // a new log on the same device, with a new id, starts empty
    let mut got = 0;
    block_on(Wal::open(d.clone(), 2, Position::START, |_, _| got += 1)).unwrap();
    assert_eq!(got, 0);
    block_on(Wal::open(d, 1, Position::START, |_, _| got += 1)).unwrap();
    assert_eq!(got, 1);
}

#[test]
fn a_new_log_with_the_same_id_replays_nothing_of_the_old_one() {
    let d = dev(1024, 1);
    let old = block_on(Wal::create(d.clone(), ID)).unwrap();
    for n in 1..=20 {
        old.append(rec(n, 300)).unwrap();
    }
    block_on(old.durable(20)).unwrap();
    assert_eq!(replay(&d, Position::START).1.len(), 20);
    drop(block_on(Wal::create(d.clone(), ID)).unwrap());
    // the units of the old log are still on the device after the first block, but nothing chains to them
    let d = Rc::new(d.restart());
    assert!(replay(&d, Position::START).1.is_empty());
}

#[test]
fn a_position_taken_during_a_write_does_not_skip_that_unit() {
    let d = dev(1024, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    wal.append(rec(1, 100)).unwrap();
    block_on(wal.durable(1)).unwrap();
    wal.append(rec(2, 100)).unwrap();
    let mut write = std::pin::pin!(wal.durable(2));
    assert!(
        crate::io::sim::poll_once(write.as_mut()).is_none(),
        "the unit of record 2 is being written"
    );
    let pos = wal.position_after(1);
    block_on(write).unwrap();
    assert_eq!(replay(&d, pos).1, vec![(2, rec(2, 100))]);
}

#[test]
fn damaged_bytes_end_the_replay_without_a_panic() {
    let d = dev(1024, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    for n in 1..=30 {
        wal.append(rec(n, 700)).unwrap();
        block_on(wal.durable(n)).unwrap();
    }
    let used = 1024 - wal.free_blocks();
    let mut rng = Rng::new(9);
    for _ in 0..300 {
        let copy = Rc::new(d.restart());
        copy.flip_byte(rng.below(used), rng.below(512) as usize);
        let (_, got) = replay(&copy, Position::START);
        assert!(got.len() <= 30);
        for (i, (lsn, r)) in got.iter().enumerate() {
            assert_eq!((*lsn, r), (i as u64 + 1, &rec(i as u64 + 1, 700)));
        }
    }
}

/// A device whose reads can go wrong without an error: `damage` gets the number of each read (1 = the first one) and
/// the bytes it returns.
struct BadReads<F> {
    dev: Rc<SimDevice>,
    reads: Cell<u64>,
    damage: F,
}

impl<F: Fn(u64, &mut [u8])> BadReads<F> {
    fn new(dev: &Rc<SimDevice>, damage: F) -> Self {
        BadReads {
            dev: dev.clone(),
            reads: Cell::new(0),
            damage,
        }
    }
}

impl<F: Fn(u64, &mut [u8])> Device for BadReads<F> {
    type Buf = Vec<u8>;

    fn geometry(&self) -> Geometry {
        self.dev.geometry()
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        self.dev.alloc(len)
    }

    async fn read_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        let (r, mut buf) = self.dev.read_at(block, buf).await;
        self.reads.set(self.reads.get() + 1);
        (self.damage)(self.reads.get(), &mut buf);
        (r, buf)
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.dev.write_at(block, buf).await
    }

    async fn sync(&self) -> crate::io::Result<()> {
        self.dev.sync().await
    }
}

#[test]
fn another_header_in_the_second_read_of_a_unit_fails_the_open() {
    let d = dev(1024, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    wal.append(rec(1, 700)).unwrap();
    block_on(wal.durable(1)).unwrap();
    // the unit has 2 blocks: 984 bytes fill them, 985 go past them
    for bytes in [0, 984, 985, u32::MAX] {
        let bad = BadReads::new(&d, |_, b: &mut [u8]| {
            if b.len() > 512 {
                b[28..32].copy_from_slice(&bytes.to_le_bytes());
            }
        });
        let r = block_on(Wal::open(bad, ID, Position::START, |_, _| {}));
        assert!(matches!(r, Err(Error::Corrupt(_))), "{bytes} bytes: {r:?}");
    }
    assert_eq!(replay(&d, Position::START).1, vec![(1, rec(1, 700))]);
}

#[test]
fn one_bad_read_of_a_good_unit_never_ends_the_log() {
    // units of one block and of two
    for len in [100, 700] {
        let d = dev(1024, 1);
        let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
        for n in 1..=3 {
            wal.append(rec(n, len)).unwrap();
            block_on(wal.durable(n)).unwrap();
        }
        let mut failed = 0;
        // each byte of the header, and one of a record; the last 2 reads of 8 are behind the log
        for (read, at) in (1..=8).flat_map(|r| (0..HDR).chain([100]).map(move |at| (r, at))) {
            let bad = BadReads::new(&d, |n, b: &mut [u8]| {
                if n == read {
                    b[at] ^= 0xff;
                }
            });
            let mut got = 0;
            match block_on(Wal::open(bad, ID, Position::START, |_, _| got += 1)) {
                Ok(wal) => assert_eq!((got, wal.last_lsn()), (3, 3), "{len} bytes, read {read}, byte {at}"),
                Err(Error::Corrupt(_)) => failed += 1,
                Err(e) => panic!("{e}"),
            }
        }
        assert!(failed > 0);
    }
}

#[test]
fn a_torn_unit_ends_the_log_also_if_its_unwritten_part_reads_differently_each_time() {
    let d = dev(1024, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    for (n, len) in [(1, 100), (2, 700)] {
        wal.append(rec(n, len)).unwrap();
        block_on(wal.durable(n)).unwrap();
    }
    // only so many bytes of the second unit landed: a part of its first block, or that block; read 1 is the first unit
    for landed in [HDR, 512] {
        let torn = BadReads::new(&d, |n, b: &mut [u8]| {
            if n > 1 {
                b[landed..].fill(100 + n as u8);
            }
        });
        let mut got = 0;
        let wal = block_on(Wal::open(torn, ID, Position::START, |_, _| got += 1)).unwrap();
        assert_eq!((got, wal.last_lsn()), (1, 1), "{landed} bytes landed");
    }
}

#[test]
fn a_device_too_small_for_a_ring_is_refused() {
    assert!(matches!(
        block_on(Wal::create(dev(64, 1), ID)),
        Err(Error::BadDevice(_))
    ));
}

#[test]
fn a_device_that_transfers_no_blocks_is_refused() {
    let mut d = SimDevice::new(512, 1024, 1);
    d.geo.max_transfer = 0;
    assert!(matches!(
        block_on(Wal::create(Rc::new(d), ID)),
        Err(Error::BadDevice(_))
    ));
}

#[test]
fn a_unit_whose_lsns_do_not_fit_ends_the_replay() {
    let d = dev(256, 1);
    let at = Position {
        block: 0,
        lsn: u64::MAX,
        prev_crc: 0,
    };
    let mut b = d.alloc(512);
    encode(ID, &mut b, &Unit { at, blocks: 1, last: 0 }, 0, &[rec(1, 8), rec(2, 8)]);
    block_on(d.write_at(0, b)).0.unwrap();
    assert_eq!(replay(&d, at).1, vec![]);
}

#[test]
fn a_pad_over_the_start_of_the_replay_ends_it() {
    let d = dev(256, 1);
    let wal = block_on(Wal::create(d.clone(), ID)).unwrap();
    let mut n = 0;
    let mut add = |len| {
        n += 1;
        wal.append(rec(n, len)).unwrap();
        block_on(wal.durable(n)).unwrap();
        wal.position_after(n)
    };
    // 15 units of 16 blocks: the replay will start at block 240
    let mut start = Position::START;
    for _ in 0..15 {
        start = add(8000);
        wal.release(start);
    }
    assert_eq!(start.block, 240);
    // they go round to block 224, and the units before are released too
    let mut head = start;
    for _ in 0..15 {
        head = add(8000);
        wal.release(head);
    }
    assert_eq!(head.block, 224);
    // the crash comes after the pad and before the unit behind it
    let pad = Unit {
        at: head,
        blocks: 32,
        last: head.lsn - 1,
    };
    let mut b = d.alloc(512);
    encode(ID, &mut b, &pad, PAD, &[]);
    block_on(d.write_at(head.block, b)).0.unwrap();
    // as after a fall back to the older root slot
    let (wal, got) = replay(&d, start);
    assert_eq!(got.len(), 15);
    assert_eq!(wal.free_blocks(), 16);
    assert_eq!(wal.torn.get(), Some(224), "the first write clears the pad");
    // the log goes on from there
    wal.release(wal.position_after(30));
    assert_eq!(wal.append(rec(31, 20_000)), Ok(31));
    block_on(wal.durable(31)).unwrap();
    assert_eq!(replay(&d, head).1, vec![(31, rec(31, 20_000))]);
}

#[test]
fn units_that_take_more_blocks_than_the_ring_end_the_replay() {
    let d = dev(256, 1);
    // the device makes up a good unit of two blocks for each place: it is read twice, first its header
    let next = Cell::new(Position::START);
    let bad = BadReads::new(&d, |n, b: &mut [u8]| {
        let at = next.get();
        let mut unit = vec![0; 1024];
        let crc = encode(
            ID,
            &mut unit,
            &Unit {
                at,
                blocks: 2,
                last: at.lsn,
            },
            0,
            &[rec(at.lsn, 600)],
        );
        b.copy_from_slice(&unit[..b.len()]);
        if n % 2 == 0 {
            let block = (at.block + 2) % 256;
            next.set(Position {
                block,
                lsn: at.lsn + 1,
                prev_crc: crc,
            });
        }
    });
    let mut got = 0;
    let wal = block_on(Wal::open(bad, ID, Position::START, |_, _| got += 1)).unwrap();
    assert_eq!((got, wal.free_blocks()), (128, 0));
}

#[test]
fn a_release_stops_at_its_position() {
    let wal = block_on(Wal::create(dev(256, 1), ID)).unwrap();
    for n in 1..=4 {
        wal.append(rec(n, 1000)).unwrap();
        block_on(wal.durable(n)).unwrap();
    }
    assert_eq!(wal.free_blocks(), 256 - 4 * 3);
    wal.release(wal.position_after(2));
    assert_eq!(wal.free_blocks(), 256 - 2 * 3, "the units of records 3 and 4 stay");
}

#[test]
fn records_that_do_not_fill_their_unit_are_not_a_unit() {
    let wal = block_on(Wal::create(dev(256, 1), ID)).unwrap();
    let at = Position::START;
    let mut b = vec![0; 512];
    let unit = Unit { at, blocks: 1, last: 1 };
    encode(ID, &mut b, &unit, 0, &[rec(1, 100)]);
    // the length of the record, under a checksum that fits
    for (len, whole) in [(100, true), (99, false), (101, false), (u32::MAX, false)] {
        put_u32(&mut b, HDR, len);
        let crc = crc32c(0, &b[4..HDR + 104]);
        put_u32(&mut b, 0, crc);
        assert_eq!(wal.shape.check_unit(ID, &b, at, 1).is_some(), whole, "{len}");
    }
}
