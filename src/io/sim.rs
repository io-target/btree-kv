//! A device and a clock that live in memory, for tests.
//!
//! Everything here is deterministic: the same seed and the same calls give the same result. The device can be told to
//! crash in the middle of a write or to lose a write, which is how the engine's crash safety is tested.

use crate::io::{Clock, Device, Error, Geometry, IoResult, Result};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

/// Run one future to its end on the calling thread.
///
/// Panics if the future is still pending after a very large number of polls: in a test that means it waits for
/// something that will never happen.
pub fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..10_000_000 {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
    panic!("block_on: the future never completed");
}

/// Poll a future once. `None`: it is still pending.
pub fn poll_once<F: Future>(f: Pin<&mut F>) -> Option<F::Output> {
    match f.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => Some(v),
        Poll::Pending => None,
    }
}

/// Runs several tasks on the calling thread, one poll at a time, in an order a seed decides.
///
/// The same seed gives the same interleaving, so a failing run can be repeated. The tasks may borrow from the test.
pub struct Executor<'a> {
    tasks: Vec<Pin<Box<dyn Future<Output = ()> + 'a>>>,
    rng: Rng,
}

impl std::fmt::Debug for Executor<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Executor({} tasks)", self.tasks.len())
    }
}

impl<'a> Executor<'a> {
    pub fn new(seed: u64) -> Self {
        Executor {
            tasks: Vec::new(),
            rng: Rng::new(seed),
        }
    }

    pub fn spawn(&mut self, task: impl Future<Output = ()> + 'a) {
        self.tasks.push(Box::pin(task));
    }

    /// Poll the tasks, each time one picked at random, until all are done.
    ///
    /// Panics if they are not done after a very large number of polls: some task waits for something that never
    /// happens.
    pub fn run(&mut self) {
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..50_000_000u64 {
            if self.tasks.is_empty() {
                return;
            }
            let i = self.rng.below(self.tasks.len() as u64) as usize;
            if self.tasks[i].as_mut().poll(&mut cx).is_ready() {
                drop(self.tasks.swap_remove(i));
            }
        }
        panic!("Executor: {} tasks never completed", self.tasks.len());
    }
}

/// Pending once, then ready: every simulated I/O call gives other tasks a turn, as a real device would.
struct YieldNow(bool);

impl Future for YieldNow {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            return Poll::Ready(());
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

/// A small deterministic random number generator for tests.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        // xorshift must not start at 0
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number below `n`.
    pub fn below(&mut self, n: u64) -> u64 {
        self.u64() % n
    }

    /// `len` random bytes.
    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.u64() as u8).collect()
    }

    /// Fewer than `max` random bytes.
    pub fn bytes_below(&mut self, max: u64) -> Vec<u8> {
        let len = self.below(max) as usize;
        self.bytes(len)
    }
}

/// Give the other tasks a turn.
pub async fn yield_now() {
    YieldNow(false).await
}

/// Counters of a [`SimDevice`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimStats {
    pub reads: u64,
    pub writes: u64,
    pub syncs: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
}

#[derive(Debug)]
struct State {
    data: Vec<u8>,
    rng: u64,
    dead: bool,
    /// Writes seen so far; faults are planned against this count.
    seen: u64,
    crash_at: Option<u64>,
    lose: Vec<u64>,
    /// A read or write takes from 1 to this many polls.
    delay: u64,
    stats: SimStats,
}

/// A block device in memory with planned faults.
///
/// A write that returned `Ok` is durable: this models a write-through drive, so [`Device::sync`] has nothing to do.
#[derive(Debug)]
pub struct SimDevice {
    pub(crate) geo: Geometry,
    st: RefCell<State>,
}

impl SimDevice {
    /// A zeroed device. `seed` decides which blocks of a torn write land.
    pub fn new(block_size: u32, blocks: u64, seed: u64) -> SimDevice {
        let bytes = usize::try_from(u64::from(block_size) * blocks).expect("device fits in memory");
        SimDevice {
            geo: Geometry {
                block_size,
                blocks,
                max_transfer: 256,
            },
            st: RefCell::new(State {
                data: vec![0; bytes],
                // xorshift must not start at 0
                rng: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
                dead: false,
                seen: 0,
                crash_at: None,
                lose: Vec::new(),
                delay: 1,
                stats: SimStats::default(),
            }),
        }
    }

    /// The `n`-th write from now (1 = the next one) is torn and fails, and the device is dead from then on.
    pub fn crash_at_write(&self, n: u64) {
        assert!(n > 0);
        let mut st = self.st.borrow_mut();
        st.crash_at = Some(st.seen + n);
    }

    /// From now on a read or write takes a random number of polls, from 1 to `polls`. Requests that are in flight
    /// together then end in any order, as on a real drive, and a crash finds any subset of them done.
    pub fn delay_up_to(&self, polls: u64) {
        assert!(polls > 0);
        self.st.borrow_mut().delay = polls;
    }

    /// Wait as long as this request takes.
    async fn latency(&self) {
        let polls = {
            let mut st = self.st.borrow_mut();
            match st.delay {
                1 => 1,
                max => 1 + st.next_random() % max,
            }
        };
        for _ in 0..polls {
            YieldNow(false).await;
        }
    }

    /// The `n`-th write from now (1 = the next one) reports success but stores nothing.
    pub fn lose_write(&self, n: u64) {
        assert!(n > 0);
        let mut st = self.st.borrow_mut();
        let at = st.seen + n;
        st.lose.push(at);
    }

    pub fn is_dead(&self) -> bool {
        self.st.borrow().dead
    }

    /// What a restart finds: a working device holding the bytes this one holds now, with no faults planned.
    pub fn restart(&self) -> SimDevice {
        let st = self.st.borrow();
        let next = SimDevice::new(self.geo.block_size, self.geo.blocks, st.rng);
        next.st.borrow_mut().data.clone_from(&st.data);
        next
    }

    pub fn stats(&self) -> SimStats {
        self.st.borrow().stats
    }

    /// Flip one byte on the media, as bit rot would.
    pub fn flip_byte(&self, block: u64, offset: usize) {
        let at = self.byte(block) + offset;
        self.st.borrow_mut().data[at] ^= 0xff;
    }

    fn byte(&self, block: u64) -> usize {
        block as usize * self.geo.block_size as usize
    }
}

impl State {
    fn next_random(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    /// Which blocks of a write of `n` blocks reach the media when the device crashes during it.
    ///
    /// A block is written whole or not at all, and the blocks of one write may land in any order, so any subset can
    /// survive. Each block lands with probability one half.
    fn torn(&mut self, n: usize) -> Vec<bool> {
        (0..n).map(|_| self.next_random() & 1 == 1).collect()
    }
}

impl Device for SimDevice {
    type Buf = Vec<u8>;

    fn geometry(&self) -> Geometry {
        self.geo
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        vec![0; len]
    }

    async fn read_at(&self, block: u64, mut buf: Vec<u8>) -> IoResult<Vec<u8>> {
        if let Err(e) = self.geo.check(block, buf.len()) {
            return (Err(e), buf);
        }
        self.latency().await;
        let mut st = self.st.borrow_mut();
        if st.dead {
            return (Err(Error::Dead), buf);
        }
        let at = self.byte(block);
        let len = buf.len();
        buf.copy_from_slice(&st.data[at..at + len]);
        st.stats.reads += 1;
        st.stats.read_bytes += buf.len() as u64;
        (Ok(()), buf)
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        let n = match self.geo.check(block, buf.len()) {
            Ok(n) => n as usize,
            Err(e) => return (Err(e), buf),
        };
        self.latency().await;
        let mut st = self.st.borrow_mut();
        if st.dead {
            return (Err(Error::Dead), buf);
        }
        st.seen += 1;
        let seen = st.seen;
        if let Some(i) = st.lose.iter().position(|&at| at == seen) {
            st.lose.swap_remove(i);
            return (Ok(()), buf);
        }
        let crash = st.crash_at == Some(seen);
        let landed = if crash { st.torn(n) } else { vec![true; n] };
        let bs = self.geo.block_size as usize;
        let at = self.byte(block);
        for (i, _) in landed.iter().enumerate().filter(|(_, landed)| **landed) {
            let (from, to) = (i * bs, (i + 1) * bs);
            st.data[at + from..at + to].copy_from_slice(&buf[from..to]);
        }
        if crash {
            st.dead = true;
            return (Err(Error::Dead), buf);
        }
        st.stats.writes += 1;
        st.stats.write_bytes += buf.len() as u64;
        (Ok(()), buf)
    }

    async fn sync(&self) -> Result<()> {
        let mut st = self.st.borrow_mut();
        if st.dead {
            return Err(Error::Dead);
        }
        st.stats.syncs += 1;
        Ok(())
    }
}

/// A clock that moves only when the test moves it.
#[derive(Debug, Default)]
pub struct SimClock {
    now: Cell<Duration>,
    auto: Cell<bool>,
    sleepers: RefCell<Vec<(Duration, Waker)>>,
}

impl SimClock {
    pub fn new() -> SimClock {
        SimClock::default()
    }

    /// With auto-advance on, a sleep does not wait for the test: it gives the other tasks one turn, and then time jumps
    /// to the moment the sleep ends.
    pub fn set_auto_advance(&self, on: bool) {
        self.auto.set(on);
    }

    /// Move time forward by `d` and wake every sleep that is now over.
    pub fn advance(&self, d: Duration) {
        self.now.set(self.now.get() + d);
        let now = self.now.get();
        let mut due = Vec::new();
        self.sleepers.borrow_mut().retain(|(at, waker)| {
            let over = *at <= now;
            if over {
                due.push(waker.clone());
            }
            !over
        });
        // wake after the borrow ended: a waker may poll a sleep at once
        for waker in due {
            waker.wake();
        }
    }
}

struct Sleep<'a> {
    clock: &'a SimClock,
    until: Duration,
    /// Other tasks had a turn since the sleep began.
    yielded: bool,
}

impl Future for Sleep<'_> {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let clock = self.clock;
        if clock.auto.get() && clock.now.get() < self.until {
            // a sleep always lets the other tasks run once, as a real one would, before time jumps to its end
            if !self.yielded {
                self.yielded = true;
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            clock.now.set(self.until);
        }
        if clock.now.get() >= self.until {
            return Poll::Ready(());
        }
        clock.sleepers.borrow_mut().push((self.until, cx.waker().clone()));
        Poll::Pending
    }
}

impl Clock for SimClock {
    fn now(&self) -> Duration {
        self.now.get()
    }

    async fn sleep(&self, d: Duration) {
        let until = self.now.get() + d;
        Sleep {
            clock: self,
            until,
            yielded: false,
        }
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::Slice;
    use std::rc::Rc;

    const BS: usize = 4096;

    fn dev(seed: u64) -> SimDevice {
        SimDevice::new(BS as u32, 64, seed)
    }

    fn filled(blocks: usize, byte: u8) -> Vec<u8> {
        vec![byte; blocks * BS]
    }

    fn write<D: Device<Buf = Vec<u8>>>(d: &D, block: u64, buf: Vec<u8>) -> Result<()> {
        block_on(d.write_at(block, buf)).0
    }

    fn read<D: Device<Buf = Vec<u8>>>(d: &D, block: u64, blocks: usize) -> Result<Vec<u8>> {
        let (r, buf) = block_on(d.read_at(block, d.alloc(blocks * BS)));
        r.map(|()| buf)
    }

    #[test]
    fn a_new_device_reads_zeroes() {
        assert_eq!(read(&dev(1), 0, 2), Ok(filled(2, 0)));
    }

    #[test]
    fn a_write_is_read_back() {
        let d = dev(1);
        write(&d, 3, filled(2, 7)).unwrap();
        assert_eq!(read(&d, 3, 2), Ok(filled(2, 7)));
        assert_eq!(read(&d, 2, 1), Ok(filled(1, 0)), "the block before is untouched");
        assert_eq!(read(&d, 5, 1), Ok(filled(1, 0)), "the block after is untouched");
    }

    #[test]
    fn a_bad_transfer_is_refused_and_the_buffer_comes_back() {
        let d = dev(1);
        let (r, buf) = block_on(d.write_at(64, filled(1, 1)));
        assert_eq!(r, Err(Error::OutOfRange { block: 64, blocks: 1 }));
        assert_eq!(buf, filled(1, 1));
        let (r, _) = block_on(d.read_at(0, vec![0; 100]));
        assert_eq!(r, Err(Error::BadLength { len: 100 }));
        let (r, _) = block_on(d.read_at(0, filled(257, 0)));
        assert!(matches!(r, Err(Error::BadLength { .. })), "over max_transfer");
    }

    #[test]
    fn every_call_gives_other_tasks_a_turn() {
        let d = dev(1);
        let mut w = pin!(d.write_at(0, filled(1, 9)));
        assert!(poll_once(w.as_mut()).is_none(), "pending on the first poll");
        assert_eq!(read(&d, 0, 1), Ok(filled(1, 0)), "not stored before it completes");
        assert!(poll_once(w.as_mut()).is_some());
        assert_eq!(read(&d, 0, 1), Ok(filled(1, 9)));
    }

    #[test]
    fn stats_count_completed_calls() {
        let d = dev(1);
        write(&d, 0, filled(2, 1)).unwrap();
        read(&d, 0, 1).unwrap();
        block_on(d.sync()).unwrap();
        let want = SimStats {
            reads: 1,
            writes: 1,
            syncs: 1,
            read_bytes: BS as u64,
            write_bytes: 2 * BS as u64,
        };
        assert_eq!(d.stats(), want);
    }

    #[test]
    fn a_crash_tears_the_write_and_kills_the_device() {
        let (mut all, mut none, mut some) = (0, 0, 0);
        for seed in 0..200 {
            let d = dev(seed);
            write(&d, 0, filled(4, 1)).unwrap();
            d.crash_at_write(2);
            write(&d, 8, filled(1, 2)).unwrap();
            assert_eq!(write(&d, 0, filled(4, 3)), Err(Error::Dead));
            assert!(d.is_dead());
            assert_eq!(read(&d, 0, 1), Err(Error::Dead));
            assert_eq!(write(&d, 0, filled(1, 4)), Err(Error::Dead));
            assert_eq!(block_on(d.sync()), Err(Error::Dead));

            let after = d.restart();
            assert_eq!(read(&after, 8, 1), Ok(filled(1, 2)), "a completed write survives");
            let got = read(&after, 0, 4).unwrap();
            let new_blocks = got
                .chunks(BS)
                .inspect(|b| assert!(b.iter().all(|&x| x == b[0]), "a block is never mixed"))
                .inspect(|b| assert!(b[0] == 1 || b[0] == 3, "old or new, nothing else"))
                .filter(|b| b[0] == 3)
                .count();
            match new_blocks {
                0 => none += 1,
                4 => all += 1,
                _ => some += 1,
            }
        }
        assert!(all > 0 && none > 0 && some > 0, "{all} {none} {some}");
    }

    #[test]
    fn the_same_seed_tears_the_same_way() {
        let image = |seed| {
            let d = dev(seed);
            d.crash_at_write(1);
            let _ = write(&d, 0, filled(16, 5));
            read(&d.restart(), 0, 16).unwrap()
        };
        assert_eq!(image(42), image(42));
        assert_ne!(image(42), image(43));
    }

    #[test]
    fn a_lost_write_reports_success_and_stores_nothing() {
        let d = dev(1);
        write(&d, 0, filled(1, 1)).unwrap();
        d.lose_write(1);
        write(&d, 0, filled(1, 2)).unwrap();
        assert_eq!(read(&d, 0, 1), Ok(filled(1, 1)), "the old block is still there");
        write(&d, 0, filled(1, 3)).unwrap();
        assert_eq!(read(&d, 0, 1), Ok(filled(1, 3)), "only that one write was lost");
    }

    #[test]
    fn flip_byte_changes_one_byte() {
        let d = dev(1);
        d.flip_byte(2, 10);
        let got = read(&d, 2, 1).unwrap();
        assert_eq!(got[10], 0xff);
        assert_eq!(got.iter().filter(|&&b| b != 0).count(), 1);
    }

    #[test]
    fn a_slice_maps_its_blocks_and_cannot_reach_outside() {
        let d = dev(1);
        let s = Slice::new(&d, 10, 4).unwrap();
        assert_eq!(s.geometry().blocks, 4);
        write(&s, 1, filled(2, 6)).unwrap();
        assert_eq!(read(&d, 11, 2), Ok(filled(2, 6)));
        assert_eq!(read(&s, 1, 2), Ok(filled(2, 6)));
        let past = Error::OutOfRange { block: 3, blocks: 2 };
        assert_eq!(write(&s, 3, filled(2, 1)), Err(past.clone()));
        assert_eq!(read(&s, 3, 2), Err(past));
        assert_eq!(read(&d, 14, 1), Ok(filled(1, 0)), "nothing leaked past the slice");
        assert!(Slice::new(&d, 60, 5).is_err());
        assert!(Slice::new(&d, u64::MAX, 2).is_err());
    }

    #[test]
    fn two_slices_can_share_one_device() {
        let d = Rc::new(dev(1));
        let log = Slice::new(d.clone(), 0, 8).unwrap();
        let pages = Slice::new(d.clone(), 8, 56).unwrap();
        write(&log, 0, filled(1, 1)).unwrap();
        write(&pages, 0, filled(1, 2)).unwrap();
        assert_eq!(read(&*d, 0, 1), Ok(filled(1, 1)));
        assert_eq!(read(&*d, 8, 1), Ok(filled(1, 2)));
    }

    #[test]
    fn a_handle_and_a_slice_pass_quiesce_on_to_their_device() {
        /// Counts the calls of `quiesce`.
        struct Quiesces(SimDevice, Cell<u32>);
        impl Device for Quiesces {
            type Buf = Vec<u8>;
            fn geometry(&self) -> Geometry {
                self.0.geometry()
            }
            fn alloc(&self, len: usize) -> Vec<u8> {
                self.0.alloc(len)
            }
            async fn read_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
                self.0.read_at(block, buf).await
            }
            async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
                self.0.write_at(block, buf).await
            }
            async fn sync(&self) -> Result<()> {
                self.0.sync().await
            }
            async fn quiesce(&self) -> Result<()> {
                self.1.set(self.1.get() + 1);
                Ok(())
            }
        }
        let d = Rc::new(Quiesces(dev(1), Cell::new(0)));
        block_on(d.quiesce()).unwrap();
        block_on(Device::quiesce(&&*d)).unwrap();
        block_on(Slice::new(d.clone(), 8, 8).unwrap().quiesce()).unwrap();
        assert_eq!(d.1.get(), 3);
        // a device that has nothing to wait for needs no code for it
        assert_eq!(block_on(d.0.quiesce()), Ok(()));
    }

    #[test]
    fn a_sleep_ends_when_time_is_moved_past_it() {
        let c = SimClock::new();
        let mut s = pin!(c.sleep(Duration::from_secs(5)));
        assert!(poll_once(s.as_mut()).is_none());
        c.advance(Duration::from_secs(4));
        assert!(poll_once(s.as_mut()).is_none());
        c.advance(Duration::from_secs(1));
        assert!(poll_once(s.as_mut()).is_some());
        assert_eq!(c.now(), Duration::from_secs(5));
    }

    #[test]
    fn auto_advance_jumps_to_the_end_of_a_sleep() {
        let c = SimClock::new();
        c.set_auto_advance(true);
        block_on(c.sleep(Duration::from_secs(3)));
        block_on(c.sleep(Duration::from_secs(2)));
        assert_eq!(c.now(), Duration::from_secs(5));
    }

    #[test]
    #[should_panic(expected = "never completed")]
    fn block_on_reports_a_future_that_never_completes() {
        block_on(SimClock::new().sleep(Duration::from_secs(1)));
    }
    #[test]
    fn the_executor_runs_every_task_and_a_seed_fixes_the_order() {
        let order = |seed| {
            let d = dev(1);
            let log = RefCell::new(Vec::new());
            let mut ex = Executor::new(seed);
            for id in 0..5u8 {
                let (d, log) = (&d, &log);
                ex.spawn(async move {
                    for step in 0..3 {
                        d.write_at(u64::from(id), filled(1, id)).await.0.unwrap();
                        log.borrow_mut().push((id, step));
                    }
                });
            }
            ex.run();
            drop(ex);
            log.into_inner()
        };
        let a = order(1);
        assert_eq!(a.len(), 15);
        assert_eq!(a, order(1), "the same seed, the same interleaving");
        assert_ne!(a, order(2));
        assert!(a.windows(2).any(|w| w[0].0 != w[1].0), "the tasks are interleaved");
    }
}
