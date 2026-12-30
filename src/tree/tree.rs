//! The tree a caller uses: every call is `async` and loads the pages it needs.
//!
//! A checkpoint makes the tree durable: see [`Tree::checkpoint`].
//!
//! Each call is a loop around a step of the core: run the step; if it wants a page, read that page from the device,
//! hand it to the core, and run the step again. A step that wants a page has changed nothing, so running it again is
//! safe.

use crate::io::{Device, Event};
use crate::tree::alloc::Bitmap;
use crate::tree::batch::{Batch, Ops};
use crate::tree::core::{Base, Core, Cursor, PageState, Stop, Want};
use crate::tree::delta;
use crate::tree::meta::{self, Slot};
use crate::tree::page::{self, ChildRef};
use crate::tree::{Error, Result};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::ControlFlow;

/// How a tree is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Bytes per page: a power of two from 4 KiB to 32 KiB, and a whole number of device blocks.
    pub page_size: usize,
    /// Most pages to keep in memory, at least 64. Dirty pages cannot leave, so there may be more for a while. A
    /// batch should touch well under half of this.
    pub cache_pages: usize,
    /// Most bytes of leaf delta chains to keep in memory. 0 turns leaf deltas off: every changed leaf is written
    /// whole.
    pub delta_cap: usize,
}

impl Config {
    pub const DEFAULT: Config = Config {
        page_size: 8192,
        cache_pages: 16384,
        delta_cap: 16 << 20,
    };
}

impl Default for Config {
    fn default() -> Self {
        Config::DEFAULT
    }
}

/// A B+tree on a device.
///
/// Every call takes `&self`, and many calls may be in flight: while one waits for the device, others run. The rule
/// that keeps this correct is that **no change spans an `.await`**: the core is borrowed only for a step that does not
/// wait, so at every `.await` the tree is whole.
pub struct Tree<D: Device> {
    dev: D,
    core: RefCell<Core<D>>,
    /// Addresses being read from the device, so that no page is read twice at the same time.
    loading: RefCell<HashSet<u64>>,
    /// True while a checkpoint is written: one at a time.
    flushing: Cell<bool>,
    /// True from the moment a hook gave its batch until a checkpoint starts with it: the next ask says "again".
    hook_given: Cell<bool>,
    /// True after a device write failed, or a checkpoint that began was dropped: the tree in memory and the device may
    /// no longer agree.
    poisoned: Cell<bool>,
    /// True if `open` found a page that is not valid in the root slot it did not take.
    other_damaged: bool,
    /// For each root slot: the page of its pair that does not hold it, if there is one, and what belongs there.
    stale: Cell<Vec<(u64, D::Buf)>>,
    /// Notified when a read of a page ended or was dropped, a write ended, or a flush ended or was dropped.
    changed: Event,
    /// Pages read from and written to the device.
    reads: Cell<u64>,
    writes: Cell<u64>,
    /// The longest freeze step so far.
    freeze_max: Cell<std::time::Duration>,
    /// Scratch for the key a predecessor read delivers.
    key: RefCell<Vec<u8>>,
}

/// The pages one batch found missing while it tried to get all its pages into memory at once.
///
/// A page that just came in is safe from eviction for `cache_pages / 2` installs. So a batch that misses more
/// different pages than that can lose the first ones again before it has the last: it is refused as soon as that is
/// known, and not after going round many times. A batch under the limit can still go round if other tasks fill
/// the cache meanwhile; a count of rounds ends that.
#[derive(Default)]
struct Misses {
    pages: HashSet<u64>,
    rounds: usize,
    /// Those that turned out to be damaged on the device.
    damaged: Vec<ChildRef>,
}

impl Misses {
    /// Note that the page at `addr` was missing. `Err`: the cache cannot hold this batch.
    fn note(&mut self, addr: u64, cache_pages: usize) -> Result<()> {
        self.pages.insert(addr);
        self.rounds += 1;
        if self.pages.len() > cache_pages / 2 || self.rounds > cache_pages.saturating_mul(4) {
            return Err(Error::BatchTooLarge);
        }
        Ok(())
    }
}

/// The cache limit does not apply while one of these lives. A check may be dropped at any `.await`, and several may
/// run at once: so they are counted, and each one leaves in its `Drop`.
struct NoLimit<'a, D: Device>(&'a RefCell<Core<D>>);

impl<'a, D: Device> NoLimit<'a, D> {
    fn new(core: &'a RefCell<Core<D>>) -> Self {
        core.borrow().checks.update(|n| n + 1);
        NoLimit(core)
    }
}

impl<D: Device> Drop for NoLimit<'_, D> {
    fn drop(&mut self) {
        self.0.borrow().checks.update(|n| n - 1);
        // the closure of a read may drop a check, and the tree is borrowed there: then the next page that comes in,
        // or the end of a checkpoint, makes room
        if let Ok(mut core) = self.0.try_borrow_mut() {
            let limit = core.cache_pages();
            core.cache.make_room(limit);
        }
    }
}

/// A read of the page at this address is in flight. The read may be dropped at its `.await`: so the address leaves
/// `Tree::loading` in the `Drop`, and a call that waits for the page is woken and reads it itself.
struct Loading<'a, D: Device>(&'a Tree<D>, u64);

impl<D: Device> Drop for Loading<'_, D> {
    fn drop(&mut self) {
        self.0.loading.borrow_mut().remove(&self.1);
        self.0.changed.notify();
    }
}

/// A checkpoint is being written. It may be dropped at any `.await`: so its end is in the `Drop`. If it began and did
/// not end, the pages it was writing are lost: the tree is poisoned, and the calls that wait for them are woken. So it
/// is after a panic, which can leave a step of the core half done.
struct Flushing<'a, D: Device>(&'a Tree<D>);

impl<D: Device> Drop for Flushing<'_, D> {
    fn drop(&mut self) {
        // the closure of a read may drop a checkpoint, and the tree is borrowed there: so no `borrow_mut` here
        if std::thread::panicking() || self.0.core.borrow().checkpoint_began() {
            self.0.poisoned.set(true);
        }
        self.0.flushing.set(false);
        self.0.changed.notify();
    }
}

/// How one try to start a checkpoint ended.
enum Freeze {
    /// The checkpoint started; it writes this many pages.
    Done(usize),
    /// A page of a dead subtree, of a chain to fold, or on the way of the hook's batch must be loaded first.
    Dead(Want),
    Fold(Want),
    Hook(Want),
    /// The hook's batch was applied and left work to do before the freeze.
    Again,
    /// The hook's batch is too large. Nothing of it was read.
    TooLarge,
}

/// Device requests one piece of work of the tree keeps in flight, such as the page writes of a checkpoint.
const WINDOW: usize = 32;

/// Leaves whose delta entry is built in one step ahead of a freeze.
const DRAFT_SLICE: usize = 256;

/// Give the other tasks a turn: pending once, and awake at once.
struct Yield(bool);

impl std::future::Future for Yield {
    type Output = ();
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        if std::mem::replace(&mut self.0, true) {
            return std::task::Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

impl<D: Device> std::fmt::Debug for Tree<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.core.borrow().fmt(f)
    }
}

impl<D: Device + Clone> Tree<D> {
    fn with(dev: D, core: Core<D>) -> Self {
        Tree {
            dev,
            core: RefCell::new(core),
            loading: RefCell::default(),
            flushing: Cell::new(false),
            hook_given: Cell::new(false),
            poisoned: Cell::new(false),
            other_damaged: false,
            stale: Cell::default(),
            changed: Event::default(),
            reads: Cell::new(0),
            writes: Cell::new(0),
            freeze_max: Cell::default(),
            // room for the longest key of the largest page: it never grows
            key: RefCell::new(Vec::with_capacity(page::max_key(page::MAX_PAGE))),
        }
    }

    /// Whether [`Tree::create`] would take `dev` and `cfg`. Writes nothing.
    pub fn check_create(dev: D, cfg: Config) -> Result<()> {
        Core::format(dev, cfg).map(drop)
    }

    /// Format `dev` and return the new, empty tree. The first checkpoint is written here.
    pub async fn create(dev: D, cfg: Config) -> Result<Self> {
        let t = Tree::with(dev.clone(), Core::format(dev, cfg)?);
        t.checkpoint(&[]).await?;
        Ok(t)
    }

    /// The tree of the latest checkpoint on `dev`. Writes nothing: see [`Tree::repair_slot`].
    pub async fn open(dev: D, cfg: Config) -> Result<Self> {
        let bpp = Core::blocks_per_page(&dev, cfg)?;
        let read = async |addr: u64| {
            let (r, buf) = dev.read_at(addr * bpp, dev.alloc_for_read(cfg.page_size)).await;
            r.map(|()| buf).map_err(Error::Io)
        };
        let pages = dev.geometry().blocks / bpp;
        if pages < meta::MIN_PAGES {
            return Err(Error::Corrupt("the device is too small for a tree".into()));
        }
        // Each root slot is there twice. The copies differ if a crash came between their writes: the newer one counts.
        let pair = |at: usize| [at as u64, meta::copy_of(at as u64, pages)];
        let mut slots = [None, None];
        let mut bufs = [None, None];
        // the slot in each page
        let mut held = [[None, None], [None, None]];
        for (at, slot) in slots.iter_mut().enumerate() {
            let mut failed = None;
            for (i, addr) in pair(at).into_iter().enumerate() {
                let (found, buf) = match read(addr).await {
                    Ok(buf) => (Slot::decode(buf.as_ref()), Some(buf)),
                    Err(e) => {
                        failed = Some(e);
                        (None, None)
                    }
                };
                held[at][i] = found.clone();
                if let Some(found) = found
                    && slot.as_ref().is_none_or(|s: &Slot| found.newer(s))
                {
                    *slot = Some(found);
                    bufs[at] = buf;
                }
            }
            if let (None, Some(e)) = (&slot, failed) {
                return Err(e);
            }
        }
        // the valid root slot with the greater number is the latest checkpoint
        let [a, b] = slots;
        let (at, slot, older) = match (a, b) {
            (Some(a), Some(b)) if b.newer(&a) => (1, Some(b), Some(a)),
            (Some(a), b) => (0, Some(a), b),
            (None, b) => (1, b, None),
        };
        let slot = slot.ok_or_else(|| Error::Corrupt("no valid root slot".into()))?;
        let other_damaged = held[1 - at].contains(&None);
        // Each checkpoint writes over the older slot: other numbers are damage, and may hide the latest checkpoint. But if
        // a write of `repair_slot` failed, a slot from before the older one can be left when the older one is damaged.
        if let Some(older) = &older
            && !slot.next_to(older)
        {
            if !other_damaged {
                return Err(Error::Corrupt(
                    "the root slots are not of two checkpoints in a row".into(),
                ));
            }
            // zeroes for the damaged page, not the slot: with two good pages, the next `open` would refuse the store
            bufs[1 - at] = Some(dev.alloc(cfg.page_size));
        }
        // The page of each pair that does not hold the slot that counts there. Not only by its number: after a bad read,
        // a later checkpoint can get the number of one that a crash left.
        let stale = (0..2)
            .filter_map(|p| {
                let counts = if p == at { Some(&slot) } else { older.as_ref() };
                let i = held[p].iter().position(|s| s.as_ref() != counts)?;
                Some((pair(p)[i], bufs[p].take()?))
            })
            .collect();
        if slot.seq > meta::MAX_SEQ {
            return Err(Error::Corrupt("the checkpoint number is too high".into()));
        }
        // before anything is read at an address of the slot: one below the pages of the device has a block
        if slot.pages != pages {
            return Err(Error::Corrupt("the root slot does not fit the device".into()));
        }
        let bad = || Error::Corrupt("the bitmap of the checkpoint is damaged".into());
        // No writer makes more bitmap pages than the device has pages, or lists longer than the bitmap. A slot that
        // says so could send this around a chain that names itself.
        if !slot.bitmap_counts_ok() {
            return Err(bad());
        }
        let (mut bits, mut chain, mut next) = (Vec::new(), Vec::new(), slot.bitmap);
        for _ in 0..slot.bitmap_pages {
            if !meta::in_tree(next.addr, slot.pages) {
                return Err(bad());
            }
            let buf = read(next.addr).await?;
            let (part, after) = meta::decode_bits(buf.as_ref(), next).ok_or_else(bad)?;
            bits.extend_from_slice(part);
            chain.push(next.addr);
            next = after;
        }
        let mut alloc = Bitmap::from_bytes(&bits, slot.pages).ok_or_else(bad)?;
        // the change lists written since that bitmap: the bits of every run in them are turned over
        let (mut changes, mut next) = (Vec::new(), slot.changes);
        for _ in 0..slot.change_pages {
            if !meta::in_tree(next.addr, slot.pages) {
                return Err(bad());
            }
            let buf = read(next.addr).await?;
            let (part, after) = meta::decode_bits(buf.as_ref(), next).ok_or_else(bad)?;
            if !alloc.toggle_runs(part) {
                return Err(bad());
            }
            changes.push(next.addr);
            next = after;
        }
        // read newest first, kept oldest first
        changes.reverse();
        // the delta directory, then every delta page it names
        let bad = || Error::Corrupt("the delta pages of the checkpoint are damaged".into());
        if !slot.delta_count_ok() {
            return Err(bad());
        }
        let (mut list, mut dir, mut next) = (Vec::new(), Vec::new(), slot.deltas);
        for _ in 0..slot.delta_pages {
            if !meta::in_tree(next.addr, slot.pages) {
                return Err(bad());
            }
            let buf = read(next.addr).await?;
            let (part, after) = meta::decode_bits(buf.as_ref(), next).ok_or_else(bad)?;
            list.extend_from_slice(part);
            dir.push(next.addr);
            next = after;
        }
        let mut deltas = Vec::new();
        for e in list.chunks(meta::DIR_ENTRY) {
            let (checkpoint, at) = meta::dir_entry(e, slot.pages).ok_or_else(bad)?;
            let buf = read(at.addr).await?;
            let found = delta::entries(buf.as_ref(), at).ok_or_else(bad)?;
            let entries = found
                .into_iter()
                .map(|e| {
                    let base = Base {
                        at: e.base,
                        checkpoint: e.checkpoint,
                    };
                    (base, e.changes.to_vec(), e.restart)
                })
                .collect();
            deltas.push((at, checkpoint, entries));
        }
        let core = Core::load(dev.clone(), cfg, slot, alloc, (chain, changes), dir, deltas)?;
        Ok(Tree {
            other_damaged,
            stale: Cell::new(stale),
            ..Tree::with(dev, core)
        })
    }

    /// If only one page of a pair holds its root slot, write it to the other one too, and make that durable: a crash
    /// came between the two writes, or the page is damaged.
    ///
    /// Also for the slot that [`Tree::open`] did not take: if its other page could not be read, a checkpoint that a crash
    /// left may be there. The next checkpoint gets the same number, and `open` could not tell the two apart.
    ///
    /// The caller does this once it has accepted the tree, and before it writes over anything that the checkpoint before
    /// this one needs.
    pub async fn repair_slot(&self) -> Result<()> {
        let mut written = false;
        for (addr, buf) in self.stale.take() {
            // a page that takes no write is no reason to refuse a store whose other page is good
            written |= self.write(addr, buf).await.0.is_ok();
        }
        if written {
            self.dev.sync().await.map_err(Error::Io)?;
        }
        Ok(())
    }

    /// `Err`: the tree is poisoned.
    pub fn usable(&self) -> Result<()> {
        if self.poisoned.get() {
            Err(Error::Poisoned)
        } else {
            Ok(())
        }
    }

    /// Wait until the page a step wants may be usable: read it, or wait for the task that reads or writes it.
    ///
    /// The caller runs its step again afterwards, and comes back here if the page is still not usable.
    async fn make_available(&self, want: Want) -> Result<()> {
        let addr = want.child.addr;
        let (state, psz, block) = {
            let core = self.core.borrow();
            (core.cache.state_of(addr), core.page_size(), core.block_of(addr))
        };
        match state {
            PageState::Ready => return Ok(()),
            PageState::Busy => {
                // a checkpoint that was dropped while it wrote the page never gives it back
                self.usable()?;
                self.changed.wait().await;
                return Ok(());
            }
            PageState::Absent => {}
        }
        if !self.loading.borrow_mut().insert(addr) {
            // another task reads this page
            self.changed.wait().await;
            return Ok(());
        }
        let _loading = Loading(self, addr);
        let (r, buf) = self.dev.read_at(block, self.dev.alloc_for_read(psz)).await;
        self.reads.set(self.reads.get() + 1);
        r.map_err(Error::Io).and_then(|()| {
            let mut core = self.core.borrow_mut();
            let limit = core.cache_pages();
            core.install(want, buf, limit)
        })
    }

    /// Call `f` with the value of `key`, which lies in a page of the tree. `None`: there is no such key.
    ///
    /// `f` runs while the tree is borrowed: it must not call the tree.
    pub async fn get_with<R>(&self, key: &[u8], f: impl FnOnce(&[u8]) -> R) -> Result<Option<R>> {
        self.usable()?;
        loop {
            let want = {
                let core = self.core.borrow();
                match core.find(key) {
                    Ok(pos) => return Ok(pos.map(|pos| f(core.value(pos)))),
                    Err(Stop::Want(want)) => want,
                    Err(Stop::Err(e)) => return Err(e),
                }
            };
            self.make_available(want).await?;
        }
    }

    /// A copy of the value of `key`.
    #[cfg(test)]
    pub async fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.get_with(key, <[u8]>::to_vec).await
    }

    /// Call `f` with the greatest entry whose key is at most `key`. `None`: every key is greater.
    ///
    /// `f` runs while the tree is borrowed: it must not call the tree.
    pub async fn get_le_with<R>(&self, key: &[u8], f: impl FnOnce(&[u8], &[u8]) -> R) -> Result<Option<R>> {
        self.usable()?;
        loop {
            let want = {
                let core = self.core.borrow();
                match core.find_le(key) {
                    Ok(pos) => {
                        return Ok(pos.map(|pos| {
                            // the key is put together in a buffer that is kept, so a read allocates nothing
                            let mut key = self.key.take();
                            core.key_into(pos, &mut key);
                            let r = f(&key, core.value(pos));
                            self.key.replace(key);
                            r
                        }));
                    }
                    Err(Stop::Want(want)) => want,
                    Err(Stop::Err(e)) => return Err(e),
                }
            };
            self.make_available(want).await?;
        }
    }

    /// Deliver the entries from the cursor on, in key order, until the range ends or `f` breaks. The slices lie in a
    /// page of the tree. After a break the scan can go on with the same cursor.
    ///
    /// There are no snapshots: other calls run between the leaves of a scan, and the scan sees the tree as it is when
    /// it reaches each leaf. `f` runs while the tree is borrowed: it must not call the tree.
    pub async fn scan(&self, cur: &mut Cursor, mut f: impl FnMut(&[u8], &[u8]) -> ControlFlow<()>) -> Result<()> {
        self.usable()?;
        while !cur.is_done() {
            let step = self.core.borrow().scan_leaf(cur, &mut f);
            match step {
                Ok(ControlFlow::Break(())) => break,
                Ok(ControlFlow::Continue(())) => {}
                Err(Stop::Want(want)) => self.make_available(want).await?,
                Err(Stop::Err(e)) => return Err(e),
            }
        }
        Ok(())
    }

    /// Apply the operations of `batch`; see [`Tree::apply_if`].
    #[cfg(test)]
    pub async fn apply(&self, batch: &Batch) -> Result<()> {
        self.apply_if(batch.ops()?, || true).await.map(|_| ())
    }

    /// Apply `ops` in order, all or nothing, if `gate` agrees. Returns whether they were applied.
    ///
    /// Other calls see either none or all of them: they are applied in one step that does not wait.
    ///
    /// `gate` runs in the step that applies, right before the change. If it returns `false`, nothing is applied. The
    /// call returns in the step that applied, so what the caller does next (give the batch to a log, say) happens
    /// before any other task can run.
    pub async fn apply_if(&self, ops: Ops<'_>, mut gate: impl FnMut() -> bool) -> Result<bool> {
        self.usable()?;
        let mut misses = Misses::default();
        loop {
            if !gate() {
                return Ok(false);
            }
            let step = self.core.borrow_mut().apply(ops.clone(), &misses.damaged);
            match step {
                Ok(()) => return Ok(true),
                Err(Stop::Err(e)) => return Err(e),
                Err(Stop::Want(want)) => {
                    self.load_for_batch(want, &mut misses).await?;
                }
            }
        }
    }

    /// Bring a page that [`Core::apply`] asked for into memory. If it is damaged, the batch may do without it: that
    /// is an error only when the batch asks for it again.
    async fn load_for_batch(&self, want: Want, misses: &mut Misses) -> Result<()> {
        misses.note(want.child.addr, self.core.borrow().cache_pages())?;
        match self.make_available(want).await {
            Err(Error::Corrupt(_)) if !misses.damaged.contains(&want.child) => {
                misses.damaged.push(want.child);
                Ok(())
            }
            r => r,
        }
    }

    /// Set `key` to `val`.
    #[cfg(test)]
    pub async fn put(&self, key: &[u8], val: &[u8]) -> Result<()> {
        let mut b = Batch::new();
        b.put(key, val);
        self.apply(&b).await
    }

    /// Remove every key from `start` (included) to `end` (excluded). The leaves in between are not read.
    #[cfg(test)]
    pub async fn del_range(&self, start: &[u8], end: &[u8]) -> Result<()> {
        let mut b = Batch::new();
        b.del_range(start, end);
        self.apply(&b).await
    }

    /// Remove `key`.
    #[cfg(test)]
    pub async fn del(&self, key: &[u8]) -> Result<()> {
        let mut b = Batch::new();
        b.del(key);
        self.apply(&b).await
    }

    /// Make the tree as it is now the durable one. `meta`: bytes of the caller that [`Tree::meta`] returns after the
    /// next open.
    ///
    /// The checkpoint holds the tree of the moment it starts. Reads and changes go on while it is written: a change
    /// that meets a page the checkpoint has not written yet sets a copy aside for it first. A crash at any point
    /// leaves either the previous checkpoint or this one.
    pub async fn checkpoint(&self, meta: &[u8]) -> Result<()> {
        if meta.len() > meta::MAX_META {
            return Err(Error::BadConfig("checkpoint meta is too long"));
        }
        self.checkpoint_begin(|| ()).await?;
        self.checkpoint_end(meta).await
    }

    /// The first half of a checkpoint: write the pages and the bitmap, and make them durable.
    ///
    /// `at_freeze` runs in the step that starts the checkpoint: the tree it writes is the tree of that step. A caller
    /// with a log notes there which record is the last one in that tree.
    ///
    /// Every page goes to an address the previous checkpoint does not use, so that checkpoint stays whole.
    pub async fn checkpoint_begin(&self, at_freeze: impl FnOnce()) -> Result<()> {
        // without a hook there is no batch to refuse
        self.checkpoint_begin_with(|_, _| (), at_freeze).await.map(drop)
    }

    /// Like [`Tree::checkpoint_begin`], for a caller with state of its own that must be in the tree of the
    /// checkpoint, such as an allocator's map.
    ///
    /// `hook` fills a batch with the puts and deletes that bring that state up to date. The batch is applied in the
    /// very step that starts the checkpoint, right before `at_freeze`. If a page it needs is not in memory, nothing
    /// is applied, the page is loaded, and the hook is asked again with `true`: "the checkpoint has not started
    /// since your last answer, say everything again". Other calls ran in between, so the answer may differ. A hook
    /// can be asked more than once after a batch that was applied, so its puts must be plain state, not steps.
    ///
    /// `Ok(false)`: the hook's batch is too large. Nothing of it was read, no checkpoint started, and the tree works
    /// on. The next checkpoint asks its hook with `true`.
    ///
    /// If the call is dropped before the checkpoint started, nothing is lost and the tree works on. After that, the
    /// tree is poisoned.
    pub async fn checkpoint_begin_with(
        &self,
        hook: impl FnMut(&mut Batch, bool),
        at_freeze: impl FnOnce(),
    ) -> Result<bool> {
        self.usable()?;
        while self.flushing.replace(true) {
            self.changed.wait().await;
            // the one this call waited for may have failed
            self.usable()?;
        }
        let flushing = Flushing(self);
        let r = self.freeze_and_write(hook, at_freeze).await;
        if r.is_err() {
            self.poisoned.set(true);
        }
        if matches!(r, Ok(true)) {
            // it goes on: `checkpoint_end` or `checkpoint_abort` ends it
            std::mem::forget(flushing);
        }
        r
    }

    async fn freeze_and_write(&self, mut hook: impl FnMut(&mut Batch, bool), at_freeze: impl FnOnce()) -> Result<bool> {
        // open would refuse this checkpoint; the one before it stays
        if self.core.borrow().seq() >= meta::MAX_SEQ {
            return Err(Error::Corrupt("the tree is out of checkpoint numbers".into()));
        }
        // the entries of the dirty leaves are built ahead, a slice per step, so that the freeze step stays short
        while self.core.borrow_mut().draft(DRAFT_SLICE) {
            Yield(false).await;
        }
        let (mut last, mut tries) = (None, 0);
        let (mut batch, mut misses) = (Batch::new(), Misses::default());
        let pages = loop {
            let want = match self.freeze_step(&mut hook, &mut batch, &misses.damaged)? {
                Freeze::Done(pages) => break pages,
                Freeze::Again => continue,
                Freeze::TooLarge => return Ok(false),
                // a checkpoint must not hold dead subtrees: after it, nothing would remember to free them
                Freeze::Dead(want) => {
                    self.load_dead(want).await?;
                    continue;
                }
                Freeze::Hook(want) => {
                    self.load_for_batch(want, &mut misses).await?;
                    continue;
                }
                Freeze::Fold(want) => want,
            };
            if self.loading.borrow().contains(&want.child.addr) {
                // another task reads that page: wait for it
                self.changed.wait().await;
                continue;
            }
            // the same page wanted again and again, or a page that does not load: leave that chain as it is
            tries = if last == Some(want.child.addr) { tries + 1 } else { 0 };
            last = Some(want.child.addr);
            if matches!(self.make_available(want).await, Err(Error::Corrupt(_))) || tries >= 8 {
                self.core.borrow_mut().skip_fold();
            }
        };
        at_freeze();
        self.write_pages(pages).await?;
        Ok(true)
    }

    /// One try to start a checkpoint, in one step: give up dead subtrees, fold old chains, put the caller's state,
    /// freeze. Whatever needs a page that is not in memory stops the try; the caller loads the page and tries again.
    fn freeze_step(
        &self,
        hook: &mut impl FnMut(&mut Batch, bool),
        batch: &mut Batch,
        damaged: &[ChildRef],
    ) -> Result<Freeze> {
        let mut core = self.core.borrow_mut();
        if let Some(want) = core.reap() {
            return Ok(Freeze::Dead(want));
        }
        loop {
            match core.fold() {
                Ok(()) => break,
                Err(Stop::Want(want)) => return Ok(Freeze::Fold(want)),
                // the way to the leaf is damaged: leave that chain as it is, like one whose leaf does not load
                Err(Stop::Err(Error::Corrupt(_))) => core.skip_fold(),
                Err(Stop::Err(e)) => return Err(e),
            }
        }
        // the hook must be free to look at its own things, not at a tree that is borrowed
        drop(core);
        batch.clear();
        hook(batch, self.hook_given.replace(true));
        let mut core = self.core.borrow_mut();
        if !batch.is_empty() {
            let Ok(ops) = batch.ops() else {
                return Ok(Freeze::TooLarge);
            };
            match core.apply(ops, damaged) {
                Ok(()) => {}
                Err(Stop::Err(e)) => return Err(e),
                Err(Stop::Want(want)) => return Ok(Freeze::Hook(want)),
            }
            // a range delete of the hook left subtrees to give up first
            if core.has_dead() {
                return Ok(Freeze::Again);
            }
        }
        // open would refuse this checkpoint; the one before it stays
        if core.height() > meta::MAX_HEIGHT {
            return Err(Error::Corrupt("the tree is too high".into()));
        }
        // the freeze settles leaves: its cost grows with the dirty leaves
        let start = std::time::Instant::now();
        let pages = core.freeze();
        self.hook_given.set(false);
        self.freeze_max.set(self.freeze_max.get().max(start.elapsed()));
        Ok(Freeze::Done(pages))
    }

    /// Bring a page that [`Core::reap`] asked for into memory: a dead interior page, so that its children can be given
    /// up, or a page of the living tree on the way to a page that may be dead. A dead page that is damaged leaks, with
    /// what lies below it. A living page that cannot be read is an error for the calls that need it, not here.
    async fn load_dead(&self, want: Want) -> Result<()> {
        let r = self.make_available(want).await;
        let mut core = self.core.borrow_mut();
        match r {
            Err(_) if core.is_way_lost(want) => Ok(()),
            Err(Error::Corrupt(_)) => {
                core.forget_dead(want.child.addr);
                Ok(())
            }
            r => r,
        }
    }

    /// Give up the pages of every subtree a range delete unlinked. A checkpoint does this by itself.
    pub async fn reap(&self) -> Result<()> {
        self.usable()?;
        loop {
            let want = self.core.borrow_mut().reap();
            match want {
                None => return Ok(()),
                Some(want) => self.load_dead(want).await?,
            }
        }
    }

    /// Dead subtrees that could not be read, and so leaked.
    #[cfg(test)]
    pub fn leaked(&self) -> u64 {
        self.core.borrow().leaked()
    }

    /// The second half: write the root slot. When it is durable, this checkpoint is the current one and the pages
    /// only the previous one used are free.
    pub async fn checkpoint_end(&self, meta: &[u8]) -> Result<()> {
        assert!(self.flushing.get(), "checkpoint_end without checkpoint_begin");
        // a checkpoint that began and did not end leaves the tree unusable
        let _flushing = Flushing(self);
        if meta.len() > meta::MAX_META {
            return Err(Error::BadConfig("checkpoint meta is too long"));
        }
        self.write_slot(meta).await
    }

    /// Give up a checkpoint that began and did not end, if there is one: the tree is poisoned, and no call waits for it.
    pub fn checkpoint_abort(&self) {
        if self.flushing.get() {
            drop(Flushing(self));
        }
    }

    async fn write(&self, addr: u64, buf: D::Buf) -> (Result<()>, D::Buf) {
        let block = self.core.borrow().block_of(addr);
        self.writes.set(self.writes.get() + 1);
        let (r, buf) = self.dev.write_at(block, buf).await;
        (r.map_err(Error::Io), buf)
    }

    async fn write_pages(&self, pages: usize) -> Result<()> {
        // Children before parents, the root last: that is the order in which the pages are *taken*, because taking a
        // page puts its checksum into its parent. The writes themselves need no order, so many are in flight: nothing
        // names these pages before the root slot is written, and that waits for all of them.
        self.in_flight(pages, |i| {
            let (addr, buf, live) = self.core.borrow_mut().ckpt_take(i);
            async move {
                let (r, buf) = self.write(addr, buf).await;
                self.core.borrow_mut().ckpt_wrote(addr, buf, live, r.is_ok());
                self.changed.notify();
                r
            }
        })
        .await?;
        // the delta pages are filled a window at a time, between the steps of other tasks; the directory is last
        loop {
            let mut extra = self.core.borrow_mut().ckpt_extra_pages(WINDOW).into_iter();
            if extra.len() == 0 {
                break;
            }
            self.in_flight(extra.len(), |_| {
                let (addr, buf) = extra.next().expect("counted");
                async move { self.write(addr, buf).await.0 }
            })
            .await?;
        }
        let mut bitmap = self.core.borrow_mut().ckpt_bitmap_pages().into_iter();
        self.in_flight(bitmap.len(), |_| {
            let (addr, buf) = bitmap.next().expect("counted");
            async move { self.write(addr, buf).await.0 }
        })
        .await?;
        self.dev.sync().await.map_err(Error::Io)
    }

    /// Run `count` pieces of work, `start(0)`, `start(1)`, ... in that order, with up to [`WINDOW`] of them in flight.
    /// Returns when all that were started have ended. After a failure no more are started, and the first error is
    /// returned.
    async fn in_flight<F: Future<Output = Result<()>>>(
        &self,
        count: usize,
        mut start: impl FnMut(usize) -> F,
    ) -> Result<()> {
        let mut flying: Vec<std::pin::Pin<Box<F>>> = Vec::new();
        let (mut next, mut failed) = (0, None);
        std::future::poll_fn(|cx| {
            loop {
                while failed.is_none() && next < count && flying.len() < WINDOW {
                    flying.push(Box::pin(start(next)));
                    next += 1;
                }
                let before = flying.len();
                flying.retain_mut(|f| match f.as_mut().poll(cx) {
                    std::task::Poll::Ready(r) => {
                        if let Err(e) = r {
                            failed.get_or_insert(e);
                        }
                        false
                    }
                    std::task::Poll::Pending => true,
                });
                if flying.is_empty() && (next == count || failed.is_some()) {
                    return std::task::Poll::Ready(());
                }
                if flying.len() == before {
                    // nothing ended: every one in flight left its waker with the device
                    return std::task::Poll::Pending;
                }
            }
        })
        .await;
        failed.map_or(Ok(()), Err)
    }

    async fn write_slot(&self, meta: &[u8]) -> Result<()> {
        let ([addr, copy], buf) = self.core.borrow_mut().ckpt_slot_page(meta);
        let (r, buf) = self.write(addr, buf).await;
        r?;
        self.write(copy, buf).await.0?;
        self.dev.sync().await.map_err(Error::Io)?;
        self.core.borrow_mut().ckpt_done(meta);
        Ok(())
    }

    /// The caller's bytes of the latest checkpoint.
    pub fn meta(&self) -> Vec<u8> {
        self.core.borrow().meta().to_vec()
    }

    /// True if a page of the root slot that [`Tree::open`] did not take is not valid: a crash tore it, or it is damaged.
    /// If it was of a newer checkpoint, this tree is not that of the latest one.
    pub fn other_damaged(&self) -> bool {
        self.other_damaged
    }

    /// Pages of the device that are free.
    pub fn free_pages(&self) -> u64 {
        self.core.borrow().free_pages()
    }

    /// Walk the whole tree, loading what is not in memory, and check its shape. Returns the number of keys.
    ///
    /// The check needs every page in memory at once, so the cache limit does not apply while it runs.
    ///
    /// The tree is brought in level by level first, many pages at a time. The walk that checks starts again from
    /// the root whenever it meets a page that is not in memory, so on a tree that is mostly on the device it would
    /// otherwise walk once for every page.
    pub async fn check(&self) -> Result<usize> {
        self.reap().await?;
        let _no_limit = NoLimit::new(&self.core);
        self.load_and_check().await
    }

    async fn load_and_check(&self) -> Result<usize> {
        loop {
            let absent = self.core.borrow().absent();
            if absent.is_empty() {
                break;
            }
            let mut absent = absent.into_iter();
            self.in_flight(absent.len(), |_| {
                let want = absent.next().expect("counted");
                self.make_available(want)
            })
            .await?;
        }
        // a call that ran meanwhile may have changed the tree: the walk still loads what it misses
        loop {
            let step = self.core.borrow().check();
            match step {
                Ok(keys) => return Ok(keys),
                Err(Stop::Err(e)) => return Err(e),
                Err(Stop::Want(want)) => self.make_available(want).await?,
            }
        }
    }

    /// Levels of the tree: 1 when the root is a leaf.
    #[cfg(test)]
    pub fn height(&self) -> u8 {
        self.core.borrow().height()
    }

    /// Pages read from the device and pages written to it (tree pages, bitmap pages and root slots) so far.
    pub fn io_counts(&self) -> (u64, u64) {
        (self.reads.get(), self.writes.get())
    }

    /// Chains whose leaf could not be loaded for folding.
    pub fn fold_skipped(&self) -> u64 {
        self.core.borrow().fold_skipped()
    }

    /// The longest freeze step so far: the one step of a checkpoint that other calls of the tree wait for.
    pub fn freeze_max(&self) -> std::time::Duration {
        self.freeze_max.get()
    }

    /// Number of delta pages on the device, and bytes of delta chains in memory.
    pub fn delta_stats(&self) -> (usize, usize) {
        self.core.borrow().delta_stats()
    }

    /// Number of dirty pages in memory.
    pub fn dirty_pages(&self) -> usize {
        self.core.borrow().cache.dirty_pages()
    }

    /// Number of pages evicted so far.
    #[cfg(test)]
    pub fn evictions(&self) -> u64 {
        self.core.borrow().cache.evictions()
    }

    /// Number of pages in memory.
    #[cfg(test)]
    pub fn pages_in_memory(&self) -> usize {
        self.core.borrow().pages_in_memory()
    }

    /// Forget every clean page, so that the next use loads it again.
    #[cfg(test)]
    pub fn evict_clean(&self) {
        self.core.borrow_mut().cache.evict_clean();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::io::sim::{Rng, SimDevice, block_on, poll_once};
    use crate::tree::page;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    pub const PSZ: usize = 4096;
    const CFG: Config = Config {
        page_size: PSZ,
        ..Config::DEFAULT
    };

    /// The tree with blocking calls, for tests.
    pub struct T(pub Tree<Rc<SimDevice>>);

    /// A new tree on `dev`.
    pub fn on(dev: Rc<SimDevice>) -> T {
        T(block_on(Tree::create(dev, CFG)).unwrap())
    }

    /// The tree of the latest checkpoint on `dev`.
    pub fn open(dev: Rc<SimDevice>) -> T {
        T(block_on(Tree::open(dev, CFG)).unwrap())
    }

    /// The tree of the latest checkpoint on `dev`, with another configuration.
    pub fn open_with(dev: Rc<SimDevice>, cfg: Config) -> T {
        T(block_on(Tree::open(dev, cfg)).unwrap())
    }

    pub fn tree() -> T {
        on(Rc::new(SimDevice::new(4096, 1 << 16, 0)))
    }

    impl T {
        pub fn put(&mut self, k: &[u8], v: &[u8]) -> Result<()> {
            block_on(self.0.put(k, v))
        }
        pub fn get(&mut self, k: &[u8]) -> Option<Vec<u8>> {
            block_on(self.0.get(k)).unwrap()
        }
        pub fn get_with<R>(&mut self, k: &[u8], f: impl FnOnce(&[u8]) -> R) -> Option<R> {
            block_on(self.0.get_with(k, f)).unwrap()
        }
        pub fn get_le_with<R>(&mut self, k: &[u8], f: impl FnOnce(&[u8], &[u8]) -> R) -> Option<R> {
            block_on(self.0.get_le_with(k, f)).unwrap()
        }
        /// Remove `k` and say whether it was there.
        pub fn del(&mut self, k: &[u8]) -> bool {
            let found = self.get(k).is_some();
            block_on(self.0.del(k)).unwrap();
            found
        }
        pub fn apply(&mut self, b: &Batch) -> Result<()> {
            block_on(self.0.apply(b))
        }
        pub fn scan(&mut self, cur: &mut Cursor, f: impl FnMut(&[u8], &[u8]) -> ControlFlow<()>) {
            block_on(self.0.scan(cur, f)).unwrap()
        }
        pub fn check(&mut self) -> Result<usize> {
            block_on(self.0.check())
        }
        pub fn height(&self) -> u8 {
            self.0.height()
        }
        pub fn flush(&mut self) {
            block_on(self.0.checkpoint(&[])).unwrap()
        }
        fn dev(&self) -> Rc<SimDevice> {
            self.0.dev.clone()
        }
        /// Like [`T::reopen`], with another configuration.
        pub fn reopen_with(&mut self, cfg: Config) -> T {
            self.flush();
            T(block_on(Tree::open(self.dev(), cfg)).unwrap())
        }
        /// The tree as a restart finds it: a new tree on the same device, from a checkpoint made now.
        pub fn reopen(&mut self) -> T {
            self.flush();
            open(self.dev())
        }
    }

    /// A key that sorts like `n` and is `len` bytes long.
    pub fn key(n: u64, len: usize) -> Vec<u8> {
        let mut k = format!("{n:08}").into_bytes();
        k.resize(len.max(8), b'.');
        k
    }

    fn assert_same(t: &mut T, model: &BTreeMap<Vec<u8>, Vec<u8>>) {
        assert_eq!(t.check(), Ok(model.len()));
        for (k, v) in model {
            assert_eq!(t.get(k).as_deref(), Some(v.as_slice()));
        }
    }

    #[test]
    fn an_empty_tree_finds_nothing() {
        let mut t = tree();
        assert_eq!(t.get(b"k"), None);
        assert_eq!(t.check(), Ok(0));
        assert_eq!(t.height(), 1);
    }

    #[test]
    fn put_get_del_on_one_leaf() {
        let mut t = tree();
        t.put(b"b", b"2").unwrap();
        t.put(b"a", b"1").unwrap();
        assert_eq!(t.get(b"a").as_deref(), Some(&b"1"[..]));
        t.put(b"a", b"one").unwrap();
        assert_eq!(t.get(b"a").as_deref(), Some(&b"one"[..]));
        assert_eq!(t.get_with(b"b", |v| v.len()), Some(1));
        assert!(t.del(b"a"));
        assert!(!t.del(b"a"));
        assert_eq!(t.get(b"a"), None);
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn the_empty_key_is_a_key() {
        let mut t = tree();
        t.put(b"", b"empty").unwrap();
        t.put(b"a", b"1").unwrap();
        assert_eq!(t.get(b"").as_deref(), Some(&b"empty"[..]));
        assert!(t.del(b""));
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn entries_over_the_limits_are_refused() {
        let mut t = tree();
        let long_key = vec![0; page::max_key(PSZ) + 1];
        assert!(matches!(t.put(&long_key, b""), Err(Error::KeyTooLong { .. })));
        let big = vec![0; page::max_entry(PSZ)];
        assert!(matches!(t.put(b"k", &big), Err(Error::EntryTooLarge { .. })));
        assert_eq!(t.put(b"", &big), Ok(()), "exactly the limit fits");
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_bad_page_size_is_refused() {
        for page_size in [1000, 2048, 5000, 65536] {
            let r = block_on(Tree::create(
                Rc::new(SimDevice::new(4096, 16, 0)),
                Config {
                    page_size,
                    ..Config::DEFAULT
                },
            ));
            assert!(matches!(r, Err(Error::BadConfig(_))), "{page_size}");
        }
        let r = block_on(Tree::create(
            Rc::new(SimDevice::new(8192, 16, 0)),
            Config {
                page_size: 4096,
                ..Config::DEFAULT
            },
        ));
        assert!(matches!(r, Err(Error::BadConfig(_))), "smaller than a block");
    }

    #[test]
    fn the_tree_grows_by_splits_and_keeps_every_key() {
        let mut t = tree();
        let mut model = BTreeMap::new();
        // ascending, descending and the largest entries
        for n in (0..3000).chain((3000..6000).rev()) {
            let (k, v) = (key(n, 8), vec![n as u8; 300]);
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        for n in 6000..6200 {
            let k = key(n, page::max_key(PSZ));
            let v = vec![1; page::max_entry(PSZ) - k.len()];
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        assert!(t.height() >= 3, "height {}", t.height());
        assert_same(&mut t, &model);
    }

    #[test]
    fn the_check_finds_a_child_that_holds_keys_of_the_next_one() {
        // A lookup of such a key goes to the next child and finds nothing, though the keys of the tree are in order.
        for (damage, why) in [(1, "key above its range"), (0, "separators out of order")] {
            let mut t = tree();
            for n in 0..200 {
                t.put(&key(n, 8), &[7; 300]).unwrap();
            }
            assert_eq!((t.height(), t.check()), (2, Ok(200)));
            {
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                // the key of entry 2 becomes a key that lies in child 1, or the key of entry 1 again
                let first: u64 = String::from_utf8_lossy(page::suffix(root, 1)).parse().unwrap();
                let child = page::child(root, 2);
                page::remove(root, 2);
                assert!(page::insert_child(root, 2, &key(first + damage, 8), child));
            }
            match t.check() {
                Err(Error::Corrupt(found)) => assert!(found.ends_with(why), "{found}"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn deleting_everything_leaves_one_empty_leaf() {
        let mut t = tree();
        for n in 0..4000 {
            t.put(&key(n, 8), &[0; 200]).unwrap();
        }
        assert!(t.height() >= 3);
        // from the middle outwards, so pages empty in no simple order
        for n in (0..2000).flat_map(|i| [2000 + i, 1999 - i]) {
            assert!(t.del(&key(n, 8)));
        }
        assert_eq!(t.check(), Ok(0));
        assert_eq!(t.height(), 1);
        assert_eq!(t.0.pages_in_memory(), 1, "every other page was dropped");
    }

    #[test]
    fn random_operations_match_a_model() {
        for seed in 0..8 {
            let mut rng = Rng::new(seed);
            let mut t = tree();
            let mut model = BTreeMap::new();
            // phases that grow and phases that shrink, so the height goes up and down
            for phase in 0..6 {
                let del_weight = if phase % 2 == 0 { 2 } else { 7 };
                for _ in 0..3000 {
                    let k = key(rng.below(1500), 8 + rng.below(40) as usize);
                    if rng.below(10) < del_weight {
                        assert_eq!(t.del(&k), model.remove(&k).is_some());
                    } else {
                        let v = rng.bytes_below(900);
                        t.put(&k, &v).unwrap();
                        model.insert(k, v);
                    }
                }
                assert_same(&mut t, &model);
            }
        }
    }
    #[test]
    fn a_batch_applies_its_operations_in_order() {
        let mut t = tree();
        t.put(b"old", b"1").unwrap();
        let mut b = Batch::new();
        b.put(b"a", b"1")
            .put(b"a", b"2")
            .del(b"old")
            .put(b"b", b"1")
            .del(b"b")
            .del(b"none");
        t.apply(&b).unwrap();
        assert_eq!(t.get(b"a").as_deref(), Some(&b"2"[..]), "the later put wins");
        assert_eq!(t.get(b"old"), None);
        assert_eq!(t.get(b"b"), None, "put then del leaves nothing");
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_batch_with_a_bad_operation_changes_nothing() {
        let mut t = tree();
        t.put(b"keep", b"1").unwrap();
        let mut b = Batch::new();
        b.put(b"new", b"1").del(b"keep").put(b"big", &vec![0; PSZ]);
        assert!(matches!(t.apply(&b), Err(Error::EntryTooLarge { .. })));
        assert_eq!(t.get(b"new"), None);
        assert_eq!(t.get(b"keep").as_deref(), Some(&b"1"[..]));
        let mut b = Batch::new();
        b.put(b"new", b"1").del(&vec![0; PSZ]);
        assert!(matches!(t.apply(&b), Err(Error::KeyTooLong { .. })));
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_batch_may_empty_a_leaf_and_fill_it_again() {
        let mut t = tree();
        for n in 0..2000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        // delete a run of keys that covers whole leaves, then put some of them back, all in one batch
        let mut b = Batch::new();
        for n in 500..900 {
            b.del(&key(n, 8));
        }
        for n in (500..900).step_by(7) {
            b.put(&key(n, 8), b"back");
        }
        t.apply(&b).unwrap();
        assert_eq!(t.check(), Ok(2000 - 400 + 58));
        assert_eq!(t.get(&key(507, 8)).as_deref(), Some(&b"back"[..]));
        assert_eq!(t.get(&key(508, 8)), None);
    }

    #[test]
    fn a_batch_may_name_keys_of_a_leaf_that_it_empties_and_unlinks() {
        // After the batch, every key of an unlinked leaf leads to another leaf, which is not in memory if the batch
        // names no key of it: to the leaf before it, or to the next one if it was the first leaf of its parent.
        // `again`: a put and a delete empty the first leaf of the batch a second time.
        for (from, again) in (0..14).flat_map(|from| [(from, false), (from, true)]) {
            for n in 1..30 {
                let mut t = tree();
                let mut model = Model::new();
                for i in 0..100 {
                    t.put(&key(i, 8), &[0; 300]).unwrap();
                    model.insert(key(i, 8), vec![0; 300]);
                }
                let mut t = t.reopen();
                let mut b = Batch::new();
                for i in from..from + n {
                    b.del(&key(i, 8));
                    model.remove(&key(i, 8));
                }
                if again {
                    b.put(&key(from, 8), b"x").del(&key(from, 8));
                }
                t.apply(&b).unwrap();
                assert_same(&mut t, &model);
                assert_same(&mut t.reopen(), &model);
            }
        }
    }

    #[test]
    fn low_keys_come_back_after_the_first_leaves_are_gone() {
        // the first separator of the parent is then above the keys that are put, and its first child splits below it
        for (len, range) in [(300, false), (600, false), (600, true)] {
            for n in 1..40 {
                let mut t = tree();
                let mut model = Model::new();
                for i in 0..400 {
                    t.put(&key(i, 8), &vec![0; len]).unwrap();
                    model.insert(key(i, 8), vec![0; len]);
                }
                let mut b = Batch::new();
                if range {
                    b.del_range(&key(0, 8), &key(n, 8));
                } else {
                    for i in 0..n {
                        b.del(&key(i, 8));
                    }
                }
                t.apply(&b).unwrap();
                for i in 0..n {
                    t.put(&key(i, 8), &vec![1; len]).unwrap();
                    model.insert(key(i, 8), vec![1; len]);
                    t.check().unwrap();
                }
                assert_same(&mut t.reopen(), &model);
            }
        }
    }

    #[test]
    fn low_keys_come_back_below_a_parent_that_is_full() {
        // the first separator is short and the keys that come back are long: the parent has no room for the lowest key
        // of its first child, and is split for it
        let mut t = tree();
        let mut keys = 0;
        while t.height() < 3 {
            t.put(&key(keys, 8), &[0; 300]).unwrap();
            keys += 1;
        }
        // one key less, and the root is full and not split yet
        let mut t = tree();
        let mut model = Model::new();
        for i in 0..keys - 1 {
            t.put(&key(i, 8), &[0; 300]).unwrap();
            model.insert(key(i, 8), vec![0; 300]);
        }
        assert_eq!(t.height(), 2);
        del_range(&mut t, &mut model, &key(0, 8), &key(20, 8));
        for i in 0..20 {
            let k = key(i, page::max_key(PSZ));
            t.put(&k, &[1; 300]).unwrap();
            model.insert(k, vec![1; 300]);
            assert_eq!(t.check(), Ok(model.len()));
        }
        assert_eq!(t.height(), 3);
        assert_same(&mut t.reopen(), &model);
    }

    #[test]
    fn keys_come_back_where_whole_subtrees_are_gone() {
        // Pages of every level split below the first separator of their parent, and not only at the left edge of the
        // tree. The keys that come back have any length.
        for seed in 0..6 {
            let mut rng = Rng::new(seed);
            let mut t = tree();
            let mut model = Model::new();
            let max = page::max_key(PSZ) as u64;
            for n in 0..1200 {
                let k = key(n, 8 + rng.below(max - 7) as usize);
                t.put(&k, &[0; 300]).unwrap();
                model.insert(k, vec![0; 300]);
            }
            assert!(t.height() >= 4, "height {}", t.height());
            for _ in 0..4 {
                let from = rng.below(1000);
                let to = from + 1 + rng.below(400);
                del_range(&mut t, &mut model, &key(from, 8), &key(to, 8));
                for i in 0..200 {
                    let k = key(from + rng.below(to - from), 8 + rng.below(max - 7) as usize);
                    let v = rng.bytes_below(480);
                    t.put(&k, &v).unwrap();
                    model.insert(k, v);
                    assert_eq!(t.check(), Ok(model.len()));
                    // a page in memory must be named as it was written, or it cannot be read again
                    if i % 20 == 0 {
                        t.flush();
                        t.0.evict_clean();
                    }
                }
            }
            assert_same(&mut t, &model);
            assert_same(&mut t.reopen(), &model);
        }
    }

    #[test]
    fn a_batch_that_splits_pages_on_its_way_still_finds_every_key() {
        // The apply phase goes the ways the prepare phase found, as long as the shape of the tree is the same. This
        // batch changes the shape many times: its puts split leaves and interior pages, and the operations after
        // each split must find their keys in the tree as it is then.
        let mut t = tree();
        let mut model = BTreeMap::new();
        for n in (0..2000).step_by(4) {
            t.put(&key(n, 12), &[1; 300]).unwrap();
            model.insert(key(n, 12), vec![1; 300]);
        }
        let height = t.height();
        let mut b = Batch::new();
        for n in 0..2000u64 {
            match n % 4 {
                // overwrite: the same way as before, no split
                0 if n % 8 == 0 => {
                    b.put(&key(n, 12), &[2; 300]);
                    model.insert(key(n, 12), vec![2; 300]);
                }
                0 => {
                    b.del(&key(n, 12));
                    model.remove(&key(n, 12));
                }
                // new keys between the old ones: these split
                _ => {
                    b.put(&key(n, 12), &[3; 700]);
                    model.insert(key(n, 12), vec![3; 700]);
                }
            }
        }
        t.apply(&b).unwrap();
        assert!(t.height() > height, "the batch made the tree grow");
        assert_same(&mut t, &model);
        t.flush();
        assert_same(&mut t.reopen(), &model);
    }

    #[test]
    fn random_batches_match_a_model() {
        for seed in 0..6 {
            let mut rng = Rng::new(seed);
            let mut t = tree();
            let mut model = BTreeMap::new();
            let mut b = Batch::new();
            for round in 0..1500 {
                b.clear();
                // some rounds mostly delete, so leaves empty inside a batch
                let del_weight = if (round / 100) % 2 == 0 { 3 } else { 8 };
                for _ in 0..1 + rng.below(25) {
                    let k = key(rng.below(1200), 8 + rng.below(30) as usize);
                    if rng.below(10) < del_weight {
                        b.del(&k);
                        model.remove(&k);
                    } else {
                        let v = rng.bytes_below(900);
                        b.put(&k, &v);
                        model.insert(k, v);
                    }
                }
                t.apply(&b).unwrap();
                if round % 100 == 99 {
                    assert_same(&mut t, &model);
                }
            }
        }
    }

    // ---------------------------------------------------------------- ordered reads

    type Model = BTreeMap<Vec<u8>, Vec<u8>>;

    fn filled(n: u64, rng: &mut Rng) -> (T, Model) {
        let mut t = tree();
        let mut model = Model::new();
        for _ in 0..n {
            let (k, v) = (key(rng.below(5000), 8), rng.bytes_below(700));
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        (t, model)
    }

    fn collect(t: &mut T, cur: &mut Cursor, max: usize) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut out = Vec::new();
        t.scan(cur, |k, v| {
            out.push((k.to_vec(), v.to_vec()));
            if out.len() == max {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        out
    }

    fn range(model: &Model, start: &[u8], end: Option<&[u8]>) -> Vec<(Vec<u8>, Vec<u8>)> {
        model
            .iter()
            .filter(|(k, _)| k.as_slice() >= start && end.is_none_or(|e| k.as_slice() < e))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    #[test]
    fn a_scan_of_an_empty_tree_delivers_nothing() {
        let mut t = tree();
        let mut cur = Cursor::new(b"", None);
        assert!(collect(&mut t, &mut cur, usize::MAX).is_empty());
        assert!(cur.is_done());
    }

    #[test]
    fn a_full_scan_delivers_every_entry_in_order() {
        let (mut t, model) = filled(3000, &mut Rng::new(1));
        assert!(t.height() >= 3);
        let got = collect(&mut t, &mut Cursor::new(b"", None), usize::MAX);
        assert_eq!(got, range(&model, b"", None));
    }

    #[test]
    fn a_scan_respects_both_bounds() {
        let mut rng = Rng::new(2);
        let (mut t, model) = filled(3000, &mut rng);
        for _ in 0..300 {
            let (a, b) = (key(rng.below(5200), 8), key(rng.below(5200), 8));
            let end = (rng.below(4) > 0).then_some(b.as_slice());
            let mut cur = Cursor::new(&a, end);
            assert_eq!(collect(&mut t, &mut cur, usize::MAX), range(&model, &a, end));
            assert!(cur.is_done());
        }
    }

    #[test]
    fn a_stopped_scan_goes_on_where_it_stopped() {
        let (mut t, model) = filled(2000, &mut Rng::new(3));
        for chunk in [1, 2, 7, 100] {
            let mut cur = Cursor::new(b"", None);
            let mut got = Vec::new();
            while !cur.is_done() {
                let part = collect(&mut t, &mut cur, chunk);
                assert!(part.len() <= chunk);
                got.extend(part);
            }
            assert_eq!(got, range(&model, b"", None), "chunk {chunk}");
        }
    }

    #[test]
    fn a_scan_stays_correct_when_the_tree_changes_between_steps() {
        let mut rng = Rng::new(4);
        let (mut t, mut model) = filled(2000, &mut rng);
        let mut cur = Cursor::new(b"", None);
        let mut got = Vec::new();
        while !cur.is_done() {
            let part = collect(&mut t, &mut cur, 50);
            let Some((last, _)) = part.last().cloned() else {
                break;
            };
            got.extend(part);
            // change only keys above the last one delivered, so the model can say what the scan must still deliver
            for _ in 0..40 {
                let k = key(rng.below(5000), 8);
                if k <= last {
                    continue;
                }
                if rng.below(2) == 0 {
                    t.del(&k);
                    model.remove(&k);
                } else {
                    let v = rng.bytes_below(700);
                    t.put(&k, &v).unwrap();
                    model.insert(k, v);
                }
            }
        }
        assert_eq!(got, range(&model, b"", None));
        assert_eq!(t.check(), Ok(model.len()));
    }

    #[test]
    fn get_le_finds_the_greatest_entry_at_or_below_a_key() {
        let mut rng = Rng::new(5);
        let (mut t, model) = filled(3000, &mut rng);
        let probes = (0..2000).map(|_| key(rng.below(5200), 8));
        for k in probes.chain([Vec::new(), b"zzzz".to_vec()]) {
            let want = model.range(..=k.clone()).next_back();
            let got = t.get_le_with(&k, |k, v| (k.to_vec(), v.to_vec()));
            assert_eq!(got.as_ref().map(|(k, v)| (k, v)), want);
        }
    }

    #[test]
    fn get_le_looks_into_the_leaf_before() {
        let mut t = tree();
        for n in 0..2000 {
            t.put(&key(2 * n, 8), &[0; 300]).unwrap();
        }
        // every odd key lies between two entries; some of them just before the first key of a leaf
        for n in 0..1999 {
            let got = t.get_le_with(&key(2 * n + 1, 8), |k, _| k.to_vec());
            assert_eq!(got, Some(key(2 * n, 8)));
        }
        assert_eq!(t.get_le_with(b"", |_, _| ()), None);
    }

    // ---------------------------------------------------------------- on the device

    #[test]
    fn a_flushed_tree_is_found_again_by_a_new_tree() {
        let mut rng = Rng::new(9);
        let (mut t, model) = filled(4000, &mut rng);
        let mut again = t.reopen();
        assert_eq!(again.0.pages_in_memory(), 0, "nothing is loaded before it is needed");
        assert_same(&mut again, &model);
        let got = collect(&mut again, &mut Cursor::new(b"", None), usize::MAX);
        assert_eq!(got, range(&model, b"", None));
    }

    #[test]
    fn a_point_read_loads_one_page_per_level() {
        let (mut t, model) = filled(4000, &mut Rng::new(10));
        let mut again = t.reopen();
        let (k, v) = model.iter().next().unwrap();
        assert_eq!(again.get(k).as_ref(), Some(v));
        assert_eq!(again.0.pages_in_memory(), again.height() as usize);
    }

    #[test]
    fn changes_after_a_flush_are_flushed_too() {
        let mut rng = Rng::new(11);
        let (mut t, mut model) = filled(3000, &mut rng);
        for round in 0..5 {
            t.flush();
            if round % 2 == 0 {
                t.0.evict_clean();
            }
            for _ in 0..400 {
                let k = key(rng.below(5000), 8);
                if rng.below(3) == 0 {
                    t.del(&k);
                    model.remove(&k);
                } else {
                    let v = rng.bytes_below(700);
                    t.put(&k, &v).unwrap();
                    model.insert(k, v);
                }
            }
            assert_same(&mut t, &model);
            assert_same(&mut t.reopen(), &model);
        }
    }

    #[test]
    fn a_checkpoint_writes_only_what_changed() {
        let (mut t, _) = filled(4000, &mut Rng::new(12));
        t.flush();
        let dev = t.dev();
        let writes = dev.stats().writes;
        t.flush();
        assert_eq!(
            dev.stats().writes - writes,
            2,
            "nothing changed: only the root slot and its copy"
        );

        let writes = dev.stats().writes;
        t.put(&key(77, 8), b"new").unwrap();
        t.flush();
        // the change as a delta entry in one delta page, the directory, one page with the list of the bits that
        // changed, and the root slot and its copy: no tree page at all, and not the bitmap, which is three pages here
        assert_eq!(dev.stats().writes - writes, 1 + 1 + 1 + 2);
    }

    #[test]
    fn the_bitmap_is_written_as_change_lists_and_whole_again_when_the_lists_are_as_long() {
        let (mut t, mut model) = filled(3000, &mut Rng::new(31));
        let dev = t.dev();
        let whole = (dev.geometry().blocks / 8).div_ceil(meta::bits_per_page(PSZ) as u64) as usize;
        assert!(whole > 1, "a bitmap of more than one page");
        let mut rng = Rng::new(32);
        let (mut lists, mut wholes, mut before) = (0, 0, t.0.core.borrow().bitmap_pages());
        for round in 0..40 {
            for _ in 0..rng.below(30) + 1 {
                let (k, v) = (key(rng.below(5000), 8), rng.bytes_below(700));
                t.put(&k, &v).unwrap();
                model.insert(k, v);
            }
            t.flush();
            let now = t.0.core.borrow().bitmap_pages();
            assert_eq!(now.0.len(), whole);
            assert!(now.1.len() <= whole, "the lists never take more pages than the bitmap");
            if now.0 == before.0 {
                assert!(now.1.len() > before.1.len(), "round {round}: a list was added");
                assert_eq!(now.1[..before.1.len()], before.1[..], "the lists before it are kept");
                lists += 1;
            } else {
                assert!(
                    now.1.is_empty(),
                    "round {round}: a whole bitmap takes the place of the lists"
                );
                assert!(now.0.iter().all(|a| !before.0.contains(a)), "at new addresses");
                wholes += 1;
            }
            before = now;
            // what a restart reads, the whole bitmap and every list after it, is the bitmap in memory: the check
            // counts every page in use
            let mut again = open(dev.clone());
            assert_eq!(again.0.core.borrow().bitmap_pages(), before);
            again.check().unwrap();
            assert_same(&mut again, &model);
            t.check().unwrap();
        }
        assert!(lists > 20 && wholes > 3, "{lists} lists, {wholes} whole bitmaps");
    }

    #[test]
    fn a_slot_whose_chains_do_not_fit_its_bitmap_is_an_error_at_open() {
        let (mut t, _) = filled(3000, &mut Rng::new(34));
        t.flush();
        t.put(&key(1, 8), b"one").unwrap();
        t.flush();
        let dev = t.dev();
        let (chain, lists) = t.0.core.borrow().bitmap_pages();
        let read = |page: u64| block_on(dev.read_at(page, dev.alloc(PSZ))).1;
        let at = [0, 1]
            .into_iter()
            .max_by_key(|&a| Slot::decode(read(a).as_ref()).map(|s| s.seq))
            .unwrap();
        let slot = Slot::decode(read(at).as_ref()).unwrap();
        let write = |slot: &Slot| {
            let mut buf = dev.alloc(PSZ);
            slot.encode(buf.as_mut());
            block_on(dev.write_at(at, buf)).0.unwrap();
        };
        let refused = || matches!(block_on(Tree::open(dev.clone(), CFG)), Err(Error::Corrupt(_)));
        // more list pages than bitmap pages: no checkpoint writes that
        let mut bad = slot.clone();
        bad.change_pages = bad.bitmap_pages + 1;
        write(&bad);
        assert!(refused(), "too many list pages");
        // lists that are valid as pages. The first frees a page of the bitmap chain: the chain would be given out again
        let newest = *lists.last().unwrap();
        let page = read(newest);
        let (runs, next) = meta::decode_bits(page.as_ref(), slot.changes).unwrap();
        let past_the_end = (slot.pages - 1) | 1 << 48;
        for (more, why) in [
            (&chain[0].to_le_bytes()[..], "a chain page that the bitmap calls free"),
            (
                &past_the_end.to_le_bytes()[..],
                "a run of two pages from the last page on",
            ),
            (&chain[0].to_le_bytes()[..7], "a run cut short"),
        ] {
            let mut buf = dev.alloc(PSZ);
            let crc = meta::encode_bits(buf.as_mut(), newest, next, &[runs, more].concat());
            block_on(dev.write_at(newest, buf)).0.unwrap();
            let mut bad = slot.clone();
            bad.changes.crc = crc;
            write(&bad);
            assert!(refused(), "{why}");
        }
        // the list chain led onto a page of the bitmap chain: one page, used twice
        block_on(dev.write_at(newest, page)).0.unwrap();
        let mut bad = slot.clone();
        (bad.changes, bad.change_pages) = (bad.bitmap, 1);
        write(&bad);
        assert!(refused(), "a page in two chains");
        write(&slot);
        open(dev.clone()).check().unwrap();
    }

    /// A device whose latest checkpoint has a delta page, after `change` changed the entries of its directory. Every
    /// checksum is good.
    fn with_directory(change: impl FnOnce(&SimDevice, &Slot, &mut Vec<u8>)) -> Rc<SimDevice> {
        let (mut t, _) = filled(3000, &mut Rng::new(34));
        t.flush();
        t.put(&key(1, 8), b"one").unwrap();
        t.flush();
        let dev = t.dev();
        let read = |page: u64| block_on(dev.read_at(page, dev.alloc(PSZ))).1;
        let (at, mut slot) = [0, 1]
            .into_iter()
            .filter_map(|a| Some((a, Slot::decode(read(a).as_ref())?)))
            .max_by_key(|(_, s)| s.seq)
            .unwrap();
        let page = read(slot.deltas.addr);
        let (list, next) = meta::decode_bits(page.as_ref(), slot.deltas).unwrap();
        let mut list = list.to_vec();
        change(&dev, &slot, &mut list);
        let mut buf = dev.alloc(PSZ);
        slot.deltas.crc = meta::encode_bits(buf.as_mut(), slot.deltas.addr, next, &list);
        block_on(dev.write_at(slot.deltas.addr, buf)).0.unwrap();
        let mut buf = dev.alloc(PSZ);
        slot.encode(buf.as_mut());
        block_on(dev.write_at(at, buf)).0.unwrap();
        dev
    }

    #[test]
    fn a_device_with_no_room_for_the_copies_of_the_root_slots_is_an_error_at_open() {
        for pages in [1, 2, 3, meta::MIN_PAGES - 1] {
            let dev = Rc::new(SimDevice::new(4096, pages, 0));
            assert!(
                matches!(block_on(Tree::open(dev, CFG)), Err(Error::Corrupt(_))),
                "{pages}"
            );
        }
    }

    #[test]
    fn the_smallest_device_holds_an_empty_tree() {
        let mut t = on(Rc::new(SimDevice::new(4096, meta::MIN_PAGES, 0)));
        assert_eq!(t.reopen().check(), Ok(0));
        let less = Rc::new(SimDevice::new(4096, meta::MIN_PAGES - 1, 0));
        assert!(matches!(block_on(Tree::create(less, CFG)), Err(Error::NoSpace)));
    }

    #[test]
    fn a_directory_that_names_a_delta_page_twice_is_an_error_at_open() {
        let dev = with_directory(|_, _, list| list.extend_from_within(..meta::DIR_ENTRY));
        let bad = block_on(Tree::open(dev, CFG)).map(|_| ());
        assert!(
            matches!(&bad, Err(Error::Corrupt(why)) if why.contains("named twice")),
            "{bad:?}"
        );
    }

    #[test]
    fn a_checkpoint_number_of_u64_max_is_refused_at_open_and_never_written() {
        let mut t = tree();
        t.put(b"a", b"old").unwrap();
        t.flush();
        let dev = t.dev();
        // the first checkpoint is in page 1, this one in page 0
        let mut slot = Slot::decode(block_on(dev.read_at(0, dev.alloc(PSZ))).1.as_ref()).unwrap();
        let mut number = |seq: u64| {
            slot.seq = seq;
            let mut buf = dev.alloc(PSZ);
            slot.encode(buf.as_mut());
            block_on(dev.write_at(seq & 1, buf)).0.unwrap();
        };
        number(u64::MAX - 3);
        number(u64::MAX - 2);
        let mut t = open(dev.clone());
        t.put(b"a", b"new").unwrap();
        t.flush();
        // one more would be refused at open: it fails, and the one before it stays
        let mut t = open(dev.clone());
        assert_eq!(t.get(b"a").as_deref(), Some(&b"new"[..]));
        t.put(b"a", b"newer").unwrap();
        assert!(matches!(block_on(t.0.checkpoint(&[])), Err(Error::Corrupt(_))));
        assert_eq!(open(dev.clone()).get(b"a").as_deref(), Some(&b"new"[..]));
        // a tree that counts from 1 never writes this
        number(u64::MAX);
        assert!(matches!(block_on(Tree::open(dev.clone(), CFG)), Err(Error::Corrupt(_))));
    }

    /// A device whose root slots name a tree of `height` levels with no room on the way to its first key, `[0, 1, ..]`.
    /// All checksums are good.
    fn full_path(height: u8) -> Rc<SimDevice> {
        let (mut t, _) = filled(9000, &mut Rng::new(212));
        t.flush();
        let dev = t.dev();
        let write = |addr: u64, buf| block_on(dev.write_at(addr, buf)).0.unwrap();
        // the places of its leaves are in use: they take the pages
        let leaves = t.0.core.borrow().clean_pages(0);
        assert!(leaves.len() >= usize::from(height));
        let mut below = page::ChildRef::default();
        for (level, (_, at, _)) in (0..height).zip(&leaves) {
            let mut buf = dev.alloc(PSZ);
            let p = buf.as_mut();
            // the keys of a page sort behind those of the pages below it
            let long = |i: usize| [&[level, i as u8][..], &[0xff; PSZ / 8 - 2]].concat();
            if level == 0 {
                page::init(p, page::LEAF, 0);
                while page::insert_leaf(p, page::nslots(p), &long(page::nslots(p) + 1), &[7; 300]) {}
            } else {
                page::init(p, page::INTERIOR, level);
                assert!(page::insert_child(p, 0, b"", below));
                while page::insert_child(p, page::nslots(p), &long(page::nslots(p)), below) {}
            }
            let crc = page::seal(p, at.addr, 1);
            below = page::ChildRef { addr: at.addr, crc };
            write(at.addr, buf);
        }
        let mut slot = Slot::decode(block_on(dev.read_at(0, dev.alloc(PSZ))).1.as_ref()).unwrap();
        (slot.root, slot.height) = (below, height);
        for seq in [slot.seq, slot.seq + 1] {
            slot.seq = seq;
            for at in [seq & 1, meta::copy_of(seq & 1, slot.pages)] {
                let mut buf = dev.alloc(PSZ);
                slot.encode(buf.as_mut());
                write(at, buf);
            }
        }
        dev
    }

    #[test]
    fn a_tree_too_high_to_be_real_is_refused_at_open_and_never_written() {
        let first = [&[0, 1][..], &[0xff; PSZ / 8 - 2]].concat();
        let new = [0; PSZ / 8];
        // the highest one that opens has room for the split of its root
        let dev = full_path(meta::MAX_HEIGHT);
        let mut t = open(dev.clone());
        assert_eq!(t.get(&first).as_deref(), Some(&[7; 300][..]));
        t.put(&new, &[8; 300]).unwrap();
        assert_eq!(t.height(), meta::MAX_HEIGHT + 1);
        assert_eq!(t.get(&first).as_deref(), Some(&[7; 300][..]));
        assert_eq!(t.get(&new).as_deref(), Some(&[8; 300][..]));
        // open would refuse it now: the checkpoint fails, and the one before it stays
        let too_high = Error::Corrupt("the tree is too high".into());
        assert_eq!(block_on(t.0.checkpoint(&[])), Err(too_high.clone()));
        let mut t = open(dev.clone());
        assert_eq!(t.get(&first).as_deref(), Some(&[7; 300][..]));
        // the same if the put is one of the checkpoint's own hook
        let put = |b: &mut Batch, _| {
            b.put(&new, &[8; 300]);
        };
        let r = block_on(t.0.checkpoint_begin_with(put, || {}));
        assert_eq!(r, Err(too_high));
        assert_eq!(open(dev).get(&first).as_deref(), Some(&[7; 300][..]));
        // one split of this root, and the height was 0
        let r = block_on(Tree::open(full_path(u8::MAX), CFG));
        assert!(matches!(r, Err(Error::Corrupt(_))));
    }

    #[test]
    fn a_slot_with_more_pages_than_the_device_is_an_error_at_open() {
        // a page is eight blocks: the block of page 1 << 62 does not fit in a u64
        let t = on(Rc::new(SimDevice::new(512, 1 << 16, 0)));
        let dev = t.dev();
        // the first checkpoint is in page 1
        let (r, buf) = block_on(dev.read_at(8, dev.alloc(PSZ)));
        r.unwrap();
        let mut slot = Slot::decode(buf.as_ref()).unwrap();
        slot.seq += 1;
        slot.pages = u64::MAX;
        slot.bitmap.addr = 1 << 62;
        let mut buf = dev.alloc(PSZ);
        slot.encode(buf.as_mut());
        block_on(dev.write_at(0, buf)).0.unwrap();
        assert!(matches!(block_on(Tree::open(dev, CFG)), Err(Error::Corrupt(_))));
    }

    #[test]
    fn a_damaged_change_list_is_an_error_at_open() {
        let (mut t, _) = filled(3000, &mut Rng::new(33));
        t.flush();
        t.put(&key(1, 8), b"one").unwrap();
        t.flush();
        t.put(&key(2, 8), b"two").unwrap();
        t.flush();
        let (_, lists) = t.0.core.borrow().bitmap_pages();
        assert!(lists.len() >= 2, "{lists:?}");
        // the older list is reached through the newer one
        for &page in &lists {
            let dev = t.dev();
            dev.flip_byte(page * (PSZ as u64 / 4096), 40);
            let r = block_on(Tree::open(dev.clone(), CFG));
            assert!(matches!(r, Err(Error::Corrupt(_))), "page {page}");
            dev.flip_byte(page * (PSZ as u64 / 4096), 40);
        }
        open(t.dev()).check().unwrap();
    }

    #[test]
    fn a_directory_that_names_a_free_delta_page_is_an_error_at_open() {
        let mut free = 0;
        let dev = with_directory(|dev, slot, list| {
            // a good delta page without entries, at an address that the tree never used
            free = slot.pages - 3;
            let mut buf = dev.alloc(PSZ);
            let used = delta::start(buf.as_mut());
            let crc = delta::seal(buf.as_mut(), free, used);
            block_on(dev.write_at(free, buf)).0.unwrap();
            // the directory names it too
            list.extend([&slot.seq.to_le_bytes()[..], &free.to_le_bytes(), &crc.to_le_bytes()].concat());
        });
        let bad = block_on(Tree::open(dev, CFG)).map(|_| ());
        assert!(
            matches!(&bad, Err(Error::Corrupt(why)) if *why == format!("delta page {free} is not in use")),
            "{bad:?}"
        );
    }

    #[test]
    fn a_directory_with_a_checkpoint_number_above_the_slot_is_an_error_at_open() {
        let dev = with_directory(|_, slot, list| list[..8].copy_from_slice(&(slot.seq + 1).to_le_bytes()));
        let bad = block_on(Tree::open(dev, CFG)).map(|_| ());
        assert!(
            matches!(&bad, Err(Error::Corrupt(why)) if why.contains("newer than the root slot")),
            "{bad:?}"
        );
    }

    #[test]
    fn a_dead_child_that_names_a_live_page_does_not_take_it_away() {
        let (mut t, model) = filled(3000, &mut Rng::new(36));
        let mut t = t.reopen();
        for k in model.keys() {
            t.get(k);
        }
        assert_eq!(t.height(), 3);
        let (from, to) = {
            // the second child of the root names the first leaf of the tree, which is two levels down
            let mut core = t.0.core.borrow_mut();
            let leaf = core.clean_pages(0)[0].1;
            let root = core.root_page_mut();
            assert!(page::nslots(root) >= 3);
            let range = (page::key(root, 1).into_owned(), page::key(root, 2).into_owned());
            page::set_child(root, 1, leaf);
            range
        };
        // from just below the second child to the third: the second child lies wholly inside and is given up
        let mut below = from.clone();
        *below.last_mut().unwrap() -= 1;
        let mut b = Batch::new();
        b.del_range(&below, &to);
        t.apply(&b).unwrap();
        // the leaf is still a page of the tree: a read of its first key ends, with the value
        let (first, v) = model.iter().next().unwrap();
        assert_eq!(block_on(t.0.get(first)).unwrap().as_ref(), Some(v));
    }

    /// A tree of three levels, reopened, with every page in memory and clean. A read of it that does not end panics in
    /// `block_on`, because each read waits.
    fn loaded() -> (T, Model) {
        let (mut t, model) = filled(3000, &mut Rng::new(36));
        let mut t = t.reopen();
        assert_eq!(t.height(), 3);
        for k in model.keys() {
            t.get(k);
        }
        t.dev().delay_up_to(2);
        (t, model)
    }

    #[test]
    fn a_child_at_an_address_that_is_not_in_use_is_an_error_for_every_call() {
        let (t, model) = loaded();
        let (first, _) = model.iter().next().unwrap();
        for addr in [60000, 1 << 40] {
            let mut core = t.0.core.borrow_mut();
            page::set_child(core.root_page_mut(), 0, ChildRef { addr, crc: 7 });
            drop(core);
            let corrupt = |r: Result<()>| assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
            corrupt(block_on(t.0.get(first)).map(drop));
            corrupt(block_on(t.0.get_le_with(first, |_, _| ())).map(drop));
            let mut all = Cursor::new(b"", None);
            corrupt(block_on(t.0.scan(&mut all, |_, _| ControlFlow::Continue(()))));
            corrupt(block_on(t.0.put(first, b"v")));
            corrupt(block_on(t.0.check()).map(drop));
        }
        // a scan looks for a leaf in its own way
        let (t, _) = loaded();
        {
            let mut core = t.0.core.borrow_mut();
            let above = core.clean_pages(1)[0].0;
            page::set_child(core.page_mut(above), 0, ChildRef { addr: 60000, crc: 7 });
        }
        let r = block_on(t.0.scan(&mut Cursor::new(b"", None), |_, _| ControlFlow::Continue(())));
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
        let (last, v) = model.iter().next_back().unwrap();
        assert_eq!(
            block_on(t.0.get(last)).unwrap().as_ref(),
            Some(v),
            "other pages still work"
        );
    }

    #[test]
    fn a_child_at_an_address_the_tree_gave_up_is_an_error() {
        let (mut t, _) = loaded();
        let (first, second) = {
            // the second leaf entry names the first leaf too
            let mut core = t.0.core.borrow_mut();
            let above = core.clean_pages(1)[0].0;
            let p = core.page_mut(above);
            let keys = (page::key(p, 0).into_owned(), page::key(p, 1).into_owned());
            page::set_child(p, 1, page::child(p, 0));
            keys
        };
        // the change moves the first leaf: its old address is given up
        t.put(&first, b"v").unwrap();
        let bad = block_on(t.0.get(&second));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        // the same while a checkpoint is written, which holds that address until it is durable
        t.0.core.borrow_mut().write_whole();
        block_on(t.0.checkpoint_begin(|| ())).unwrap();
        let bad = block_on(t.0.get(&second));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        block_on(t.0.checkpoint_end(b"")).unwrap();
        assert_eq!(t.get(&first).as_deref(), Some(&b"v"[..]));
    }

    /// A key just below `k`: the last byte is one less.
    fn below(k: &[u8]) -> Vec<u8> {
        let mut k = k.to_vec();
        *k.last_mut().unwrap() -= 1;
        k
    }

    #[test]
    fn a_dead_entry_at_an_address_that_is_not_in_use_is_passed_over() {
        for level in [1, 2] {
            let (mut t, model) = loaded();
            let (from, to) = {
                let mut core = t.0.core.borrow_mut();
                let above = core.clean_pages(level)[0].0;
                let p = core.page_mut(above);
                page::set_child(p, 1, ChildRef { addr: 60000, crc: 7 });
                (page::key(p, 1).into_owned(), page::key(p, 2).into_owned())
            };
            block_on(t.0.del_range(&below(&from), &to)).unwrap();
            t.flush();
            t.flush();
            let (first, v) = model.iter().next().unwrap();
            assert_eq!(t.get(first).as_ref(), Some(v), "level {level}");
        }
    }

    #[test]
    fn a_dead_entry_that_names_a_live_leaf_does_not_take_it_away() {
        // the dead entry is in the page that names the leaf, or in the next page of that level; and what is not in
        // memory: nothing, the leaf, or the page that names it
        for (next_page, evicted) in [(0, None), (0, Some(0)), (1, None), (1, Some(1))] {
            let (mut t, model) = loaded();
            let (from, to) = {
                let mut core = t.0.core.borrow_mut();
                let leaf = core.clean_pages(0)[0].1;
                let above = core.clean_pages(1)[next_page].0;
                let p = core.page_mut(above);
                assert!(page::nslots(p) > 3);
                page::set_child(p, 2, leaf);
                (page::key(p, 1).into_owned(), page::key(p, 3).into_owned())
            };
            let (first, v) = model.iter().next().unwrap();
            if let Some(level) = evicted {
                let mut core = t.0.core.borrow_mut();
                let f = core.clean_pages(level)[0].0;
                core.cache.evict(f);
            }
            // entry 2 lies wholly inside the range
            block_on(t.0.del_range(&from, &to)).unwrap();
            let got = block_on(t.0.get(first));
            assert_eq!(got.unwrap().as_ref(), Some(v), "{next_page} {evicted:?}");
            t.flush();
            let got = block_on(t.0.get(first));
            assert_eq!(got.unwrap().as_ref(), Some(v), "{next_page} {evicted:?}");
        }
    }

    #[test]
    fn a_damaged_entry_does_not_keep_the_page_of_a_dead_entry_in_the_next_parent() {
        // the last entry but one of the first page of `level` is damaged: it names the page of entry 1 of the second
        // one; the range goes from the last entry of the first page to the end of the second one, or to the third one
        for (level, to_next) in [(1, false), (1, true), (2, false), (2, true)] {
            for state in ["clean", "dirty", "emptied", "behind", "evicted"] {
                let at = format!("{level} {to_next} {state}");
                let mut t = tree();
                for n in 0..700 {
                    t.put(&key(n, 500), &[0; 300]).unwrap();
                }
                let mut t = t.reopen();
                assert_eq!((t.height(), t.check()), (4, Ok(700)));
                let above = t.0.core.borrow().clean_pages(level);
                let (first, second) = (above[0].0, above[1].0);
                let sep = |f, i| page::key(t.0.core.borrow_mut().page_mut(f), i).into_owned();
                let n = page::nslots(t.0.core.borrow_mut().page_mut(first));
                let (lost, from, good) = (sep(first, n - 2), sep(first, n - 1), sep(second, 1));
                let (next, mut to) = (sep(second, 2), above[2].2.clone());
                if !to_next {
                    // just after the last key before the third page
                    let last = (0..700).map(|n| key(n, 500)).rfind(|k| *k < to).unwrap();
                    to = [last, vec![0]].concat();
                }
                if !["clean", "evicted"].contains(&state) {
                    t.put(&good, &[0; 300]).unwrap();
                }
                {
                    let mut core = t.0.core.borrow_mut();
                    let named = page::child(core.page_mut(second), 1);
                    page::set_child(core.page_mut(first), n - 2, named);
                    if ["behind", "evicted"].contains(&state) {
                        // the page before it is not in memory, so that one waits for a read; or the page itself
                        let entry = usize::from(state == "evicted");
                        let waits = page::child(core.page_mut(second), entry);
                        let f = core.clean_pages(level - 1).iter().find(|p| p.1 == waits).unwrap().0;
                        core.cache.evict(f);
                    }
                }
                let mut b = Batch::new();
                if state == "emptied" {
                    for k in (0..700).map(|n| key(n, 500)).filter(|k| good <= *k && *k < next) {
                        b.del(&k);
                    }
                }
                b.del_range(&from, &to);
                t.apply(&b).unwrap();
                // what the range emptied now leads to the damaged entry
                let check = |when| {
                    for n in 0..700 {
                        let k = key(n, 500);
                        let got = block_on(t.0.get(&k));
                        if lost <= k && k < to {
                            assert!(matches!(got, Err(Error::Corrupt(_))), "{at} {when} {n}: {got:?}");
                        } else {
                            assert_eq!(got, Ok(Some(vec![0; 300])), "{at} {when} {n}");
                        }
                    }
                };
                if state != "evicted" {
                    check("at once");
                }
                block_on(t.0.reap()).unwrap();
                check("after reap");
            }
        }
    }

    #[test]
    fn a_living_page_whose_only_separator_lies_in_the_range_stays() {
        let mut t = tree();
        for n in 0..700 {
            t.put(&key(n, 500), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        assert_eq!((t.height(), t.check()), (4, Ok(700)));
        // the page of entry 1 of the second page of level 2 keeps one entry
        let (f, start, second, next) = {
            let mut core = t.0.core.borrow_mut();
            let above = core.clean_pages(2)[1].0;
            let named = page::child(core.page_mut(above), 1);
            let (start, next) = (
                page::key(core.page_mut(above), 1).into_owned(),
                page::key(core.page_mut(above), 2).into_owned(),
            );
            let f = core.clean_pages(1).iter().find(|p| p.1 == named).unwrap().0;
            (f, start, page::key(core.page_mut(f), 1).into_owned(), next)
        };
        block_on(t.0.del_range(&second, &next)).unwrap();
        {
            // its separator lies below its range
            let mut core = t.0.core.borrow_mut();
            let p = core.page_mut(f);
            assert_eq!(page::nslots(p), 1);
            let child = page::child(p, 0);
            page::remove(p, 0);
            assert!(page::insert_child(p, 0, &key(5, 500), child));
        }
        t.flush();
        {
            // entry 1 of the first page of level 2 is damaged: it names that page, which is not in memory
            let mut core = t.0.core.borrow_mut();
            let above = core.clean_pages(2);
            let named = page::child(core.page_mut(above[1].0), 1);
            page::set_child(core.page_mut(above[0].0), 1, named);
            let f = core.clean_pages(1).iter().find(|p| p.1 == named).unwrap().0;
            core.cache.evict(f);
        }
        // everything before the page goes, so that its separator leads to it
        let end = [below(&start), vec![0]].concat();
        block_on(t.0.del_range(b"", &end)).unwrap();
        block_on(t.0.reap()).unwrap();
        for n in 0..700 {
            let k = key(n, 500);
            let gone = k < start || (&second..&next).contains(&&k);
            assert_eq!(block_on(t.0.get(&k)), Ok((!gone).then(|| vec![0; 300])), "{n}");
        }
    }

    #[test]
    fn a_dead_page_that_a_damaged_entry_made_the_root_stays() {
        let mut t = tree();
        for n in 0..700 {
            t.put(&key(n, 500), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        assert_eq!((t.height(), t.check()), (4, Ok(700)));
        let (from, last, addr) = {
            // entry 0 of the first page of level 2 is damaged: it names the page of entry 1 of the second one, which is
            // not in memory
            let mut core = t.0.core.borrow_mut();
            let above = core.clean_pages(2);
            let named = page::child(core.page_mut(above[1].0), 1);
            let p = core.page_mut(above[0].0);
            page::set_child(p, 0, named);
            let keys = (page::key(p, 2).into_owned(), page::key(p, 1).into_owned());
            let f = core.clean_pages(1).iter().find(|p| p.1 == named).unwrap().0;
            core.cache.evict(f);
            (keys.0, keys.1, named.addr)
        };
        // the entries 0 and 1 stay, a read brings the dead page in, and then entry 1 goes too
        block_on(t.0.del_range(&from, &key(700, 500))).unwrap();
        let bad = block_on(t.0.get(&key(0, 500)));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        let mut b = Batch::new();
        for k in (0..700).map(|n| key(n, 500)).filter(|k| last <= *k && *k < from) {
            b.del(&k);
        }
        t.apply(&b).unwrap();
        assert_eq!(t.0.core.borrow().root_addr(), addr);
        assert!(t.0.core.borrow().has_dead());
        // The deleted keys of that page are back. Without a root, nothing could be read at all.
        t.flush();
        t.flush();
        t.reopen();
    }

    #[test]
    fn a_dead_entry_that_names_a_leaf_the_batch_empties_does_not_take_it_away() {
        let (t, model) = loaded();
        let (leaves, above) = {
            let core = t.0.core.borrow();
            (core.clean_pages(0), core.clean_pages(1)[1].0)
        };
        // the batch empties the second leaf, which gets a new address by that
        let keys = leaves[1].2.clone()..leaves[2].2.clone();
        let mut b = Batch::new();
        for (k, _) in model.range(keys.clone()) {
            b.del(k);
        }
        let addr = {
            let (twin, _) = loaded();
            block_on(twin.0.put(&keys.start, b"")).unwrap();
            let after = twin.0.core.borrow().loaded_leaves();
            after
                .into_iter()
                .find(|a| leaves.iter().all(|l| l.1.addr != *a))
                .unwrap()
        };
        // entry 2 of the second page above the leaves names that address, and lies wholly inside the range
        let (from, to) = {
            let mut core = t.0.core.borrow_mut();
            let p = core.page_mut(above);
            page::set_child(p, 2, ChildRef { addr, crc: 0 });
            (page::key(p, 1).into_owned(), page::key(p, 3).into_owned())
        };
        b.del_range(&from, &to);
        block_on(t.0.apply(&b)).unwrap();
        for (k, v) in &model {
            let gone = keys.contains(k) || (&from..&to).contains(&k);
            assert_eq!(block_on(t.0.get(k)), Ok((!gone).then(|| v.clone())));
        }
    }

    #[test]
    fn a_dead_entry_that_names_a_live_page_of_another_level_does_not_take_it_away() {
        let (mut t, model) = loaded();
        let (from, to) = {
            // the second child of the root names the first leaf of the tree, which is two levels down
            let mut core = t.0.core.borrow_mut();
            let leaf = core.clean_pages(0)[0].1;
            let root = core.root_page_mut();
            let range = (page::key(root, 1).into_owned(), page::key(root, 2).into_owned());
            page::set_child(root, 1, leaf);
            range
        };
        {
            let mut core = t.0.core.borrow_mut();
            let f = core.clean_pages(0)[0].0;
            core.cache.evict(f);
        }
        block_on(t.0.del_range(&below(&from), &to)).unwrap();
        // the checkpoint reads the dead page, and it is refused
        t.flush();
        t.flush();
        let (first, v) = model.iter().next().unwrap();
        assert_eq!(block_on(t.0.get(first)).unwrap().as_ref(), Some(v));
    }

    #[test]
    fn a_dead_entry_that_names_the_leaf_that_is_the_root_does_not_take_it_away() {
        let mut t = tree();
        for n in 0..400 {
            t.put(&key(n, 300), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        assert_eq!(t.height(), 3);
        assert_eq!(t.check(), Ok(400));
        let (leaves, above) = {
            let core = t.0.core.borrow();
            (core.clean_pages(0), core.clean_pages(1))
        };
        let (leaf, from) = (leaves[0].1, &leaves[1].2);
        // the second page above the leaves names the first leaf too, and is written like that
        t.put(&above[1].2, b"v").unwrap();
        {
            let mut core = t.0.core.borrow_mut();
            page::set_child(core.page_mut(above[1].0), 1, leaf);
            core.write_whole();
        }
        let mut t = t.reopen();
        // only the keys of the first leaf stay, so it becomes the root; the damaged page dies unread
        t.get(&key(0, 300));
        block_on(t.0.del_range(from, &key(400, 300))).unwrap();
        assert_eq!((t.height(), t.0.core.borrow().root_addr()), (1, leaf.addr));
        assert!(t.0.core.borrow().has_dead(), "the damaged page waits");
        t.0.evict_clean();
        t.flush();
        assert_eq!(block_on(t.0.get(&key(0, 300))), Ok(Some(vec![0; 300])));
        // a checkpoint later, the address would be free
        t.flush();
        let mut t = t.reopen();
        // no `check` here: the leaf that entry 1 named before the damage is in use, and nothing names it
        let left: Vec<_> = (0..400)
            .map(|n| (key(n, 300), vec![0; 300]))
            .filter(|(k, _)| k < from)
            .collect();
        assert_eq!(collect(&mut t, &mut Cursor::new(b"", None), usize::MAX), left);
    }

    #[test]
    fn a_checkpoint_does_not_follow_an_entry_to_a_dirty_page_of_another_level() {
        let (mut t, model) = loaded();
        let (first, _) = model.iter().next().unwrap();
        let above = t.0.core.borrow().clean_pages(1)[0].0;
        t.put(first, b"v").unwrap();
        {
            // entry 1 names an address that was free, and that the root got since
            let mut core = t.0.core.borrow_mut();
            let addr = core.root_addr();
            page::set_child(core.page_mut(above), 1, ChildRef { addr, crc: 0 });
        }
        t.flush();
        assert_eq!(t.reopen().get(first).as_deref(), Some(&b"v"[..]));
    }

    #[test]
    fn a_dirty_page_that_two_entries_name_is_written_once() {
        // the damaged entry comes after the true one, or before it
        for (entry, damaged) in [(0, 1), (1, 0)] {
            let (mut t, _) = loaded();
            let above = t.0.core.borrow().clean_pages(1)[0].0;
            let before = t.0.core.borrow().loaded_leaves();
            let key_of = |i| page::key(t.0.core.borrow_mut().page_mut(above), i).into_owned();
            let (k, other) = (key_of(entry), key_of(2));
            t.put(&k, b"v").unwrap();
            {
                // it names an address that was free, and that the leaf of the other entry got since
                let mut core = t.0.core.borrow_mut();
                let addr = core.loaded_leaves().into_iter().find(|a| !before.contains(a)).unwrap();
                page::set_child(core.page_mut(above), damaged, ChildRef { addr, crc: 0 });
                core.write_whole();
            }
            // a change right after the freeze: the checkpoint writes a copy of the page with the two entries
            let mut b = Batch::new();
            b.put(&other, b"later");
            let change = || assert!(t.0.core.borrow_mut().apply(b.ops().unwrap(), &[]).is_ok());
            block_on(t.0.checkpoint_begin(change)).unwrap();
            block_on(t.0.checkpoint_end(b"")).unwrap();
            assert_eq!(t.get(&k).as_deref(), Some(&b"v"[..]));
            assert_eq!(open(t.dev()).get(&k).as_deref(), Some(&b"v"[..]), "{entry}");
        }
    }

    #[test]
    fn a_page_that_two_entries_name_settles_and_no_key_is_missing_without_an_error() {
        // the page that two entries name, as the level and the page of its good entry, which is entry 1; and the
        // page and the entry that is damaged, before the good one or behind it
        for (level, good, bad) in [
            (1, 0, (0, 0)),
            (1, 0, (0, 2)),
            (1, 1, (0, 1)),
            (1, 1, (2, 1)),
            (2, 0, (0, 0)),
            (2, 0, (0, 2)),
        ] {
            let (mut t, model) = loaded();
            let above = t.0.core.borrow().clean_pages(level);
            let leaves = t.0.core.borrow().clean_pages(1);
            // one key changes, and another one of its leaf is read; the pages beside it are dirty too, so that the
            // checkpoint goes through their entries
            let first = page::key(t.0.core.borrow_mut().page_mut(above[good].0), 1).into_owned();
            let (changed, other) = (&first, model.range(first.clone()..).nth(1).unwrap().0);
            for p in &leaves[..3] {
                let k = page::key(t.0.core.borrow_mut().page_mut(p.0), 4).into_owned();
                t.put(&k, &model[&k]).unwrap();
            }
            t.put(changed, &model[changed]).unwrap();
            {
                // it names an address that was free, and that the page got since
                let mut core = t.0.core.borrow_mut();
                let named = page::child(core.page_mut(above[good].0), 1);
                page::set_child(core.page_mut(above[bad.0].0), bad.1, named);
            }
            t.flush();
            for t in [&t, &open(t.dev())] {
                for k in [changed, other] {
                    assert_eq!(block_on(t.0.get(k)).as_ref().map(Option::as_ref), Ok(Some(&model[k])));
                }
                for (k, v) in &model {
                    match block_on(t.0.get(k)) {
                        Ok(got) => assert_eq!(got.as_ref(), Some(v), "{level} {good} {bad:?}"),
                        Err(e) => assert!(matches!(e, Error::Corrupt(_)), "{e:?}"),
                    }
                }
            }
        }
    }

    #[test]
    fn a_dead_leaf_entry_that_names_a_page_of_no_tree_does_not_give_it_up() {
        for slot in [true, false] {
            let (mut t, model) = loaded();
            let (from, to) = {
                // the second leaf entry names a root slot, or a page of the bitmap
                let mut core = t.0.core.borrow_mut();
                let addr = if slot { 0 } else { core.bitmap_pages().0[0] };
                let above = core.clean_pages(1)[0].0;
                let p = core.page_mut(above);
                page::set_child(p, 1, ChildRef { addr, crc: 7 });
                (page::key(p, 1).into_owned(), page::key(p, 2).into_owned())
            };
            block_on(t.0.del_range(&below(&from), &to)).unwrap();
            // enough checkpoints to write the whole bitmap again, which gives up its old pages
            let (first, _) = model.iter().next().unwrap();
            for _ in 0..8 {
                t.put(first, b"v").unwrap();
                t.flush();
            }
            assert_eq!(t.reopen().get(first).as_deref(), Some(&b"v"[..]), "slot {slot}");
        }
    }

    #[test]
    fn an_entry_that_names_a_page_of_the_store_itself_is_an_error_without_a_read() {
        for kind in 0..5 {
            let (mut t, model) = loaded();
            // a small change: a delta page, its directory and a change list
            let (first, _) = model.iter().next().unwrap();
            t.put(first, b"v").unwrap();
            t.flush();
            let (from, to) = {
                let mut core = t.0.core.borrow_mut();
                let ((bitmap, lists), (deltas, dir)) = (core.bitmap_pages(), core.delta_pages());
                let addr = [0, bitmap[0], lists[0], deltas[0], dir[0]][kind];
                let above = core.clean_pages(1)[0].0;
                let p = core.page_mut(above);
                page::set_child(p, 1, ChildRef { addr, crc: 7 });
                (page::key(p, 1).into_owned(), page::key(p, 2).into_owned())
            };
            let reads = t.0.io_counts().0;
            let bad = block_on(t.0.get(&from));
            assert!(matches!(bad, Err(Error::Corrupt(_))), "kind {kind}: {bad:?}");
            assert_eq!(t.0.io_counts().0, reads, "kind {kind}: nothing is read");
            // nor does a range delete give the page up; the leaf that lost its name leaks, and the check says so
            block_on(t.0.del_range(&below(&from), &to)).unwrap();
            t.0.evict_clean();
            let bad = t.check();
            assert!(
                matches!(&bad, Err(Error::Corrupt(why)) if why.contains("accounted for")),
                "kind {kind}: {bad:?}"
            );
        }
    }

    #[test]
    fn a_chain_at_a_page_of_the_store_itself_is_not_folded() {
        let cfg = Config {
            delta_cap: 64 << 10,
            ..CFG
        };
        let (mut t, model) = filled(3000, &mut Rng::new(36));
        let mut t = t.reopen_with(cfg);
        let (first, _) = model.iter().next().unwrap();
        t.put(first, b"v").unwrap();
        {
            // over the mark at which chains are folded
            let mut core = t.0.core.borrow_mut();
            let addr = core.bitmap_pages().0[0];
            core.chain_on(ChildRef { addr, crc: 7 }, 1, vec![0; 60 << 10]);
        }
        let reads = t.0.io_counts().0;
        t.flush();
        assert_eq!(t.0.io_counts().0, reads);
        assert_eq!(t.0.fold_skipped(), 0);
    }

    #[test]
    fn a_chain_whose_leaf_does_not_load_is_tried_once_in_a_checkpoint() {
        let cfg = Config {
            delta_cap: 64 << 10,
            ..CFG
        };
        let (mut t, model) = filled(3000, &mut Rng::new(36));
        let mut t = t.reopen_with(cfg);
        let (first, _) = model.iter().next().unwrap();
        let (last, _) = model.iter().next_back().unwrap();
        t.put(first, b"v").unwrap();
        t.get(last);
        {
            // The only chain, over the mark at which chains are folded. It is of a version that is gone, as a
            // restart brings one back: another version is at its address, and it is not in memory.
            let mut core = t.0.core.borrow_mut();
            let addr = core.clean_pages(0)[0].1.addr;
            core.chain_on(ChildRef { addr, crc: 7 }, 1, vec![0; 60 << 10]);
            core.cache.evict_clean();
        }
        let mut flush = std::pin::pin!(t.0.checkpoint(&[]));
        let ended = (0..10_000).find_map(|_| poll_once(flush.as_mut()));
        assert_eq!(ended, Some(Ok(())), "the checkpoint ends");
        assert_eq!(t.0.fold_skipped(), 1);
    }

    #[test]
    fn a_page_that_cannot_be_read_does_not_keep_dead_pages_in_memory() {
        let (mut t, model) = loaded();
        let (left, at, from, to) = {
            let core = t.0.core.borrow();
            let above = core.clean_pages(1);
            (above[0].0, above[0].1, above[1].2.clone(), above[2].2.clone())
        };
        let mut b = Batch::new();
        for (k, _) in model.range(from.clone()..to.clone()) {
            b.put(k, b"dirty");
        }
        t.apply(&b).unwrap();
        // The whole page above these leaves dies. The way to their keys now leads to the page on the left, which is not
        // in memory and damaged on the device.
        t.0.core.borrow_mut().cache.evict(left);
        t.dev().flip_byte(at.addr, 100);
        block_on(t.0.del_range(&from, &to)).unwrap();
        t.flush();
        assert_eq!((t.0.leaked(), t.0.dirty_pages()), (0, 0));
        let (last, v) = model.iter().next_back().unwrap();
        assert_eq!(t.get(last).as_ref(), Some(v));
    }

    #[test]
    fn a_dead_page_that_the_checkpoint_writes_does_not_leak() {
        // Not in memory: a dead page (1), or the page left of the range (0), which the way to the first key of the page
        // `below_2`, a child of page 2, leads to. The range delete leaves a page that waits. `again`: `below_2` changed
        // after the freeze, so the checkpoint writes a copy of it, and the pages below it die with the page in memory.
        for (evicted, again) in [(1, false), (1, true), (0, false), (0, true)] {
            let mut t = tree();
            for n in 0..3000 {
                t.put(&key(n, 500), b"v").unwrap();
            }
            let mut t = t.reopen();
            assert_eq!(t.height(), 5);
            assert_eq!(t.check(), Ok(3000));
            let (above, pages) = {
                let core = t.0.core.borrow();
                (core.clean_pages(3), core.clean_pages(2))
            };
            assert!(above.len() > 3);
            let from = if evicted == 1 { key(8, 500) } else { above[1].2.clone() };
            let below_2 = pages.iter().position(|p| p.2 == above[2].2).unwrap();
            {
                // entry 0 also takes the keys below its own key, and that key may lie below the range of the page
                let mut core = t.0.core.borrow_mut();
                let p = core.page_mut(pages[below_2].0);
                let first = page::child(p, 0);
                page::remove(p, 0);
                assert!(page::insert_child(p, 0, &key(1, 500), first));
            }
            t.put(&above[2].2, b"dirty").unwrap();
            {
                let mut core = t.0.core.borrow_mut();
                core.write_whole();
                core.cache.evict(above[evicted].0);
            }
            let mut b = Batch::new();
            if again {
                b.put(&below(&pages[below_2 + 1].2), b"later");
            }
            let mut del = Batch::new();
            del.del_range(&from, &above[3].2);
            let change = || {
                block_on(t.0.apply(&b)).unwrap();
                block_on(t.0.apply(&del)).unwrap();
                assert!(t.0.core.borrow().has_dead(), "a page waits");
            };
            block_on(t.0.checkpoint_begin(change)).unwrap();
            t.0.evict_clean();
            block_on(t.0.checkpoint_end(b"")).unwrap();
            t.flush();
            assert_eq!(t.0.leaked(), 0, "{evicted} {again}");
            assert!(t.reopen().check().is_ok(), "{evicted} {again}");
        }
    }

    #[test]
    fn a_range_delete_while_a_checkpoint_writes_gives_up_every_dead_page() {
        for seed in 0..12 {
            let dev = Rc::new(SimDevice::new(4096, 1 << 14, seed));
            let mut t = on(dev.clone());
            for n in 0..3000 {
                t.put(&key(n, 8), &[7; 300]).unwrap();
            }
            {
                let tree = &t.0;
                let frozen = Cell::new(false);
                let mut ex = Executor::new(seed);
                ex.spawn(async {
                    tree.checkpoint_begin(|| frozen.set(true)).await.unwrap();
                    tree.checkpoint_end(b"x").await.unwrap();
                });
                // the pages that die here are dirty and frozen: the checkpoint writes them before they are given up
                ex.spawn(async {
                    while !frozen.get() {
                        yield_now().await;
                    }
                    tree.del_range(&key(5, 8), &key(2990, 8)).await.unwrap();
                });
                ex.run();
            }
            t.flush();
            t.flush();
            // `check` counts the pages in memory against those it reaches
            assert_eq!(t.check(), Ok(15), "seed {seed}");
        }
    }

    #[test]
    fn a_neighbour_that_is_not_the_leaf_its_parent_names_is_not_merged() {
        let (mut t, model) = filled(3000, &mut Rng::new(36));
        let mut t = t.reopen();
        for k in model.keys() {
            t.get(k);
        }
        let next = {
            // the second child of the first page above the leaves names another page of that level
            let mut core = t.0.core.borrow_mut();
            let above = core.clean_pages(1);
            let other = above[1].1;
            let p = core.page_mut(above[0].0);
            let next = page::key(p, 1).into_owned();
            page::set_child(p, 1, other);
            next
        };
        // empty the first leaf but for one key: it is thin, and its neighbour is asked for a merge
        let mut b = Batch::new();
        for k in model.keys().skip(1).take_while(|k| **k < next) {
            b.del(k);
        }
        t.apply(&b).unwrap();
        assert!(matches!(t.check(), Err(Error::Corrupt(_))), "the damage is still found");
    }

    #[test]
    fn a_leaf_that_its_parent_names_as_its_own_neighbour_is_not_merged() {
        // the leaf is entry 3 of the root, and the damaged entry is the one before it, or after it
        for damaged in [2, 4] {
            let mut t = tree();
            for i in 0..100 {
                t.put(&key(i, 8), &[0; 300]).unwrap();
            }
            let mut t = t.reopen();
            t.get(&key(0, 8));
            let (from, to) = {
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                (page::key(root, 3).into_owned(), page::key(root, 4).into_owned())
            };
            let mut keys = (0..100).map(|i| key(i, 8)).filter(|k| (&from..&to).contains(&k));
            assert!(t.del(&keys.next().unwrap()));
            {
                // it names an address that was free, and that the leaf got since
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                let addr = page::child(root, 3).addr;
                page::set_child(root, damaged, ChildRef { addr, crc: 7 });
            }
            // the leaf gets thin, and then empty
            for k in keys {
                assert!(t.del(&k), "entry {damaged}");
            }
            assert_eq!(t.get(&key(0, 8)).as_deref(), Some(&[0; 300][..]), "entry {damaged}");
            let bad = t.check();
            assert!(matches!(bad, Err(Error::Corrupt(_))), "entry {damaged}: {bad:?}");
        }
    }

    #[test]
    fn a_dirty_leaf_that_a_damaged_entry_names_too_hides_no_key() {
        // the leaf is entry 3 of the root, and the damaged entry is the one before it, or after it
        for damaged in [2, 4] {
            let mut t = tree();
            for i in 0..100 {
                t.put(&key(i, 8), &[0; 300]).unwrap();
            }
            let mut t = t.reopen();
            let mut model: Model = (0..100).map(|i| (key(i, 8), vec![0; 300])).collect();
            assert_eq!(t.check(), Ok(100));
            let sep: Vec<Vec<u8>> = {
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                (0..page::nslots(root))
                    .map(|i| page::key(root, i).into_owned())
                    .collect()
            };
            let lost = |k: &[u8]| (&sep[damaged][..]..&sep[damaged + 1][..]).contains(&k);
            // the first key of the leaf goes: the entry at or below it is then in the leaf before
            assert!(t.del(&sep[3]));
            model.remove(&sep[3]);
            {
                // it names an address that was free, and that the leaf got since
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                page::set_child(root, damaged, page::child(root, 3));
            }
            for k in (0..100).map(|i| key(i, 8)) {
                let got = block_on(t.0.get(&k));
                let le = block_on(t.0.get_le_with(&k, |k, _| k.to_vec()));
                if lost(&k) {
                    assert!(matches!(got, Err(Error::Corrupt(_))), "entry {damaged}: {got:?}");
                    assert!(matches!(le, Err(Error::Corrupt(_))), "entry {damaged}: {le:?}");
                    continue;
                }
                assert_eq!(got, Ok(model.get(&k).cloned()), "entry {damaged}");
                let (below, _) = model.range(..=k).next_back().unwrap();
                if lost(below) {
                    assert!(matches!(le, Err(Error::Corrupt(_))), "entry {damaged}: {le:?}");
                } else {
                    assert_eq!(le.as_ref(), Ok(&Some(below.clone())), "entry {damaged}");
                }
            }
            let mut seen = Vec::new();
            let end = block_on(t.0.scan(&mut Cursor::new(b"", None), |k, _| {
                seen.push(k.to_vec());
                ControlFlow::Continue(())
            }));
            assert!(matches!(end, Err(Error::Corrupt(_))), "entry {damaged}: {end:?}");
            let before: Vec<_> = model.keys().take_while(|k| !lost(k)).cloned().collect();
            assert_eq!(seen, before, "entry {damaged}");
        }
    }

    #[test]
    fn a_dirty_interior_page_that_a_damaged_entry_names_too_hides_no_key() {
        // the page is entry 2 of the root, and the damaged entry is the one before it, or after it
        for damaged in [1, 3] {
            let mut t = tree();
            for n in 0..700 {
                t.put(&key(n, 500), b"v").unwrap();
            }
            let mut t = t.reopen();
            assert_eq!(t.check(), Ok(700));
            let root = t.0.core.borrow_mut().root_page_mut().to_vec();
            assert!(page::level(&root) > 1 && page::nslots(&root) > 3);
            let from = page::key(&root, damaged);
            let to = (damaged + 1 < page::nslots(&root)).then(|| page::key(&root, damaged + 1));
            t.put(&page::key(&root, 2), b"v").unwrap();
            {
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                page::set_child(root, damaged, page::child(root, 2));
            }
            for k in (0..700).map(|n| key(n, 500)) {
                let got = block_on(t.0.get(&k));
                let le = block_on(t.0.get_le_with(&k, |k, _| k.to_vec()));
                if *k >= *from && to.as_ref().is_none_or(|to| *k < **to) {
                    assert!(matches!(got, Err(Error::Corrupt(_))), "entry {damaged}: {got:?}");
                    assert!(matches!(le, Err(Error::Corrupt(_))), "entry {damaged}: {le:?}");
                } else {
                    assert_eq!((got, le), (Ok(Some(b"v".to_vec())), Ok(Some(k))), "entry {damaged}");
                }
            }
        }
    }

    #[test]
    fn a_neighbour_in_the_wrong_place_is_not_merged() {
        // the entry after the thin leaf, or before it, names the first leaf of the tree, or the last one
        for (entry, of_last) in [(3, false), (3, true), (1, false), (1, true)] {
            let mut t = tree();
            for n in 0..2000 {
                t.put(&key(n, 8), &[0; 10]).unwrap();
            }
            let mut t = t.reopen();
            assert_eq!(t.check(), Ok(2000));
            let bounds: Vec<u64> = {
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                let sep = |i| String::from_utf8_lossy(&page::key(root, i)).parse().unwrap();
                (1..page::nslots(root)).map(sep).collect()
            };
            // the first leaf, the one of entry 3 and the last one keep four keys, with larger values
            let (second, last) = (bounds[0], *bounds.last().unwrap());
            for (from, to) in [(0, second), (bounds[2], bounds[3]), (last, 2000)] {
                for n in (from..to).rev() {
                    if n < from + 4 {
                        t.put(&key(n, 8), &[1; 300]).unwrap();
                    } else {
                        t.del(&key(n, 8));
                    }
                }
            }
            let mut t = t.reopen();
            t.check().unwrap();
            {
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                assert!(bounds.len() > 4);
                assert_eq!((page::level(root), page::nslots(root)), (1, bounds.len() + 1));
                let wrong = page::child(root, if of_last { bounds.len() } else { 0 });
                page::set_child(root, entry, wrong);
            }
            // the leaf of entry 2 gets thin
            let (from, to) = (bounds[1], bounds[2]);
            let mut model = Model::new();
            for n in from..to {
                if n < from + 40 {
                    model.insert(key(n, 8), vec![0; 10]);
                } else {
                    t.del(&key(n, 8));
                }
            }
            // a wrong neighbour before the leaf does not keep it from a merge with the good one after it
            let entries = page::nslots(t.0.core.borrow_mut().root_page_mut());
            assert_eq!(entries, bounds.len() + 1 - usize::from(entry == 1), "{entry} {of_last}");
            let mut rng = Rng::new(112);
            for _ in 0..2000 {
                let (k, v) = (key(from + rng.below(to - from), 8), rng.bytes_below(60));
                t.put(&k, &v).unwrap();
                model.insert(k, v);
            }
            for (k, v) in &model {
                assert_eq!(t.get(k).as_ref(), Some(v), "{entry} {of_last}");
            }
            let wrong = if of_last { last } else { 0 };
            for n in wrong..wrong + 4 {
                assert_eq!(t.get(&key(n, 8)), Some(vec![1; 300]), "{entry} {of_last}");
            }
        }
    }

    #[test]
    fn a_leaf_in_the_wrong_place_is_not_merged() {
        let mut t = tree();
        for n in 0..100 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        t.check().unwrap();
        let key_of = |t: &T, i| {
            let mut core = t.0.core.borrow_mut();
            String::from_utf8_lossy(&page::key(core.root_page_mut(), i))
                .parse::<u64>()
                .unwrap()
        };
        let [second, third, fourth, sixth, seventh] = [1, 2, 3, 5, 6].map(|i| key_of(&t, i));
        // the first leaf has room for a merge, and the sixth is thin and dirty
        for n in (2..second).chain(sixth + 2..seventh) {
            t.del(&key(n, 8));
        }
        {
            // the second entry names an address that was free, and that the sixth leaf got since
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            page::set_child(root, 1, page::child(root, 5));
        }
        // the third leaf gets thin and then empty: its keys now lead to the second entry
        let mut b = Batch::new();
        for n in third..fourth {
            b.del(&key(n, 8));
        }
        t.apply(&b).unwrap();
        for n in [0, 1, sixth, sixth + 1] {
            let got = block_on(t.0.get(&key(n, 8)));
            assert_eq!(got, Ok(Some(vec![0; 300])), "{n}");
        }
    }

    #[test]
    fn an_empty_leaf_is_not_unlinked_through_a_wrong_entry() {
        let mut t = tree();
        for n in 0..100 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        assert_eq!(t.check(), Ok(100));
        let [third, fourth, fifth, sixth] = {
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            [3, 4, 5, 6].map(|i| String::from_utf8_lossy(&page::key(root, i)).parse::<u64>().unwrap())
        };
        // the leaf of entry 5 is dirty, so the damaged entry 2 can name it without its checksum
        t.del(&key(fifth, 8));
        {
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            page::set_child(root, 2, page::child(root, 5));
        }
        // both leaves get empty, the one of entry 3 twice: when it is gone, its key leads to entry 2
        let mut b = Batch::new();
        for n in (fifth + 1..sixth).chain(third..fourth) {
            b.del(&key(n, 8));
        }
        b.put(&key(third, 8), &[0; 300]);
        b.del(&key(third, 8));
        t.apply(&b).unwrap();
        for n in fifth..sixth {
            assert_eq!(block_on(t.0.get(&key(n, 8))), Ok(None), "{n}");
            assert_eq!(t.put(&key(n, 8), &[1; 300]), Ok(()), "{n}");
            assert_eq!(t.get(&key(n, 8)), Some(vec![1; 300]), "{n}");
        }
    }

    #[test]
    fn a_damaged_entry_left_alone_in_the_root_does_not_become_the_root() {
        // the damaged entry names the leaf of the last entry, which the batch below gives up, or a page of the bitmap,
        // which the checkpoint after it gives up
        for (names_leaf, checkpoints) in [(true, 0), (false, 2)] {
            let mut t = tree();
            for n in 0..100 {
                t.put(&key(n, 8), &[0; 300]).unwrap();
            }
            let mut t = t.reopen();
            // with two more, the change lists are so long that the one after the batch writes the bitmap whole
            for v in 0..checkpoints {
                t.put(&key(50, 8), &[v; 300]).unwrap();
                t.0.core.borrow_mut().write_whole();
                t.flush();
            }
            assert_eq!(t.check(), Ok(100));
            // the leaf of the last entry is dirty, so the damaged entry can name it without its checksum
            t.del(&key(99, 8));
            let bitmap = t.0.core.borrow().bitmap_pages().0[0];
            let second = {
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                let last = page::child(root, page::nslots(root) - 1);
                page::set_child(
                    root,
                    0,
                    if names_leaf {
                        last
                    } else {
                        ChildRef { addr: bitmap, crc: 0 }
                    },
                );
                String::from_utf8_lossy(&page::key(root, 1)).parse::<u64>().unwrap()
            };
            let mut b = Batch::new();
            for n in second..99 {
                b.del(&key(n, 8));
            }
            t.apply(&b).unwrap();
            let mut t = t.reopen();
            assert_eq!(t.height(), 2);
            let whole = t.0.core.borrow().bitmap_pages().0 != [bitmap];
            assert!(names_leaf || whole, "the checkpoint gave up the page of the bitmap");
            let bad = block_on(t.0.get(&key(0, 8)));
            assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
            let bad = t.put(&key(0, 8), b"v");
            assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        }
    }

    #[test]
    fn a_root_whose_last_child_is_not_in_memory_goes_with_the_next_merge_or_unlink() {
        let mut t = tree();
        for n in 0..100 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        let second = {
            t.get(&key(0, 8));
            let mut core = t.0.core.borrow_mut();
            String::from_utf8_lossy(&page::key(core.root_page_mut(), 1))
                .parse::<u64>()
                .unwrap()
        };
        t.0.evict_clean();
        let mut b = Batch::new();
        for n in second..100 {
            b.del(&key(n, 8));
        }
        t.apply(&b).unwrap();
        assert_eq!(t.height(), 2, "the first leaf was not read");
        assert_eq!(t.check(), Ok(second as usize));
        // the tree grows and shrinks again
        for n in second..100 {
            t.put(&key(n, 8), &[1; 300]).unwrap();
        }
        assert_eq!(t.check(), Ok(100));
        t.apply(&b).unwrap();
        assert_eq!(t.height(), 1);
        assert_eq!(t.check(), Ok(second as usize));
    }

    #[test]
    fn a_page_of_the_bitmap_that_is_not_written_yet_is_no_leaf() {
        let mut t = tree();
        for n in 0..100 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        // the leaf of this key moves at every checkpoint: where it was, an old version stays on the device
        let k = key(50, 8);
        let mut old = Vec::new();
        for v in 0..6 {
            t.get(&k);
            old.push(t.0.core.borrow().clean_pages(0)[0].1);
            t.put(&k, &[v; 300]).unwrap();
            t.0.core.borrow_mut().write_whole();
            t.flush();
        }
        // the next checkpoint writes the bitmap whole, and its first page goes to the address of this version
        let old = old[3];
        t.put(&key(0, 8), &[9; 300]).unwrap();
        {
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            let i = (1..page::nslots(root)).rfind(|&i| *page::key(root, i) <= *k).unwrap();
            page::set_child(root, i, old);
        }
        t.0.evict_clean();
        let tree = &t.0;
        {
            // the checkpoint, up to where the bitmap has its addresses and its writes are in flight
            let mut checkpoint = std::pin::pin!(tree.checkpoint(&[]));
            while !tree.core.borrow().bitmap_pages().0.contains(&old.addr) {
                assert!(
                    poll_once(checkpoint.as_mut()).is_none(),
                    "the bitmap goes to the old leaf"
                );
            }
            let bad = block_on(tree.get(&k));
            assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
            // nor does the old leaf come in for a read that began before the checkpoint took the address
            let block = tree.core.borrow().block_of(old.addr);
            let (r, buf) = block_on(tree.dev.read_at(block, tree.dev.alloc(PSZ)));
            r.unwrap();
            let want = Want {
                child: old,
                level: 0,
                scan: false,
            };
            let limit = tree.core.borrow().cache_pages();
            tree.core.borrow_mut().install(want, buf, limit).unwrap();
            assert_eq!(tree.core.borrow().cache.state_of(old.addr), PageState::Absent);
            block_on(checkpoint).unwrap();
        }
        // that address stays a page of the bitmap: the next whole bitmap gives it up, once
        let bad = block_on(tree.put(&k, b"v"));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        for v in 0..4 {
            t.put(&key(0, 8), &[v; 300]).unwrap();
            t.flush();
        }
        assert_ne!(t.0.core.borrow().bitmap_pages().0[0], old.addr);
    }

    #[test]
    fn a_chain_that_names_an_interior_page_is_an_error_not_a_panic() {
        let (mut t, model) = filled(3000, &mut Rng::new(35));
        let mut t = t.reopen();
        assert!(t.height() > 1);
        let (first, _) = model.iter().next().unwrap();
        t.get(first);
        // a put of a leaf entry: on an interior page it would be written over a child reference
        let mut changes = Vec::new();
        delta::push_put(&mut changes, b"", &[0xff; 20]);
        t.0.core.borrow_mut().chain_on_root(changes);
        t.0.evict_clean();
        let bad = block_on(t.0.get(first));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
    }

    #[test]
    fn a_child_that_names_a_page_in_memory_at_another_level_is_an_error() {
        let (mut t, model) = filled(3000, &mut Rng::new(36));
        let mut t = t.reopen();
        assert!(t.height() > 1);
        let (first, _) = model.iter().next().unwrap();
        t.get(first);
        {
            // the first child of the root is the root: its address and its checksum, so only the level is wrong
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            let addr = u64::from_le_bytes(root[24..32].try_into().unwrap());
            let crc = page::stored_crc(root);
            page::set_child(root, 0, page::ChildRef { addr, crc });
        }
        let bad = block_on(t.0.get(first));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        // no key is missing without an error
        for (k, v) in &model {
            match block_on(t.0.get(k)) {
                Ok(got) => assert_eq!(got.as_ref(), Some(v)),
                Err(e) => assert!(matches!(e, Error::Corrupt(_)), "{e:?}"),
            }
        }
        let (last, v) = model.iter().next_back().unwrap();
        assert_eq!(t.get(last).as_ref(), Some(v), "other pages still work");
    }

    #[test]
    fn a_child_that_names_another_version_of_a_page_in_memory_is_an_error() {
        let (mut t, model) = filled(3000, &mut Rng::new(37));
        let mut t = t.reopen();
        let (first, v) = model.iter().next().unwrap();
        assert_eq!(t.get(first).as_ref(), Some(v));
        {
            // the right address at the right level, with a checksum that the page in memory does not have
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            let mut child = page::child(root, 0);
            child.crc ^= 1;
            page::set_child(root, 0, child);
        }
        let bad = block_on(t.0.get(first));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
    }

    #[test]
    fn a_put_into_a_leaf_below_the_first_separator_of_a_wrong_page_is_an_error() {
        let mut t = tree();
        for i in 0..400 {
            t.put(&key(i, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        t.get(&key(399, 8));
        let end: u64 = {
            // The root names the first leaf as its child 2, and its first separator is just below the second one. All
            // keys of that leaf are then below the first separator, and child 0 is not in memory.
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            let (first, third) = (page::child(root, 0), page::child(root, 2));
            let sep = |i| String::from_utf8_lossy(page::suffix(root, i)).parse::<u64>().unwrap();
            let (second, end) = (sep(1), sep(3));
            page::set_child(root, 2, first);
            page::remove(root, 0);
            assert!(page::insert_child(root, 0, &key(second - 1, 8), third));
            end
        };
        let bad = t.put(&key(end - 1, 8), &[1; 300]);
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        assert!(matches!(t.check(), Err(Error::Corrupt(_))), "the damage is still found");
    }

    #[test]
    fn a_put_of_the_separator_of_a_leaf_in_the_wrong_place_is_an_error() {
        let mut t = tree();
        let mut keys = 0;
        while t.height() < 3 {
            t.put(&key(keys, 8), &[0; 300]).unwrap();
            keys += 1;
        }
        // one key less: the root is full and not split yet
        let mut t = tree();
        for i in 0..keys - 1 {
            t.put(&key(i, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        t.get(&key(0, 8));
        let seps = {
            // two leaves change places: one lies above its range, the other below
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            let n = page::nslots(root);
            let (low, high) = (page::child(root, 1), page::child(root, n - 2));
            page::set_child(root, 1, high);
            page::set_child(root, n - 2, low);
            [1, n - 2].map(|i| page::key(root, i).into_owned())
        };
        for sep in seps {
            let bad = t.put(&sep, &[1; 300]);
            assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        }
        t.put(&key(0, 8), &[1; 300]).unwrap();
    }

    #[test]
    fn a_put_below_an_interior_page_in_the_wrong_place_is_an_error() {
        let (mut t, model) = filled(3000, &mut Rng::new(36));
        let mut t = t.reopen();
        for k in model.keys() {
            t.get(k);
        }
        assert_eq!(t.height(), 3);
        let (first, second) = {
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            let (a, b) = (page::child(root, 0), page::child(root, 1));
            page::set_child(root, 0, b);
            page::set_child(root, 1, a);
            (model.keys().next().unwrap(), page::key(root, 1).into_owned())
        };
        // One way ends in the first leaf of its page, the other in the last: by the separators of that page alone,
        // the leaf is in its place.
        for k in [first, &second] {
            let bad = t.put(k, &[1; 300]);
            assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        }
    }

    #[test]
    fn a_range_delete_between_two_names_of_one_leaf_is_an_error() {
        for empty in [false, true] {
            let mut t = tree();
            for i in 0..100 {
                t.put(&key(i, 8), &[0; 300]).unwrap();
            }
            let mut t = t.reopen();
            for i in 0..100 {
                t.get(&key(i, 8));
            }
            let (from, to) = {
                let mut core = t.0.core.borrow_mut();
                let (leaf, child, _) = core.clean_pages(0)[1].clone();
                if empty {
                    page::init(core.page_mut(leaf), page::LEAF, 0);
                }
                let root = core.root_page_mut();
                page::set_child(root, 3, child);
                (page::key(root, 1).into_owned(), page::key(root, 3).into_owned())
            };
            let bad = block_on(t.0.del_range(&from, &to));
            assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        }
    }

    #[test]
    fn a_range_delete_of_the_good_entry_of_a_page_takes_the_page_away() {
        // leaves below the root, and interior pages; the page is entry 4 of the root, and the damaged entry comes
        // before it, or behind it
        for (keys, len, damaged) in [(100, 8, 2), (100, 8, 6), (700, 500, 2), (700, 500, 6)] {
            for state in ["dirty", "clean", "evicted", "emptied"] {
                let at = format!("{len} {damaged} {state}");
                let mut t = tree();
                for n in 0..keys {
                    t.put(&key(n, len), &[0; 300]).unwrap();
                }
                let mut t = t.reopen();
                assert_eq!(t.check(), Ok(keys as usize));
                let sep: Vec<u64> = {
                    let mut core = t.0.core.borrow_mut();
                    let root = core.root_page_mut();
                    // the first separator is the empty key
                    let sep = |i| String::from_utf8_lossy(&page::key(root, i)[..8]).parse().unwrap();
                    [0].into_iter()
                        .chain((1..page::nslots(root)).map(sep))
                        .chain([keys])
                        .collect()
                };
                assert!(sep.len() > 7, "{at}");
                if ["dirty", "emptied"].contains(&state) {
                    t.put(&key(sep[4], len), &[0; 300]).unwrap();
                }
                {
                    let mut core = t.0.core.borrow_mut();
                    let root = core.root_page_mut();
                    let (good, level) = (page::child(root, 4), page::level(root) - 1);
                    page::set_child(root, damaged, good);
                    if state == "evicted" {
                        let f = core.clean_pages(level).iter().find(|p| p.1 == good).unwrap().0;
                        core.cache.evict(f);
                    }
                }
                // entry 4 lies wholly inside the range, and the pages of the entries 3 and 5 get empty
                let mut b = Batch::new();
                if state == "emptied" {
                    for n in sep[4]..sep[5] {
                        b.del(&key(n, len));
                    }
                }
                let mut to = key(sep[6] - 1, len);
                to.push(0);
                b.del_range(&key(sep[3], len), &to);
                t.apply(&b).unwrap();
                for n in 0..keys {
                    let got = block_on(t.0.get(&key(n, len)));
                    let lost = (sep[damaged]..sep[damaged + 1]).contains(&n);
                    let gone = (sep[3]..sep[6]).contains(&n);
                    // the keys of the range now lead to entry 2
                    if lost || gone && damaged == 2 {
                        assert!(matches!(got, Err(Error::Corrupt(_))), "{at} {n}: {got:?}");
                    } else {
                        assert_eq!(got, Ok((!gone).then(|| vec![0; 300])), "{at} {n}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_range_delete_of_a_damaged_entry_with_its_own_checksum_does_not_depend_on_the_cache() {
        // entry 2 is damaged and names the address of entry 4; the range takes the one or the other away
        for (from, to) in [(1, 3), (3, 5)] {
            for cached in [false, true] {
                let mut t = tree();
                for n in 0..100 {
                    t.put(&key(n, 8), &[0; 300]).unwrap();
                }
                let mut t = t.reopen();
                assert_eq!(t.check(), Ok(100));
                let sep: Vec<Vec<u8>> = {
                    let mut core = t.0.core.borrow_mut();
                    let root = core.root_page_mut();
                    let (addr, crc) = (page::child(root, 4).addr, page::child(root, 2).crc);
                    page::set_child(root, 2, ChildRef { addr, crc });
                    let sep = (0..6).map(|i| page::key(root, i).into_owned()).collect();
                    if !cached {
                        let f = core.clean_pages(0)[4].0;
                        core.cache.evict(f);
                    }
                    sep
                };
                block_on(t.0.del_range(&sep[from], &sep[to])).unwrap();
                for n in 0..100 {
                    let k = key(n, 8);
                    let got = block_on(t.0.get(&k));
                    if k < sep[from.min(2)] || k >= sep[to] {
                        assert_eq!(got, Ok(Some(vec![0; 300])), "{from} {cached} {n}");
                    } else if from == 1 {
                        assert_eq!(got, Ok(None), "{from} {cached} {n}");
                    } else {
                        assert!(matches!(got, Err(Error::Corrupt(_))), "{from} {cached} {n}: {got:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_range_delete_from_one_parent_to_the_next_looks_at_the_entries_of_both() {
        // the range goes from the third last entry of the first page above the leaves to entry 3 of the second one;
        // each time, one entry beside it names the page of an entry inside it
        for second in [false, true] {
            let (t, _) = loaded();
            let (from, to, lost, addr, shared) = {
                let mut core = t.0.core.borrow_mut();
                let above = core.clean_pages(1);
                let n = page::nslots(core.page_mut(above[0].0));
                let from = page::key(core.page_mut(above[0].0), n - 3).into_owned();
                let to = page::key(core.page_mut(above[1].0), 3).into_owned();
                let (f, damaged, good) = if second {
                    (above[1].0, 4, 1)
                } else {
                    (above[0].0, n - 4, n - 2)
                };
                let p = core.page_mut(f);
                let named = page::child(p, good);
                page::set_child(p, damaged, named);
                let lost = page::key(p, damaged).into_owned();
                let shared = core.clean_pages(0).iter().find(|p| p.1 == named).unwrap().0;
                (from, to, lost, named.addr, shared)
            };
            t.0.core.borrow_mut().cache.evict(shared);
            block_on(t.0.del_range(&from, &to)).unwrap();
            let bad = block_on(t.0.get(&lost));
            assert!(matches!(bad, Err(Error::Corrupt(_))), "{second}: {bad:?}");
            // the page is gone: its address is not in use
            assert_eq!(t.0.core.borrow().cache.state_of(addr), PageState::Absent, "{second}");
        }
    }

    #[test]
    fn a_range_delete_after_a_put_that_takes_the_address_of_a_damaged_entry_hides_no_key() {
        let filled = || {
            let mut t = tree();
            for n in 0..100 {
                t.put(&key(n, 8), &[0; 300]).unwrap();
            }
            let mut t = t.reopen();
            assert_eq!(t.check(), Ok(100));
            t
        };
        let sep = [2, 3, 4, 5, 6].map(|i| page::key(filled().0.core.borrow_mut().root_page_mut(), i).into_owned());
        let last = |i: usize| below(&sep[i]);
        let end = [last(3), vec![0]].concat();
        // What is put before, and then in the batch, and the end of the range. The batch moves the leaf of entry 4, or
        // splits the leaf of entry 3 or 4, so that a page it made or had lies between the two edges only then.
        for (dirty, puts, len, to) in [
            (false, [&sep[2], &sep[2]], 1, &sep[3]),
            (false, [&last(2), &last(2)], 900, &end),
            (true, [&sep[2], &last(3)], 900, &end),
        ] {
            let mut t = filled();
            let mut twin = filled();
            let mut b = Batch::new();
            for k in puts {
                b.put(k, &vec![1; len]);
            }
            for t in [&mut t, &mut twin] {
                if dirty {
                    t.put(&sep[2], &[0; 300]).unwrap();
                }
            }
            twin.apply(&b).unwrap();
            // the damaged entry 2 names the address that the page of entry 4 has after the puts
            let taken = page::child(twin.0.core.borrow_mut().root_page_mut(), 4);
            page::set_child(t.0.core.borrow_mut().root_page_mut(), 2, taken);
            b.del_range(&sep[1], to);
            t.apply(&b).unwrap();
            // the keys of entry 2 are lost, and those of the range now lead to it too
            for n in 0..100 {
                let k = key(n, 8);
                let got = block_on(t.0.get(&k));
                if sep[0] <= k && k < sep[3] {
                    assert!(matches!(got, Err(Error::Corrupt(_))), "{dirty} {len} {n}: {got:?}");
                } else {
                    assert_eq!(got, Ok(Some(vec![0; 300])), "{dirty} {len} {n}");
                }
            }
        }
    }

    #[test]
    fn a_range_delete_of_a_damaged_entry_keeps_the_page_of_another_parent() {
        // Two entries of the first page above the leaves name a leaf of the second one: the last entry, which lies in
        // the range, and one before the range. The leaf is the one the end of the range leads to, or lies behind it.
        for good in [3, 5] {
            let (mut t, model) = loaded();
            let (left, right, n, [from, to, low, high]) = {
                let mut core = t.0.core.borrow_mut();
                let above = core.clean_pages(1);
                let (left, right) = (above[0].0, above[1].0);
                let n = page::nslots(core.page_mut(left));
                let sep = [(left, n - 3), (right, 3), (right, good), (right, good + 1)]
                    .map(|(f, i)| page::key(core.page_mut(f), i).into_owned());
                (left, right, n, sep)
            };
            // dirty: the batch does not move it
            let (k, v) = model.range(low.clone()..).next().unwrap();
            t.put(k, v).unwrap();
            {
                let mut core = t.0.core.borrow_mut();
                let named = page::child(core.page_mut(right), good);
                for damaged in [n - 4, n - 1] {
                    page::set_child(core.page_mut(left), damaged, named);
                }
            }
            block_on(t.0.del_range(&from, &to)).unwrap();
            for (k, v) in model.range(low..high) {
                assert_eq!(block_on(t.0.get(k)), Ok(Some(v.clone())), "{good}");
            }
        }
    }

    #[test]
    fn a_range_delete_finds_the_entry_of_a_leaf_that_was_emptied_twice() {
        let mut t = tree();
        for n in 0..100 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        assert_eq!(t.check(), Ok(100));
        let sep = [2, 3, 4, 5].map(|i| page::key(t.0.core.borrow_mut().root_page_mut(), i).into_owned());
        t.put(&sep[2], &[0; 300]).unwrap();
        {
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            let good = page::child(root, 4);
            page::set_child(root, 2, good);
        }
        let keys: Vec<_> = (0..100)
            .map(|n| key(n, 8))
            .filter(|k| sep[2] <= *k && *k < sep[3])
            .collect();
        let last = keys.last().unwrap();
        // the leaf gets empty, is filled until its last key goes to a new leaf, and gets empty again
        let mut b = Batch::new();
        for k in &keys {
            b.del(k);
        }
        for k in keys[..4].iter().chain([last]) {
            b.put(k, &[1; 900]);
        }
        for k in &keys[..4] {
            b.del(k);
        }
        b.del_range(&sep[1], last);
        t.apply(&b).unwrap();
        // the keys of entry 2 are lost, and those of the range now lead to it too
        for n in 0..100 {
            let k = key(n, 8);
            let got = block_on(t.0.get(&k));
            if sep[0] <= k && k < *last {
                assert!(matches!(got, Err(Error::Corrupt(_))), "{n}: {got:?}");
            } else {
                let v = if k == *last { vec![1; 900] } else { vec![0; 300] };
                assert_eq!(got, Ok(Some(v)), "{n}");
            }
        }
    }

    #[test]
    fn a_range_delete_does_not_fail_for_a_page_with_two_names_that_is_damaged_on_the_device() {
        // with the page in memory the same batch passes, so it must pass in a replay too
        for cached in [true, false] {
            let mut t = tree();
            for n in 0..100 {
                t.put(&key(n, 8), &[0; 300]).unwrap();
            }
            let mut t = t.reopen();
            assert_eq!(t.check(), Ok(100));
            let (sep, addr) = {
                let mut core = t.0.core.borrow_mut();
                let root = core.root_page_mut();
                let good = page::child(root, 4);
                page::set_child(root, 2, good);
                let sep = [2, 3, 5].map(|i| page::key(root, i).into_owned());
                if !cached {
                    let f = core.clean_pages(0).iter().find(|p| p.1 == good).unwrap().0;
                    core.cache.evict(f);
                }
                (sep, good.addr)
            };
            t.dev().flip_byte(addr * (PSZ as u64 / 4096), 100);
            block_on(t.0.del_range(&sep[1], &sep[2])).unwrap();
            for n in 0..100 {
                let k = key(n, 8);
                let got = block_on(t.0.get(&k));
                if sep[0] <= k && k < sep[2] {
                    assert!(matches!(got, Err(Error::Corrupt(_))), "{cached} {n}: {got:?}");
                } else {
                    assert_eq!(got, Ok(Some(vec![0; 300])), "{cached} {n}");
                }
            }
        }
    }

    #[test]
    fn a_range_delete_keeps_a_page_on_its_way_whose_only_separator_is_damaged() {
        let mut t = tree();
        for n in 0..150 {
            t.put(&key(n, 500), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        assert_eq!(t.check(), Ok(150));
        assert_eq!(t.height(), 3);
        let (f, child, second, sep) = {
            let mut core = t.0.core.borrow_mut();
            let root = core.root_page_mut();
            let sep = [1, 2, 3, 4].map(|i| page::key(root, i).into_owned());
            let named = page::child(root, 1);
            let f = core.clean_pages(1).iter().find(|p| p.1 == named).unwrap().0;
            let p = core.page_mut(f);
            (f, page::child(p, 0), page::key(p, 1).into_owned(), sep)
        };
        // the page of entry 1 of the root keeps one entry; its separator is damaged, and lies in the range of entry 2
        t.put(&sep[0], &[1; 300]).unwrap();
        block_on(t.0.del_range(&second, &sep[1])).unwrap();
        {
            let mut core = t.0.core.borrow_mut();
            let p = core.page_mut(f);
            assert_eq!(page::nslots(p), 1);
            let child = ChildRef {
                addr: page::child(p, 0).addr,
                ..child
            };
            page::remove(p, 0);
            assert!(page::insert_child(p, 0, &sep[1], child));
            // entry 2 is damaged too, and names that page
            let root = core.root_page_mut();
            let named = page::child(root, 1);
            page::set_child(root, 2, named);
        }
        block_on(t.0.del_range(&second, &sep[2])).unwrap();
        assert_eq!(block_on(t.0.get(&sep[0])), Ok(Some(vec![1; 300])));
        assert_eq!(block_on(t.0.get(&sep[2])), Ok(Some(vec![0; 300])));
    }

    #[test]
    fn a_range_delete_of_the_good_entry_of_a_page_with_one_entry_takes_the_page_away() {
        // The page is entry 4 of the root, and the damaged entry 2 names it too. `ones`: how many pages have one
        // entry, from that page down; below the last of them comes a leaf (150 keys) or another interior page.
        for (keys, ones) in [(150, 1), (700, 1), (700, 2)] {
            // The pages that are not in memory: none, the first or the last of those pages, the page below, or all.
            // "damaged": the page below, and it is damaged on the device. Then the page of entry 4 stays.
            for state in ["dirty", "emptied", "clean", "first", "last", "below", "all", "damaged"] {
                let at = format!("{keys} {ones} {state}");
                let mut t = tree();
                for n in 0..keys {
                    t.put(&key(n, 500), &[0; 300]).unwrap();
                }
                let mut t = t.reopen();
                assert_eq!(t.check(), Ok(keys as usize));
                let sep: Vec<_> = {
                    let mut core = t.0.core.borrow_mut();
                    let root = core.root_page_mut();
                    assert!(page::nslots(root) > 5, "{at}");
                    (0..6).map(|i| page::key(root, i).into_owned()).collect()
                };
                // that page, and what its first entries lead to
                let way = |t: &T| {
                    let mut core = t.0.core.borrow_mut();
                    let mut way = vec![page::child(core.root_page_mut(), 4)];
                    for _ in 0..ones {
                        let f = core.frame_at(way[way.len() - 1].addr);
                        way.push(page::child(core.page_mut(f), 0));
                    }
                    way
                };
                // only the first entry of each page of `ones` stays
                let second = {
                    let above = way(&t)[ones - 1].addr;
                    let mut core = t.0.core.borrow_mut();
                    let f = core.frame_at(above);
                    page::key(core.page_mut(f), 1).into_owned()
                };
                block_on(t.0.del_range(&second, &sep[5])).unwrap();
                if !["dirty", "emptied"].contains(&state) {
                    t.flush();
                }
                let way = way(&t);
                {
                    let mut core = t.0.core.borrow_mut();
                    for child in &way[..ones] {
                        let f = core.frame_at(child.addr);
                        assert_eq!(page::nslots(core.page_mut(f)), 1, "{at}");
                    }
                    page::set_child(core.root_page_mut(), 2, way[0]);
                    let evicted = match state {
                        "first" => &way[..1],
                        "last" => &way[ones - 1..ones],
                        "below" | "damaged" => &way[ones..],
                        "all" => &way[..],
                        _ => &[],
                    };
                    for child in evicted {
                        let f = core.frame_at(child.addr);
                        core.cache.evict(f);
                    }
                }
                if state == "damaged" {
                    t.dev().flip_byte(way[ones].addr * (PSZ as u64 / 4096), 100);
                }
                let mut b = Batch::new();
                if state == "emptied" {
                    for k in (0..keys).map(|n| key(n, 500)).filter(|k| sep[4] <= *k && *k < second) {
                        b.del(&k);
                    }
                }
                b.del_range(&sep[3], &sep[5]);
                t.apply(&b).unwrap();
                // the keys of entry 2 are lost, and those of the range now lead to it too
                for n in 0..keys {
                    let k = key(n, 500);
                    let got = block_on(t.0.get(&k));
                    if sep[2] <= k && k < sep[5] {
                        assert!(matches!(got, Err(Error::Corrupt(_))), "{at} {n}: {got:?}");
                    } else {
                        assert_eq!(got, Ok(Some(vec![0; 300])), "{at} {n}");
                    }
                }
                let stays = t.0.core.borrow().cache.state_of(way[0].addr) != PageState::Absent;
                assert_eq!(stays, state == "damaged", "{at}");
            }
        }
    }

    #[test]
    fn a_put_into_a_leaf_with_an_entry_over_the_limit_is_an_error() {
        // a split between these two leaves no room for an entry of 950 bytes below the first
        let entries = [(key(4, 8), vec![0; 3200]), (key(6, 8), vec![0; 700])];
        for in_delta in [false, true] {
            let mut t = tree();
            t.put(&key(9, 8), b"v").unwrap();
            if in_delta {
                t = t.reopen();
                t.get(&key(9, 8));
                let mut changes = Vec::new();
                delta::push_del(&mut changes, &key(9, 8));
                for (k, v) in &entries {
                    delta::push_put(&mut changes, k, v);
                }
                let mut core = t.0.core.borrow_mut();
                core.chain_on_root(changes);
                core.cache.evict_clean();
            } else {
                {
                    let mut core = t.0.core.borrow_mut();
                    let leaf = core.root_page_mut();
                    page::init(leaf, page::LEAF, 0);
                    for (i, (k, v)) in entries.iter().enumerate() {
                        assert!(page::insert_leaf(leaf, i, k, v));
                    }
                    core.write_whole();
                }
                t = t.reopen();
            }
            let bad = t.put(&key(2, 8), &[1; 950]);
            assert!(
                matches!(&bad, Err(Error::Corrupt(why)) if why.ends_with("an entry is too long")),
                "in a delta: {in_delta}: {bad:?}"
            );
        }
    }

    #[test]
    fn a_damaged_page_is_an_error_for_the_reads_that_need_it() {
        let (mut t, model) = filled(4000, &mut Rng::new(13));
        t.flush();
        let dev = t.dev();
        // damage one leaf: the page that holds the first key
        let mut probe = open(dev.clone());
        let (first, _) = model.iter().next().unwrap();
        probe.get(first);
        let leaf = probe.0.core.borrow().loaded_leaves()[0];
        dev.flip_byte(leaf * (PSZ as u64 / 4096), 100);

        let mut t = open(dev);
        let bad = block_on(t.0.get(first));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        let (last, v) = model.iter().next_back().unwrap();
        assert_eq!(t.get(last).as_ref(), Some(v), "other pages still work");
    }

    #[test]
    fn a_lost_write_of_a_page_or_a_delta_page_is_found() {
        // a leaf written whole: the checksum in its parent finds the lost write
        let (mut t, model) = filled(4000, &mut Rng::new(14));
        t.flush();
        let mut first = model.keys();
        let (k, k2) = (first.next().unwrap(), first.next().unwrap());
        // two changes in one leaf, together too large for a delta entry: the leaf is written whole, as the first
        // write of the checkpoint
        t.put(k, &[7; 600]).unwrap();
        t.put(k2, &[7; 600]).unwrap();
        t.dev().lose_write(1);
        let again = t.reopen();
        let got = block_on(again.0.get(k));
        assert!(matches!(got, Err(Error::Corrupt(_))), "{got:?}");

        // a small change: the first write is its delta page, and the directory names that page with its checksum
        let (mut t, model) = filled(4000, &mut Rng::new(14));
        t.flush();
        let (k, _) = model.iter().next().unwrap();
        t.put(k, b"changed").unwrap();
        t.dev().lose_write(1);
        t.flush();
        assert!(matches!(block_on(Tree::open(t.dev(), CFG)), Err(Error::Corrupt(_))));
    }

    #[test]
    fn a_full_device_refuses_a_batch_and_changes_nothing() {
        let dev = Rc::new(SimDevice::new(4096, 40, 0));
        let mut t = on(dev);
        let mut n = 0;
        let full = loop {
            match t.put(&key(n, 8), &[0; 900]) {
                Ok(()) => n += 1,
                Err(e) => break e,
            }
        };
        assert_eq!(full, Error::NoSpace);
        assert_eq!(t.check(), Ok(n as usize));
        assert_eq!(t.get(&key(n, 8)), None);
    }

    // ---------------------------------------------------------------- many calls in flight

    use crate::io::sim::Executor;
    use std::cell::{Cell, RefCell};

    #[test]
    fn readers_in_flight_read_each_page_from_the_device_once() {
        for seed in 0..10 {
            let (mut t, model) = filled(3000, &mut Rng::new(20));
            let again = t.reopen();
            let dev = again.dev();
            let before = dev.stats().reads;
            let mut ex = Executor::new(seed);
            for (k, v) in model.iter().step_by(5) {
                let tree = &again.0;
                ex.spawn(async move {
                    assert_eq!(tree.get(k).await.unwrap().as_ref(), Some(v));
                });
            }
            ex.run();
            drop(ex);
            let read = dev.stats().reads - before;
            assert_eq!(read, again.0.pages_in_memory() as u64, "no page was read twice");
        }
    }

    #[test]
    fn a_batch_is_seen_whole_or_not_at_all() {
        for seed in 0..20 {
            let t = tree();
            block_on(t.0.put(b"a", b"0")).unwrap();
            block_on(t.0.put(b"b", b"0")).unwrap();
            let mut ex = Executor::new(seed);
            for i in 1..20u8 {
                let tree = &t.0;
                ex.spawn(async move {
                    let mut b = Batch::new();
                    b.put(b"a", &[i]).put(b"b", &[i]);
                    tree.apply(&b).await.unwrap();
                });
                ex.spawn(async move {
                    // both keys are in one leaf, so one step of a scan sees them at one moment
                    let mut seen = Vec::new();
                    let mut cur = Cursor::new(b"a", None);
                    let all = |_: &[u8], v: &[u8]| {
                        seen.push(v.to_vec());
                        ControlFlow::Continue(())
                    };
                    tree.scan(&mut cur, all).await.unwrap();
                    assert_eq!(seen[0], seen[1], "half a batch was visible");
                });
            }
            ex.run();
        }
    }

    /// Writers, readers and a checkpointer in flight. Every checkpoint holds the tree of one moment.
    #[test]
    fn calls_in_flight_keep_the_tree_and_every_checkpoint_whole() {
        for seed in 0..12 {
            let (mut t, model) = filled(1500, &mut Rng::new(30 + seed));
            // start cold, so that calls wait for pages while others run
            let t = t.reopen();
            let dev = t.dev();
            let tree = &t.0;
            // the batches in the order they were applied, and after how many of them each flush started
            let applied = RefCell::new(Vec::<Batch>::new());
            let flushes = RefCell::new(Vec::<(Rc<SimDevice>, usize)>::new());
            let mut ex = Executor::new(seed);
            for w in 0..6u64 {
                let applied = &applied;
                ex.spawn(async move {
                    let mut rng = Rng::new(1000 * seed + w);
                    for _ in 0..40 {
                        let mut b = Batch::new();
                        for _ in 0..1 + rng.below(8) {
                            let k = key(rng.below(5000), 8);
                            if rng.below(3) == 0 {
                                b.del(&k);
                            } else {
                                b.put(&k, &rng.bytes_below(700));
                            }
                        }
                        tree.apply(&b).await.unwrap();
                        // no await since the batch was applied: this is the order of application
                        applied.borrow_mut().push(b);
                    }
                });
            }
            for r in 0..3u64 {
                ex.spawn(async move {
                    let mut rng = Rng::new(2000 * seed + r);
                    for _ in 0..150 {
                        tree.get(&key(rng.below(5000), 8)).await.unwrap();
                    }
                });
            }
            let (applied_ref, flushes_ref, dev_ref) = (&applied, &flushes, &dev);
            ex.spawn(async move {
                for _ in 0..6 {
                    // one flusher, so the flush starts in this step: after exactly these batches
                    let before = applied_ref.borrow().len();
                    tree.checkpoint(&[]).await.unwrap();
                    // what a crash right now would leave: a copy of the device
                    flushes_ref.borrow_mut().push((Rc::new(dev_ref.restart()), before));
                    for _ in 0..30 {
                        tree.get(b"x").await.unwrap();
                    }
                }
            });
            ex.run();
            drop(ex);

            let state_after = |n: usize| {
                let mut m = model.clone();
                for b in &applied.borrow()[..n] {
                    for op in b.ops().unwrap() {
                        match op {
                            crate::tree::Op::Put { key, val } => m.insert(key.to_vec(), val.to_vec()),
                            crate::tree::Op::Del { key } => m.remove(key),
                            crate::tree::Op::DelRange { .. } => unreachable!(),
                        };
                    }
                }
                m
            };
            let total = applied.borrow().len();
            assert_eq!(total, 240);
            block_on(tree.checkpoint(&[])).unwrap();
            assert_same(&mut open(dev.clone()), &state_after(total));
            for (snapshot, n) in flushes.borrow().iter() {
                assert_same(&mut open(snapshot.clone()), &state_after(*n));
            }
        }
    }

    // ---------------------------------------------------------------- checkpoints

    /// Pages of 8 KiB on blocks of 4 KiB: a page is two blocks, so a crash can tear a page and a root slot.
    const CFG8: Config = Config {
        page_size: 8192,
        ..Config::DEFAULT
    };

    /// A tree with one checkpoint (meta "one") and changes on top of it. Returns the model at the checkpoint and
    /// the model with the changes.
    fn two_states(seed: u64) -> (Tree<Rc<SimDevice>>, Model, Model) {
        let dev = Rc::new(SimDevice::new(4096, 4096, seed));
        let t = block_on(Tree::create(dev, CFG8)).unwrap();
        let mut rng = Rng::new(40);
        let mut model = Model::new();
        let change = |t: &Tree<_>, model: &mut Model, rng: &mut Rng, n: u64| {
            for _ in 0..n {
                let k = key(rng.below(900), 8);
                if rng.below(4) == 0 {
                    block_on(t.del(&k)).unwrap();
                    model.remove(&k);
                } else {
                    let v = rng.bytes_below(1500);
                    block_on(t.put(&k, &v)).unwrap();
                    model.insert(k, v);
                }
            }
        };
        change(&t, &mut model, &mut rng, 1200);
        block_on(t.checkpoint(b"one")).unwrap();
        let old = model.clone();
        change(&t, &mut model, &mut rng, 300);
        (t, old, model)
    }

    #[test]
    fn a_crash_at_any_write_of_a_checkpoint_leaves_the_old_or_the_new_tree() {
        // with requests that end in order, and with requests that end in any order: then a crash finds any subset of
        // the writes in flight done
        for delay in [1, 9] {
            crash_at_any_write_of_a_checkpoint(delay);
        }
    }

    fn crash_at_any_write_of_a_checkpoint(delay: u64) {
        let (mut olds, mut news) = (0, 0);
        for nth in 1.. {
            let (t, old, new) = two_states(nth);
            t.dev.delay_up_to(delay);
            t.dev.crash_at_write(nth);
            if block_on(t.checkpoint(b"two")).is_ok() {
                assert!(nth > 10, "the checkpoint has many writes");
                break;
            }
            assert_eq!(
                block_on(t.get(b"k")),
                Err(Error::Poisoned),
                "after a failed write the tree is unusable"
            );

            let mut after = T(block_on(Tree::open(Rc::new(t.dev.restart()), CFG8)).unwrap());
            let want = match after.0.meta().as_slice() {
                b"one" => {
                    olds += 1;
                    &old
                }
                b"two" => {
                    news += 1;
                    &new
                }
                other => panic!("meta {other:?}"),
            };
            assert_same(&mut after, want);
            // and the tree works on from there
            after.put(b"after", b"crash").unwrap();
            block_on(after.0.checkpoint(b"three")).unwrap();
            let mut again = T(block_on(Tree::open(after.dev(), CFG8)).unwrap());
            assert_eq!(again.get(b"after").as_deref(), Some(&b"crash"[..]));
            assert_eq!(again.check(), Ok(want.len() + 1));
        }
        assert!(olds > 10, "crashes before the root slot: {olds}");
        // the new tree shows when the root slot is whole and the crash is in the write of its copy, or when the torn root
        // slot happens to land whole
        assert!(
            (1..=2).contains(&news),
            "the crashes in the writes of the root slot: {news}"
        );
    }

    #[test]
    fn a_damaged_root_slot_falls_back_to_its_copy_and_then_to_the_other_slot() {
        let (t, old, new) = two_states(1);
        block_on(t.checkpoint(b"two")).unwrap();
        // checkpoints so far: create (1), "one" (2), "two" (3). A checkpoint writes slot (number & 1): "two" is in
        // page 1, which is blocks 2 and 3, and in the last page
        t.dev.flip_byte(2, 50);
        let mut back = T(block_on(Tree::open(t.dev.clone(), CFG8)).unwrap());
        assert_eq!(back.0.meta(), b"two");
        assert_same(&mut back, &new);
        t.dev.flip_byte(4096 - 2, 50);
        let mut back = T(block_on(Tree::open(t.dev.clone(), CFG8)).unwrap());
        assert_eq!(back.0.meta(), b"one");
        assert_same(&mut back, &old);
    }

    #[test]
    fn pages_of_old_checkpoints_are_used_again() {
        let dev = Rc::new(SimDevice::new(4096, 400, 0));
        let mut t = on(dev);
        let mut rng = Rng::new(50);
        let mut model = Model::new();
        let mut low = u64::MAX;
        for round in 0..300 {
            for _ in 0..20 {
                let (k, v) = (key(rng.below(150), 8), rng.bytes_below(600));
                t.put(&k, &v).unwrap();
                model.insert(k, v);
            }
            t.flush();
            if round > 20 {
                low = low.min(t.0.free_pages());
            }
        }
        // thousands of changed pages went through a device of 400: they were freed and used again
        assert!(low > 100, "free pages fell to {low}");
        assert_same(&mut t, &model);
        assert_same(&mut t.reopen(), &model);
    }

    #[test]
    fn meta_comes_back_after_open_and_a_long_meta_is_refused() {
        let mut t = tree();
        assert_eq!(t.0.meta(), b"");
        block_on(t.0.checkpoint(b"hello")).unwrap();
        assert_eq!(t.0.meta(), b"hello");
        assert_eq!(open(t.dev()).0.meta(), b"hello");
        let long = [0; meta::MAX_META + 1];
        assert!(matches!(block_on(t.0.checkpoint(&long)), Err(Error::BadConfig(_))));
        t.put(b"k", b"v").unwrap();
        assert_eq!(t.reopen().get(b"k").as_deref(), Some(&b"v"[..]), "the tree still works");
    }

    #[test]
    fn open_refuses_a_device_without_a_tree_and_another_page_size() {
        let empty = Rc::new(SimDevice::new(4096, 64, 0));
        assert!(matches!(block_on(Tree::open(empty, CFG)), Err(Error::Corrupt(_))));
        let t = tree();
        assert!(matches!(block_on(Tree::open(t.dev(), CFG8)), Err(Error::Corrupt(_))));
    }

    // ---------------------------------------------------------------- checkpoints beside changes

    use crate::io::sim::yield_now;

    #[test]
    fn a_change_made_during_a_checkpoint_is_applied_at_once_and_is_not_part_of_it() {
        for seed in 0..8 {
            let (t, model) = filled(2000, &mut Rng::new(60));
            let dev = t.dev();
            let tree = &t.0;
            let (k, old) = model.iter().next().map(|(k, v)| (k.clone(), v.clone())).unwrap();
            let frozen = Cell::new(false);
            let done = Cell::new(false);
            let mut ex = Executor::new(seed);
            ex.spawn(async {
                tree.checkpoint_begin(|| frozen.set(true)).await.unwrap();
                tree.checkpoint_end(b"frozen").await.unwrap();
                done.set(true);
            });
            ex.spawn(async {
                while !frozen.get() {
                    yield_now().await;
                }
                tree.put(&k, b"changed during the checkpoint").await.unwrap();
                tree.put(b"new key", b"1").await.unwrap();
                tree.del(&key(1, 8)).await.unwrap();
                let now = tree.get(&k).await.unwrap();
                assert_eq!(now.as_deref(), Some(&b"changed during the checkpoint"[..]));
            });
            ex.run();
            drop(ex);
            assert!(done.get());
            let mut then = open(Rc::new(dev.restart()));
            assert_eq!(then.0.meta(), b"frozen");
            assert_eq!(then.get(&k), Some(old));
            assert_same(&mut then, &model);
            // the next checkpoint has the changes
            block_on(tree.checkpoint(&[])).unwrap();
            let mut next = open(dev);
            assert_eq!(next.get(b"new key").as_deref(), Some(&b"1"[..]));
            assert_eq!(next.get(&k).as_deref(), Some(&b"changed during the checkpoint"[..]));
            assert!(next.check().is_ok());
        }
    }

    #[test]
    fn heavy_changes_during_checkpoints_keep_every_checkpoint_whole_and_leak_no_page() {
        for seed in 0..6 {
            let dev = Rc::new(SimDevice::new(4096, 3000, seed));
            let t = on(dev.clone());
            let tree = &t.0;
            let model = RefCell::new(Model::new());
            // a copy of the device after each checkpoint, with the model at its freeze
            let snapshots = RefCell::new(Vec::new());
            let stop = Cell::new(false);
            let mut ex = Executor::new(seed);
            ex.spawn(async {
                for round in 0..40u8 {
                    let at_freeze = RefCell::new(None);
                    tree.checkpoint_begin(|| *at_freeze.borrow_mut() = Some(model.borrow().clone()))
                        .await
                        .unwrap();
                    tree.checkpoint_end(&[round]).await.unwrap();
                    snapshots
                        .borrow_mut()
                        .push((Rc::new(dev.restart()), at_freeze.into_inner().unwrap()));
                }
                stop.set(true);
            });
            for w in 0..3 {
                let (model, stop) = (&model, &stop);
                ex.spawn(async move {
                    let mut rng = Rng::new(70 + 10 * seed + w);
                    while !stop.get() {
                        let k = key(rng.below(400), 8);
                        if rng.below(3) == 0 {
                            tree.del(&k).await.unwrap();
                            // no await since the change was applied: the model is in step with the tree
                            model.borrow_mut().remove(&k);
                        } else {
                            let v = rng.bytes_below(900);
                            tree.put(&k, &v).await.unwrap();
                            model.borrow_mut().insert(k, v);
                        }
                        yield_now().await;
                    }
                });
            }
            ex.run();
            drop(ex);
            let snapshots = snapshots.into_inner();
            assert_eq!(snapshots.len(), 40);
            for (i, (snapshot, at_freeze)) in snapshots.into_iter().enumerate().skip(25) {
                let mut then = open(snapshot);
                assert_eq!(then.0.meta(), [i as u8]);
                assert_same(&mut then, &at_freeze);
            }
            let mut t = t;
            assert_same(&mut t, &model.borrow());
            // nothing leaked: most of the 3000 pages are still free
            assert!(t.0.free_pages() > 1500, "free pages: {}", t.0.free_pages());
        }
    }

    // ---------------------------------------------------------------- a bounded cache

    const SMALL: Config = Config {
        page_size: PSZ,
        cache_pages: 64,
        ..Config::DEFAULT
    };

    #[test]
    fn a_small_cache_evicts_and_the_tree_stays_correct() {
        for seed in 0..4 {
            let dev = Rc::new(SimDevice::new(4096, 1 << 14, seed));
            let mut t = T(block_on(Tree::create(dev, SMALL)).unwrap());
            let mut rng = Rng::new(80 + seed);
            let mut model = Model::new();
            let mut most = 0;
            for round in 0..60 {
                for _ in 0..150 {
                    let k = key(rng.below(4000), 8);
                    match rng.below(4) {
                        0 => {
                            block_on(t.0.del(&k)).unwrap();
                            model.remove(&k);
                        }
                        1 => assert_eq!(t.get(&k), model.get(&k).cloned()),
                        _ => {
                            let v = rng.bytes_below(700);
                            t.put(&k, &v).unwrap();
                            model.insert(k, v);
                        }
                    }
                }
                t.flush();
                // clean again: reads bring pages in and must push others out
                for _ in 0..200 {
                    let k = key(rng.below(4000), 8);
                    assert_eq!(t.get(&k), model.get(&k).cloned());
                    most = most.max(t.0.pages_in_memory());
                }
                assert_eq!(t.0.dirty_pages(), 0, "round {round}: dirty pages after a checkpoint");
                assert!(
                    t.0.pages_in_memory() <= 64,
                    "{} pages after reads",
                    t.0.pages_in_memory()
                );
                if round % 20 == 19 {
                    assert_same(&mut t, &model);
                }
            }
            assert!(
                most <= 64,
                "{most} pages in memory after a checkpoint, with a cache of 64"
            );
            assert!(t.0.evictions() > 1000, "{} evictions", t.0.evictions());
            assert!(model.len() > 1000 && t.height() >= 3);
        }
    }

    #[test]
    fn a_long_scan_does_not_push_out_the_pages_of_point_reads() {
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = T(block_on(Tree::create(dev.clone(), SMALL)).unwrap());
        for n in 0..6000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = T(block_on(Tree::open(t.reopen().dev(), SMALL)).unwrap());
        // a small hot set, read often
        let hot: Vec<_> = (0..8).map(|i| key(700 * i, 8)).collect();
        let read_hot = |t: &mut T| hot.iter().for_each(|k| assert!(t.get(k).is_some()));
        for _ in 0..5 {
            read_hot(&mut t);
        }
        // a scan of the whole tree: far more leaves than the cache holds
        let before = t.0.evictions();
        let mut cur = Cursor::new(b"", None);
        let mut n = 0;
        while !cur.is_done() {
            n += collect(&mut t, &mut cur, 500).len();
            read_hot(&mut t);
        }
        assert_eq!(n, 6000);
        assert!(t.0.evictions() - before > 300, "the scan went through the cache");
        // the hot pages are still there
        let reads = dev.stats().reads;
        read_hot(&mut t);
        assert_eq!(dev.stats().reads, reads, "no hot page was evicted");
    }

    #[test]
    fn a_batch_that_the_cache_cannot_hold_is_refused() {
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = T(block_on(Tree::create(dev, SMALL)).unwrap());
        for n in 0..6000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = T(block_on(Tree::open(t.reopen().dev(), SMALL)).unwrap());
        // one key in each of hundreds of leaves
        let mut b = Batch::new();
        for n in (0..6000).step_by(10) {
            b.put(&key(n, 8), b"x");
        }
        let reads = t.dev().stats().reads;
        assert_eq!(t.apply(&b), Err(Error::BatchTooLarge));
        // it is refused once it missed more different pages than half the cache, not after many rounds
        let read = t.dev().stats().reads - reads;
        assert!(read <= 64 / 2 + 1, "{read} pages read before the batch was refused");
        assert_eq!(t.get(&key(0, 8)), Some(vec![0; 300]), "nothing was applied");
        // a batch that misses fewer pages than that goes through, even if it is far larger than a "small" one
        let mut b = Batch::new();
        for n in (0..6000).step_by(250) {
            b.put(&key(n, 8), b"x");
        }
        assert_eq!(t.apply(&b), Ok(()));
        assert_eq!(t.get(&key(5750, 8)), Some(b"x".to_vec()));
        let mut small = Batch::new();
        small.put(&key(0, 8), b"x").put(&key(5000, 8), b"y");
        assert_eq!(t.apply(&small), Ok(()));
    }

    #[test]
    fn a_large_cache_limit_does_not_overflow_the_rounds_of_a_batch() {
        let mut t = T(block_on(Tree::create(Rc::new(SimDevice::new(4096, 1 << 14, 0)), SMALL)).unwrap());
        t.put(&key(0, 8), b"v").unwrap();
        // four times the first is 0 in `usize`; the second is the limit while `Tree::check` runs
        for cache_pages in [usize::MAX / 4 + 1, usize::MAX] {
            let mut t = t.reopen_with(Config { cache_pages, ..SMALL });
            assert_eq!(t.put(&key(0, 8), b"x"), Ok(()), "a cache of {cache_pages} pages");
        }
    }

    /// A tree of far more pages than its cache of 64 holds.
    fn larger_than_its_cache() -> T {
        let mut t = T(block_on(Tree::create(Rc::new(SimDevice::new(4096, 1 << 14, 0)), SMALL)).unwrap());
        for n in 0..6000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        t.reopen_with(SMALL)
    }

    #[test]
    fn a_check_that_is_dropped_gives_the_cache_limit_back() {
        let t = larger_than_its_cache();
        {
            let mut check = std::pin::pin!(t.0.check());
            while t.0.pages_in_memory() <= 64 {
                assert_eq!(poll_once(check.as_mut()), None);
            }
        }
        assert_eq!(t.0.core.borrow().cache_pages(), 64);
        assert!(t.0.pages_in_memory() <= 64, "{} pages", t.0.pages_in_memory());
    }

    #[test]
    fn a_check_dropped_inside_a_read_gives_the_cache_limit_back() {
        let t = larger_than_its_cache();
        // its page is in memory before the check reads
        assert!(block_on(t.0.get(&key(0, 8))).unwrap().is_some());
        let mut check = Box::pin(t.0.check());
        while t.0.pages_in_memory() <= 64 {
            assert_eq!(poll_once(check.as_mut()), None);
        }
        // the tree is borrowed while the closure runs
        block_on(t.0.get_with(&key(0, 8), |_| drop(check))).unwrap();
        assert_eq!(t.0.core.borrow().cache_pages(), 64);
        // room is made later, here by a checkpoint
        block_on(t.0.checkpoint(&[])).unwrap();
        assert!(t.0.pages_in_memory() <= 64, "{} pages", t.0.pages_in_memory());
        // the pages it was reading can be read again
        assert_eq!(block_on(t.0.check()), Ok(6000));
    }

    #[test]
    fn two_checks_that_overlap_give_the_cache_limit_back() {
        let t = larger_than_its_cache();
        let mut first = std::pin::pin!(t.0.check());
        let mut second = std::pin::pin!(t.0.check());
        assert_eq!(poll_once(first.as_mut()), None);
        assert_eq!(poll_once(second.as_mut()), None);
        assert_eq!(block_on(first), Ok(6000));
        assert_eq!(t.0.core.borrow().cache_pages(), usize::MAX, "the second one still runs");
        assert_eq!(block_on(second), Ok(6000));
        assert_eq!(t.0.core.borrow().cache_pages(), 64);
        assert!(t.0.pages_in_memory() <= 64, "{} pages", t.0.pages_in_memory());
    }

    #[test]
    fn a_read_that_is_dropped_leaves_its_page_to_the_next_call() {
        let (t, k) = (larger_than_its_cache(), key(0, 8));
        {
            let mut get = std::pin::pin!(t.0.get(&k));
            assert_eq!(poll_once(get.as_mut()), None, "it reads a page");
        }
        assert!(block_on(t.0.get(&k)).unwrap().is_some());
    }

    #[test]
    fn a_read_that_is_dropped_wakes_the_call_that_waits_for_its_page() {
        let (t, k) = (larger_than_its_cache(), key(0, 8));
        let mut waits = std::pin::pin!(t.0.get(&k));
        {
            let mut reads = std::pin::pin!(t.0.get(&k));
            assert_eq!(poll_once(reads.as_mut()), None);
            assert_eq!(poll_once(waits.as_mut()), None);
            assert_eq!(t.0.reads.get(), 0, "one call reads the page, and no read has ended");
        }
        assert!(block_on(waits).unwrap().is_some());
    }

    #[test]
    fn a_check_that_is_dropped_leaves_its_pages_to_the_next_check() {
        let t = larger_than_its_cache();
        {
            let mut check = std::pin::pin!(t.0.check());
            while t.0.pages_in_memory() <= 64 {
                assert_eq!(poll_once(check.as_mut()), None);
            }
            assert!(t.0.loading.borrow().len() > 1, "it reads many pages at a time");
        }
        assert_eq!(block_on(t.0.check()), Ok(6000));
    }

    #[test]
    fn a_checkpoint_that_waited_for_one_that_failed_is_refused() {
        let mut t = tree();
        for n in 0..200 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        t.dev().crash_at_write(3);
        let mut first = std::pin::pin!(t.0.checkpoint(&[]));
        let mut next = std::pin::pin!(t.0.checkpoint(&[]));
        assert_eq!(poll_once(first.as_mut()), None);
        assert_eq!(poll_once(next.as_mut()), None);
        assert!(matches!(block_on(first), Err(Error::Io(_))));
        assert_eq!(block_on(next), Err(Error::Poisoned));
    }

    #[test]
    fn a_checkpoint_that_is_dropped_ends_the_calls_that_wait_for_it() {
        let mut t = tree();
        for n in 0..200 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let (k, before) = (key(0, 8), t.0.writes.get());
        let mut get = std::pin::pin!(t.0.get(&k));
        let mut next = std::pin::pin!(t.0.checkpoint(&[]));
        {
            let mut checkpoint = std::pin::pin!(t.0.checkpoint(&[]));
            while t.0.writes.get() == before {
                assert_eq!(poll_once(checkpoint.as_mut()), None);
            }
            assert_eq!(poll_once(get.as_mut()), None, "its page is being written");
            assert_eq!(poll_once(next.as_mut()), None);
        }
        assert_eq!(block_on(get), Err(Error::Poisoned));
        assert_eq!(block_on(next), Err(Error::Poisoned));
    }

    #[test]
    fn a_checkpoint_that_panics_poisons_the_tree() {
        let t = tree();
        let checkpoint = t.0.checkpoint_begin_with(|_, _| panic!("in the hook"), || ());
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| block_on(checkpoint)));
        assert!(caught.is_err());
        assert_eq!(block_on(t.0.checkpoint(&[])), Err(Error::Poisoned));
    }

    #[test]
    fn a_checkpoint_dropped_inside_a_read_poisons_the_tree() {
        let mut t = tree();
        for n in 0..3000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let before = t.0.writes.get();
        let mut checkpoint = Box::pin(t.0.checkpoint(&[]));
        while t.0.writes.get() == before {
            assert_eq!(poll_once(checkpoint.as_mut()), None);
        }
        let k = (0..3000)
            .map(|n| key(n, 8))
            .find(|k| poll_once(std::pin::pin!(t.0.get(k)).as_mut()).is_some())
            .expect("a page that is not being written");
        // the tree is borrowed while the closure runs
        block_on(t.0.get_with(&k, |_| drop(checkpoint))).unwrap();
        assert_eq!(block_on(t.0.get(&k)), Err(Error::Poisoned));
        assert_eq!(block_on(t.0.checkpoint(&[])), Err(Error::Poisoned));
    }

    #[test]
    fn a_cache_under_64_pages_is_refused() {
        let cfg = Config {
            cache_pages: 63,
            ..Config::DEFAULT
        };
        let r = block_on(Tree::create(Rc::new(SimDevice::new(4096, 1 << 10, 0)), cfg));
        assert!(matches!(r, Err(Error::BadConfig(_))));
    }

    // ---------------------------------------------------------------- range delete

    fn del_range(t: &mut T, model: &mut Model, a: &[u8], b: &[u8]) {
        block_on(t.0.del_range(a, b)).unwrap();
        model.retain(|k, _| !(a <= k.as_slice() && k.as_slice() < b));
    }

    #[test]
    fn a_range_delete_removes_exactly_its_range() {
        let (mut t, mut model) = filled(3000, &mut Rng::new(90));
        del_range(&mut t, &mut model, &key(1000, 8), &key(1010, 8));
        del_range(&mut t, &mut model, &key(2000, 8), &key(4000, 8));
        del_range(&mut t, &mut model, &key(500, 8), &key(500, 8));
        del_range(&mut t, &mut model, &key(700, 8), &key(600, 8));
        assert_same(&mut t, &model);
        del_range(&mut t, &mut model, b"", b"zzzz");
        assert_same(&mut t, &model);
        assert_eq!((model.len(), t.height(), t.0.pages_in_memory()), (0, 1, 1));
    }

    #[test]
    fn random_range_deletes_match_a_model() {
        for seed in 0..5 {
            let dev = Rc::new(SimDevice::new(4096, 1 << 14, seed));
            let mut t = T(block_on(Tree::create(dev, SMALL)).unwrap());
            let mut rng = Rng::new(100 + seed);
            let mut model = Model::new();
            for round in 0..200 {
                let mut b = Batch::new();
                for _ in 0..40 {
                    let k = key(rng.below(3000), 8);
                    let v = rng.bytes_below(500);
                    b.put(&k, &v);
                    model.insert(k, v);
                }
                assert_eq!(t.apply(&b), Ok(()));
                // a range of any width: a few keys, or most of the tree
                let from = rng.below(3000);
                let width = if rng.below(5) == 0 {
                    rng.below(2500)
                } else {
                    rng.below(60)
                };
                del_range(&mut t, &mut model, &key(from, 8), &key(from + width, 8));
                if round % 10 == 9 {
                    t.flush();
                }
                if round % 40 == 39 {
                    assert_same(&mut t, &model);
                    assert_same(&mut t.reopen_with(SMALL), &model);
                }
            }
        }
    }

    #[test]
    fn a_batch_mixes_range_deletes_with_other_operations_in_order() {
        let (mut t, mut model) = filled(3000, &mut Rng::new(91));
        let mut b = Batch::new();
        // a put that the range delete after it removes again; a put and a delete outside; a delete inside
        b.put(&key(1500, 8), b"gone");
        b.del_range(&key(1000, 8), &key(2000, 8));
        b.put(&key(2500, 8), b"stays");
        b.del(&key(1700, 8));
        b.del(&key(300, 8));
        b.del_range(&key(2000, 8), &key(2100, 8));
        assert_eq!(t.apply(&b), Ok(()));
        model.retain(|k, _| !(key(1000, 8) <= *k && *k < key(2100, 8)));
        model.insert(key(2500, 8), b"stays".to_vec());
        model.remove(&key(300, 8));
        assert_same(&mut t, &model);

        let mut bad = Batch::new();
        bad.del_range(&key(100, 8), &key(200, 8)).put(&key(150, 8), b"inside");
        assert!(matches!(t.apply(&bad), Err(Error::BadBatch(_))));
        let mut bad = Batch::new();
        bad.del_range(&key(100, 8), &key(200, 8))
            .del_range(&key(150, 8), &key(250, 8));
        assert!(matches!(t.apply(&bad), Err(Error::BadBatch(_))));
        assert_same(&mut t, &model);
    }

    #[test]
    fn a_range_delete_reads_the_two_edges_and_no_leaf_in_between() {
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = on(dev.clone());
        for n in 0..9000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        let free_before = t.0.free_pages();
        let reads = dev.stats().reads;
        block_on(t.0.del_range(&key(500, 8), &key(8500, 8))).unwrap();
        let for_the_delete = dev.stats().reads - reads;
        assert!(
            for_the_delete <= 2 * u64::from(t.height()),
            "{for_the_delete} reads for the delete itself"
        );

        // the pages come back with the next checkpoint: it reads the interior pages of the range, not its leaves
        t.flush();
        let freed = t.0.free_pages() - free_before;
        let all = dev.stats().reads - reads;
        assert!(freed > 600, "{freed} pages freed");
        assert!(all < freed / 20, "{all} reads to free {freed} pages");
        assert_eq!(t.0.leaked(), 0);
        assert_eq!(t.check(), Ok(1000));
        assert_eq!(t.reopen().check(), Ok(1000));
    }

    #[test]
    fn a_dead_page_that_cannot_be_read_leaks_and_the_tree_goes_on() {
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = on(dev.clone());
        for n in 0..9000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        assert!(t.height() >= 3);
        // bring the pages of the keys used below into memory
        assert!(t.get(&key(100, 8)).is_some() && t.get(b"still").is_none());
        block_on(t.0.del_range(&key(500, 8), &key(8500, 8))).unwrap();
        // damage every page that is not in memory: the dead interior pages are among them
        let loaded = t.0.core.borrow().loaded_addrs();
        for addr in 2..dev.geometry().blocks {
            if !loaded.contains(&addr) {
                dev.flip_byte(addr, 200);
            }
        }
        block_on(t.0.reap()).unwrap();
        assert!(t.0.leaked() > 0);
        t.put(b"still", b"works").unwrap();
        assert_eq!(t.get(b"still").as_deref(), Some(&b"works"[..]));
        assert_eq!(t.get(&key(100, 8)), Some(vec![0; 300]));
        assert_eq!(t.get(&key(5000, 8)), None);
    }

    // ---------------------------------------------------------------- leaf merge

    #[test]
    fn deleting_most_keys_gives_most_pages_back() {
        let mut t = tree();
        for n in 0..8000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let before = t.0.pages_in_memory();
        // four of every five keys go, spread evenly: no leaf becomes empty by itself
        for n in (0..8000).filter(|n| n % 5 != 0) {
            assert!(t.del(&key(n, 8)));
        }
        let after = t.0.pages_in_memory();
        // the keys came in rising order, so the leaves were full before: a fifth of the keys cannot need half of them
        assert!(after * 2 < before, "{before} pages before, {after} after");
        assert_eq!(t.check(), Ok(1600));
        for n in (0..8000).step_by(5) {
            assert_eq!(t.get(&key(n, 8)), Some(vec![0; 300]));
        }
        assert_eq!(t.reopen().check(), Ok(1600));
    }

    #[test]
    fn a_merge_never_reads_a_page() {
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = on(dev.clone());
        for n in 0..4000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let mut t = t.reopen();
        // only the path of each deleted key is in memory: its neighbours are not, so nothing merges and nothing is read
        for n in (0..4000).step_by(40) {
            let paths = dev.stats().reads;
            for m in n..n + 9 {
                assert!(t.del(&key(m, 8)));
            }
            assert!(
                dev.stats().reads - paths <= 2 * u64::from(t.height()),
                "only paths are read"
            );
        }
        assert_eq!(t.check(), Ok(4000 - 900));
    }

    #[test]
    fn a_batch_merges_no_leaf_that_it_did_not_change() {
        // long keys, so that an interior page has few children; no delta entries, so that a changed leaf is written
        let long = |n| key(n, 300);
        let cfg = Config { delta_cap: 0, ..CFG };
        // `beside`: the batch comes while a checkpoint runs that has not written that parent and its leaves yet
        for beside in [false, true] {
            let mut t = tree();
            for n in 0..400 {
                t.put(&long(n), b"").unwrap();
            }
            // the first key of every leaf, and of every leaf that is the first one of its parent: a cold tree reads
            // one page for the one and two for the other
            let mut t = t.reopen_with(cfg);
            assert_eq!(t.height(), 3);
            let (mut leaves, mut firsts) = (Vec::new(), Vec::new());
            for n in 0..400 {
                let reads = t.dev().stats().reads;
                t.get(&long(n)).unwrap();
                let reads = t.dev().stats().reads - reads;
                if reads > 0 {
                    leaves.push(n);
                }
                if reads > 1 {
                    firsts.push(n);
                }
            }
            // under the second parent: a first leaf that is thin, and could not merge while the next one was full
            let first = firsts[1];
            let at = leaves.iter().position(|&n| n == first).unwrap();
            let (second, third) = (leaves[at + 1], leaves[at + 2]);
            for n in (first + 2..second).chain(second + 5..third) {
                assert!(t.del(&long(n)));
            }
            let left = t.check().unwrap();
            // the batch empties every leaf under the first parent: their keys now lead to that thin leaf, whose
            // parent the batch did not make changeable
            let mut b = Batch::new();
            for n in 0..first {
                b.del(&long(n));
            }
            let pages = t.0.pages_in_memory();
            if beside {
                block_on(t.0.checkpoint_begin(|| block_on(t.0.apply(&b)).unwrap())).unwrap();
                block_on(t.0.checkpoint_end(&[])).unwrap();
                assert_eq!(open(t.dev()).check(), Ok(left));
            } else {
                t.flush();
                t.apply(&b).unwrap();
            }
            let left = left - first as usize;
            assert_eq!(t.check(), Ok(left));
            // a page that is changed below a clean parent would never be written
            t.flush();
            assert_eq!(t.0.dirty_pages(), 0);
            assert_eq!(t.reopen().check(), Ok(left));
            // the leaf is still thin, and merges with the next one when a delete changes it
            let before = t.0.pages_in_memory();
            assert!(before < pages && t.del(&long(first)));
            assert_eq!(t.0.pages_in_memory(), before - 1);
        }
    }

    // ---------------------------------------------------------------- key prefixes

    /// Keys of families with long shared beginnings, and now and then a key of its own.
    fn family_key(rng: &mut Rng, keys: u64) -> Vec<u8> {
        let n = rng.below(keys);
        match rng.below(100) {
            0 => format!("{n}").into_bytes(),
            1..=40 => format!("pool/0007/object-{n:06}").into_bytes(),
            41..=70 => format!("pool/0007/object-{:06}/attr-{}", n / 8, n % 8).into_bytes(),
            _ => format!("pool/0012/snapshot/{n:06}").into_bytes(),
        }
    }

    #[test]
    fn keys_with_shared_beginnings_match_a_model_through_splits_merges_deltas_and_restarts() {
        for (seed, cfg) in [(1, CFG), (2, SMALL)] {
            let dev = Rc::new(SimDevice::new(4096, 1 << 14, seed));
            let mut t = T(block_on(Tree::create(dev.clone(), cfg)).unwrap());
            let (mut rng, mut model) = (Rng::new(seed), Model::new());
            for round in 0..60 {
                // rounds that mostly put, and rounds that mostly delete, so that leaves split and merge
                let deletes = if round % 6 >= 4 { 80 } else { 15 };
                for _ in 0..400 {
                    let k = family_key(&mut rng, 3000);
                    if rng.below(100) < deletes {
                        block_on(t.0.del(&k)).unwrap();
                        model.remove(&k);
                    } else {
                        let v = rng.bytes_below(120);
                        t.put(&k, &v).unwrap();
                        model.insert(k, v);
                    }
                }
                if round % 3 == 2 {
                    t.flush();
                }
                if round % 12 == 11 {
                    assert_same(&mut t, &model);
                    let mut got = Vec::new();
                    t.scan(
                        &mut Cursor::new(b"pool/0007/object-0010", Some(b"pool/0012")),
                        |k, v| {
                            got.push((k.to_vec(), v.to_vec()));
                            ControlFlow::Continue(())
                        },
                    );
                    let want: Vec<_> = model
                        .range(b"pool/0007/object-0010".to_vec()..b"pool/0012".to_vec())
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    assert_eq!(got, want, "a scan delivers whole keys");
                    t.flush();
                    assert_same(
                        &mut T(block_on(Tree::open(Rc::new(dev.restart()), cfg)).unwrap()),
                        &model,
                    );
                }
            }
        }
    }

    #[test]
    fn a_key_that_cuts_the_long_prefix_of_one_half_goes_where_it_fits() {
        // The leaf splits at the place of the last key. The left half has more free space, but only as long as its
        // keys share 200 bytes: the new key shares two of them.
        let mut t = tree();
        let mut model = Model::new();
        let long = |n: u32| [b"ab", &[1; 198][..], &n.to_be_bytes()].concat();
        for (k, len) in (0..15)
            .map(|n| (long(n), 0))
            .chain([(b"b".to_vec(), 890), (b"ab\x02".to_vec(), 980)])
        {
            t.put(&k, &vec![7; len]).unwrap();
            model.insert(k, vec![7; len]);
        }
        assert_same(&mut t, &model);
    }

    #[test]
    fn long_shared_beginnings_and_large_entries_match_a_model() {
        // Small trees: a leaf must hold one whole run and little else. Seven of them panicked before #119 was fixed.
        for seed in 0..3000 {
            let (mut rng, mut t, mut model) = (Rng::new(seed), tree(), Model::new());
            for _ in 0..5 {
                let mut start = vec![1; 200];
                start[0] = rng.below(2) as u8;
                // a run of small entries whose keys share 200 bytes, or one entry that shares a few of these bytes and
                // sorts above the run: half of them are near the limit, the others have any size
                let (entries, least, most) = if rng.below(2) == 0 {
                    (12 + rng.below(8), 0, 20)
                } else {
                    start.truncate(2 + rng.below(20) as usize);
                    start.push(2);
                    let most = page::max_entry(PSZ) as u64 - 24;
                    (1, rng.below(2) * (most - 50), most)
                };
                for _ in 0..entries {
                    let k = [&start[..], &(rng.below(300) as u16).to_be_bytes()].concat();
                    let v = vec![7; (least + rng.below(most - least)) as usize];
                    t.put(&k, &v).unwrap();
                    model.insert(k, v);
                }
            }
            assert_same(&mut t, &model);
        }
    }

    #[test]
    fn a_shared_beginning_is_stored_once_per_leaf() {
        // 2000 keys of 70 bytes that share 64 of them, with values of 30 bytes: 104 bytes each without a prefix
        let mut t = tree();
        let before = t.0.free_pages();
        for n in 0..2000 {
            t.put(format!("{:/<64}{n:06}", "bucket/with/a/long/name").as_bytes(), &[1; 30])
                .unwrap();
        }
        t.flush();
        let pages = before - t.0.free_pages();
        // without prefixes the keys alone would fill 2000 * 104 / 4096 = 51 leaves that are full to the last byte
        assert!(pages < 40, "{pages} pages");
        assert_eq!(t.check(), Ok(2000));
    }

    // ---------------------------------------------------------------- leaf deltas

    #[test]
    fn an_entry_built_ahead_is_dropped_when_its_leaf_changes_again() {
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = on(dev.clone());
        let mut model = Model::new();
        for n in 0..3000 {
            let (k, v) = (key(n, 8), vec![1; 200]);
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        t.flush();
        for n in (0..3000).step_by(30) {
            t.put(&key(n, 8), &[2; 200]).unwrap();
            model.insert(key(n, 8), vec![2; 200]);
        }
        // the slices before a freeze, as a checkpoint runs them
        while t.0.core.borrow_mut().draft(7) {}
        let built = t.0.core.borrow().drafts();
        assert!(built > 50, "an entry is ready for every changed leaf: {built}");
        // one leaf changes again, in a key the entry holds and in one it does not; another loses a key
        for (n, v) in [(0, 3), (1, 3)] {
            t.put(&key(n, 8), &[v; 100]).unwrap();
            model.insert(key(n, 8), vec![v; 100]);
        }
        assert!(t.del(&key(1500, 8)));
        model.remove(&key(1500, 8));
        assert!(t.0.core.borrow().drafts() < built, "their entries are dropped");
        let before = dev.stats().write_bytes;
        t.flush();
        assert!(
            dev.stats().write_bytes - before < 100 * 4096 / 2,
            "still written as entries"
        );
        assert_eq!(t.0.core.borrow().drafts(), 0);
        assert_same(&mut t, &model);
        assert_same(&mut open(Rc::new(dev.restart())), &model);
    }

    #[test]
    fn small_changes_are_written_as_delta_entries_and_come_back_after_reload() {
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = on(dev.clone());
        let mut model = Model::new();
        for n in 0..3000 {
            let (k, v) = (key(n, 8), vec![n as u8; 200]);
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        t.flush();
        let mut rng = Rng::new(110);
        for round in 0..30 {
            let before = dev.stats().write_bytes;
            for _ in 0..100 {
                let k = key(rng.below(3000), 8);
                if rng.below(5) == 0 {
                    block_on(t.0.del(&k)).unwrap();
                    model.remove(&k);
                } else {
                    let v = vec![round as u8; 150 + rng.below(100) as usize];
                    t.put(&k, &v).unwrap();
                    model.insert(k, v);
                }
            }
            t.flush();
            // a hundred changes of about 200 bytes: far less than a hundred leaves of 4 KiB
            let written = dev.stats().write_bytes - before;
            assert!(
                written < 100 * 4096 / 2,
                "round {round}: {written} bytes for 100 small changes"
            );
            if round % 10 == 9 {
                // from memory, after eviction (base plus chain), and after a restart
                assert_same(&mut t, &model);
                t.0.evict_clean();
                assert_same(&mut t, &model);
                assert_same(&mut open(Rc::new(dev.restart())), &model);
            }
        }
    }

    #[test]
    fn with_deltas_off_every_changed_leaf_is_written_whole() {
        let cfg = Config {
            page_size: PSZ,
            delta_cap: 0,
            ..Config::DEFAULT
        };
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = T(block_on(Tree::create(dev.clone(), cfg)).unwrap());
        for n in 0..3000 {
            t.put(&key(n, 8), &[0; 200]).unwrap();
        }
        t.flush();
        let writes = dev.stats().writes;
        t.put(&key(77, 8), b"new").unwrap();
        t.flush();
        let bitmap_pages = (dev.geometry().blocks / 8).div_ceil(meta::bits_per_page(PSZ) as u64);
        assert_eq!(dev.stats().writes - writes, u64::from(t.height()) + bitmap_pages + 2);
    }

    #[test]
    fn delta_pages_are_cleaned_and_old_chains_folded_so_both_stay_in_their_budget() {
        // a small budget: 64 KiB of chains, so at most 64 delta pages
        let cfg = Config {
            page_size: PSZ,
            delta_cap: 64 << 10,
            ..Config::DEFAULT
        };
        let dev = Rc::new(SimDevice::new(4096, 3000, 0));
        let mut t = T(block_on(Tree::create(dev.clone(), cfg)).unwrap());
        let mut model = Model::new();
        for n in 0..4000 {
            let (k, v) = (key(n, 8), vec![n as u8; 150]);
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        t.flush();
        let mut rng = Rng::new(120);
        let (mut most_pages, mut most_bytes, mut low) = (0, 0, u64::MAX);
        for round in 0..400 {
            for _ in 0..40 {
                let k = key(rng.below(4000), 8);
                let v = vec![round as u8; 100 + rng.below(100) as usize];
                t.put(&k, &v).unwrap();
                model.insert(k, v);
            }
            t.flush();
            let (pages, bytes) = t.0.delta_stats();
            (most_pages, most_bytes) = (most_pages.max(pages), most_bytes.max(bytes));
            low = low.min(t.0.free_pages());
            if round % 100 == 99 {
                assert_same(&mut t, &model);
                assert_same(&mut open_with(Rc::new(dev.restart()), cfg), &model);
            }
        }
        assert!(most_pages <= 64 && most_pages > 8, "{most_pages} delta pages");
        assert!(most_bytes <= 64 << 10, "{most_bytes} bytes of chains");
        assert!(low > 1500, "free pages fell to {low}");
    }

    #[test]
    fn the_longest_chain_is_folded_first_when_the_chains_near_the_cap() {
        let cfg = Config {
            page_size: PSZ,
            delta_cap: 64 << 10,
            ..Config::DEFAULT
        };
        let dev = Rc::new(SimDevice::new(4096, 1 << 14, 0));
        let mut t = T(block_on(Tree::create(dev.clone(), cfg)).unwrap());
        for n in 0..16000 {
            t.put(&key(n, 8), &[0; 150]).unwrap();
        }
        t.flush();
        let chain = |t: &T, n: u64| t.0.core.borrow().chain_of(&key(n, 8));
        // one leaf gets a long chain: an entry at each of six checkpoints
        for round in 1..=6 {
            t.put(&key(10, 8), &[round; 150]).unwrap();
            t.flush();
        }
        let long = chain(&t, 10);
        assert!(long > 6 * 150);
        // many leaves get one entry each, until the chains hold more than three quarters of the cap
        let mut n = 100;
        while t.0.delta_stats().1 <= (64 << 10) / 4 * 3 {
            for _ in 0..40 {
                t.put(&key(n, 8), &[9; 150]).unwrap();
                n += 30;
            }
            assert!(n < 4000 * 4);
            t.flush();
        }
        assert_eq!(chain(&t, 10), long, "no fold below the mark");
        let short = chain(&t, 100);
        assert!(short > 0 && short < long / 3);
        // the next checkpoint folds: the leaf with the longest chain is written whole, a short chain stays
        let writes = dev.stats().write_bytes;
        t.put(&key(15990, 8), &[9; 150]).unwrap();
        t.flush();
        assert_eq!(chain(&t, 10), 0, "the longest chain is gone");
        assert_eq!(chain(&t, 100), short, "a short chain is kept");
        // what is left is under the mark again, but for the entry this checkpoint added
        let left = t.0.delta_stats().1;
        assert!(left <= (64 << 10) / 4 * 3 + 256, "{left} bytes of chains");
        // it took a few whole leaves, not one for each chain
        assert!(dev.stats().write_bytes - writes < 40 * PSZ as u64);
        assert_eq!(t.get(&key(10, 8)), Some(vec![6; 150]));
        assert_eq!(t.reopen().get(&key(10, 8)), Some(vec![6; 150]));
    }

    #[test]
    fn a_check_of_a_tree_on_the_device_reads_each_page_once_and_walks_few_times() {
        let dev = Rc::new(SimDevice::new(4096, 1 << 16, 0));
        let mut t = on(dev.clone());
        for n in 0..40_000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let pages = t.0.pages_in_memory() as u64;
        assert!(pages > 3000 && t.height() >= 3);
        let mut t = t.reopen();
        let reads = dev.stats().reads;
        let start = std::time::Instant::now();
        assert_eq!(t.check(), Ok(40_000));
        assert_eq!(dev.stats().reads - reads, pages);
        // 0.2 s in a debug build; with a walk from the root for every missing page it was 11 s
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn keys_in_rising_order_leave_full_leaves() {
        // 8000 entries of 314 bytes are 615 full pages of 4 KiB
        let mut t = tree();
        for n in 0..8000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        assert!(t.0.pages_in_memory() < 680, "{} pages", t.0.pages_in_memory());
        // three runs that rise side by side, as the records of three kinds for each new object: the leaf at the
        // end of a run holds the start of the next run too
        let mut t = tree();
        for n in 0..2700u64 {
            for kind in *b"aeo" {
                t.put(&[&[kind][..], &key(n, 8)].concat(), &[0; 300]).unwrap();
            }
        }
        // 8100 entries of 315 bytes are 623 full pages; a split in the middle gives twice as many
        assert!(t.0.pages_in_memory() < 760, "{} pages", t.0.pages_in_memory());
        assert_eq!(t.check(), Ok(8100));
        // random order still gives leaves that are two thirds full or more
        let (mut t, mut rng) = (tree(), Rng::new(140));
        let mut ids: Vec<u64> = (0..8000).collect();
        for i in (1..ids.len()).rev() {
            ids.swap(i, rng.below(i as u64 + 1) as usize);
        }
        for n in ids {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        assert!(t.0.pages_in_memory() < 1000, "{} pages", t.0.pages_in_memory());
        assert_eq!(t.check(), Ok(8000));
    }

    #[test]
    fn a_value_of_the_same_length_is_written_in_place() {
        let mut t = tree();
        for n in 0..8000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let pages = t.0.pages_in_memory();
        // the leaves are full: an overwrite must not need room, a split or a new page
        for n in 0..8000 {
            t.put(&key(n, 8), &[1; 300]).unwrap();
        }
        assert_eq!(t.0.pages_in_memory(), pages);
        assert_eq!(t.get(&key(4321, 8)), Some(vec![1; 300]));
        t.flush();
        assert_eq!(t.reopen().get(&key(4321, 8)), Some(vec![1; 300]));
        assert_eq!(t.check(), Ok(8000));
    }

    #[test]
    fn a_page_that_arrives_after_the_tree_gave_it_up_is_not_installed() {
        let (mut t, _) = filled(3000, &mut Rng::new(130));
        let t = t.reopen();
        let tree = &t.0;
        // find the leaf of a key without loading it: load only what the way to it needs above the leaf
        let k = key(2500, 8);
        let want = loop {
            let Err(Stop::Want(want)) = tree.core.borrow().find(&k) else {
                panic!("the leaf is in memory");
            };
            if want.level == 0 {
                break want;
            }
            block_on(tree.make_available(want)).unwrap();
        };
        // its read is "in flight": the bytes are on their way
        let block = tree.core.borrow().block_of(want.child.addr);
        let (r, buf) = block_on(tree.dev.read_at(block, tree.dev.alloc(PSZ)));
        r.unwrap();
        // meanwhile a range delete drops that leaf, unread: it lies between the two ends of the range
        block_on(tree.del_range(&key(1000, 8), &key(4000, 8))).unwrap();
        let limit = tree.core.borrow().cache_pages();
        tree.core.borrow_mut().install(want, buf, limit).unwrap();
        assert_eq!(
            tree.core.borrow().cache.state_of(want.child.addr),
            PageState::Absent,
            "the stale leaf stays out"
        );
        assert_eq!(block_on(tree.get(&k)), Ok(None));
        assert!(block_on(tree.check()).is_ok());
    }

    #[test]
    fn a_page_that_arrives_after_the_freeze_that_gave_it_up_is_not_installed() {
        let (mut t, _) = filled(3000, &mut Rng::new(130));
        let t = t.reopen();
        let tree = &t.0;
        let k = key(2500, 8);
        let want = loop {
            let Err(Stop::Want(want)) = tree.core.borrow().find(&k) else {
                panic!("the leaf is in memory");
            };
            if want.level == 0 {
                break want;
            }
            block_on(tree.make_available(want)).unwrap();
        };
        // its read is "in flight" while a range delete drops the leaf and a checkpoint starts
        let block = tree.core.borrow().block_of(want.child.addr);
        let (r, buf) = block_on(tree.dev.read_at(block, tree.dev.alloc(PSZ)));
        r.unwrap();
        block_on(tree.del_range(&key(1000, 8), &key(4000, 8))).unwrap();
        block_on(tree.checkpoint_begin(|| ())).unwrap();
        let limit = tree.core.borrow().cache_pages();
        tree.core.borrow_mut().install(want, buf, limit).unwrap();
        assert_eq!(
            tree.core.borrow().cache.state_of(want.child.addr),
            PageState::Absent,
            "the end of the checkpoint frees this address"
        );
        block_on(tree.checkpoint_end(b"")).unwrap();
        assert!(block_on(tree.check()).is_ok());
    }

    #[test]
    fn a_page_that_arrives_after_the_store_took_its_address_is_not_installed() {
        // a small device: its addresses are soon used again
        let mut t = on(Rc::new(SimDevice::new(4096, 128, 0)));
        for n in 0..100 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        let t = t.reopen();
        let tree = &t.0;
        let k = key(50, 8);
        let want = loop {
            let Err(Stop::Want(want)) = tree.core.borrow().find(&k) else {
                panic!("the leaf is in memory");
            };
            if want.level == 0 {
                break want;
            }
            block_on(tree.make_available(want)).unwrap();
        };
        let addr = want.child.addr;
        // its read is "in flight" while a range delete drops the leaf, a checkpoint frees it and a later one takes it
        let block = tree.core.borrow().block_of(addr);
        let (r, buf) = block_on(tree.dev.read_at(block, tree.dev.alloc(PSZ)));
        r.unwrap();
        block_on(tree.del_range(&key(20, 8), &key(80, 8))).unwrap();
        let taken = (0..100).any(|v| {
            block_on(tree.put(&key(0, 8), &[v; 300])).unwrap();
            block_on(tree.checkpoint(b"")).unwrap();
            let core = tree.core.borrow();
            let ((bitmap, lists), (deltas, dir)) = (core.bitmap_pages(), core.delta_pages());
            [bitmap, lists, deltas, dir].concat().contains(&addr)
        });
        assert!(taken, "the store uses the address for itself");
        let limit = tree.core.borrow().cache_pages();
        tree.core.borrow_mut().install(want, buf, limit).unwrap();
        assert_eq!(tree.core.borrow().cache.state_of(addr), PageState::Absent);
        assert!(block_on(tree.check()).is_ok());
    }
}
