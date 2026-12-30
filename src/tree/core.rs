//! The core of the tree: every step that needs no waiting.
//!
//! Nothing here awaits. A step works on the pages that are in memory. When it needs a page that is not, it returns a
//! [`Want`] and has changed nothing. The async layer in `tree.rs` loads the page and runs the step again.
//!
//! Pages are linked by address: a parent holds the address of a child, and `map` finds the frame of a page in memory
//! by that address.
//!
//! **Shadow addresses.** A page that was written is never written again in place. When a clean page is first changed
//! it gets a new address at once, and its parent is changed to name that address; so the whole way from the root to a
//! changed page is dirty. Writing the dirty pages then needs no address fix-ups, only the checksum of each child put
//! into its parent, bottom-up.

use crate::io::Device;
use crate::tree::addr::{AddrMap, AddrSet};
use crate::tree::alloc::{Bitmap, Changes};
use crate::tree::batch::{Op, Ops};
use crate::tree::delta;
use crate::tree::meta::{self, Slot};
use crate::tree::page::{self, ChildRef, INTERIOR, LEAF};
use crate::tree::{Config, Error, Result};
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashSet;
use std::sync::Arc;

/// Chains are folded, the longest first, when they hold more than this many percent of the cap.
const FOLD_AT: usize = 75;
/// The most leaves folded between two freezes for the length of their chains, and for the age of their chains.
const FOLD_LONGEST: usize = 4096;
const FOLD_OLDEST: usize = 64;

#[cfg(feature = "verify")]
mod proof;
mod scan;
pub use scan::Cursor;

/// A page that must be in memory before a step can go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Want {
    pub child: ChildRef,
    pub level: u8,
    /// A scan wants it.
    pub scan: bool,
}

/// Why a step did not finish: it needs a page, or it failed.
#[derive(Debug)]
pub(crate) enum Stop {
    Want(Want),
    Err(Error),
}

impl From<Want> for Stop {
    fn from(w: Want) -> Self {
        Stop::Want(w)
    }
}

impl From<Error> for Stop {
    fn from(e: Error) -> Self {
        Stop::Err(e)
    }
}

pub(crate) type Try<T> = std::result::Result<T, Stop>;

#[derive(Debug)]
struct Frame<B> {
    /// `None` while the buffer is out for a device write.
    buf: Option<B>,
    addr: u64,
    dirty: bool,
    /// The generation in which the page became dirty.
    generation: u64,
    /// Used since the clock hand last passed: the page gets another round.
    referenced: Cell<bool>,
    /// The number of the install that brought the page in from the device; `None` for a page made in memory.
    installed: Option<u64>,
    /// The version of the page on the device, if there is one that the page in memory still builds on.
    base: Option<Base>,
    /// The page must be written whole: it changed in a way a delta entry cannot carry (a leaf), or its own content
    /// changed and not only the name of a child (an interior page).
    whole: bool,
    /// For a dirty leaf with a base: the keys that puts and deletes changed.
    log: Vec<Vec<u8>>,
    /// The delta entry of `log`, built ahead of the freeze. Dropped whenever `log` changes.
    draft: Option<Vec<u8>>,
}

/// A version of a page on the device: where it is, its checksum, and the number of the checkpoint that wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Base {
    pub at: ChildRef,
    pub checkpoint: u64,
}

/// The delta entries of one leaf version, in the order they were written.
#[derive(Debug)]
struct Chain {
    base: Base,
    /// The changes of each entry, and the delta page that holds it.
    entries: Vec<(Vec<u8>, u64)>,
    bytes: usize,
}

/// A subtree that a range delete unlinked.
#[derive(Debug)]
struct Dead {
    child: ChildRef,
    level: u8,
    /// The start and the end of that range delete.
    range: Arc<(Vec<u8>, Vec<u8>)>,
}

/// A delta page on the device.
#[derive(Clone, Copy, Debug)]
struct DeltaPage {
    crc: u32,
    /// The checkpoint that wrote it: entries apply in this order.
    checkpoint: u64,
    /// Entries whose leaf version is still on the device, of all the entries it was written with.
    live: u32,
    total: u32,
}

/// A delta entry on its way to the device: the leaf version, its changes, and whether it restarts the chain.
pub(crate) type Pending = (Base, Vec<u8>, bool);

/// A delta page of a checkpoint that is not filled yet: its address, and the leaf versions with an entry in it.
type DeltaPlan = (u64, Vec<(Base, bool)>);

/// The first key of the page `p`; the empty key if it has none.
fn first_key(p: &[u8]) -> Cow<'_, [u8]> {
    if page::nslots(p) > 0 {
        page::key(p, 0)
    } else {
        Cow::Borrowed(b"")
    }
}

/// What a delta page read at open holds: where it is, and its entries (base and changes).
pub(crate) type LoadedDeltas = Vec<(ChildRef, u64, Vec<Pending>)>;

/// Where a page is right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageState {
    /// Not in memory: it must be read from the device.
    Absent,
    /// In memory, but its buffer is out for a device write.
    Busy,
    /// In memory and usable.
    Ready,
}

/// One step of a descent: the frame of an interior page and the entry that was followed.
#[derive(Clone, Copy, Debug)]
struct Hop {
    frame: u32,
    index: usize,
}

/// The keys a page may hold, as the pages above it say: at or above `low`, and below `high`. `None`: no bound.
#[derive(Clone, Copy, Default)]
struct Range<'a> {
    low: Option<&'a [u8]>,
    high: Option<&'a [u8]>,
}

/// A page of a checkpoint, by its address at the freeze, and where its parent names it (`None`: it is the root).
#[derive(Clone, Copy, Debug)]
struct Frozen {
    addr: u64,
    parent: Option<(u64, usize)>,
}

/// A checkpoint that is being written. It owns the tree as it was at the freeze.
struct Ckpt<B> {
    /// Pages that became dirty in this generation or before belong to the checkpoint.
    generation: u64,
    /// Its pages, every child before its parent, the root last.
    order: Vec<Frozen>,
    /// More entries that name a page of `order`: only a damaged page has one.
    also: Vec<Frozen>,
    /// Its delta pages, not filled yet: the address of each, and the leaf versions whose entry of this checkpoint
    /// goes into it (with the mark of a chain written again). The addresses are given in the freeze, the bytes are
    /// copied and summed while the checkpoint writes, so that the freeze does not wait for them.
    plan: std::collections::VecDeque<DeltaPlan>,
    /// The directory of the delta pages is written anew: after the delta pages, because it holds their checksums.
    dir_due: bool,
    /// Copies of pages that changed or were dropped after the freeze, before the checkpoint wrote them.
    images: AddrMap<B>,
    /// The pages in use at the freeze, as the words in which they differ from the bitmap of the checkpoint before
    /// ([`Core::saved`]). Nothing is copied or compared that did not change.
    bitmap: Changes,
    /// Pages its tree had given up before the freeze: free once it is durable.
    retired: AddrSet,
    root: ChildRef,
    height: u8,
    /// Nothing changed since the checkpoint before: only the root slot is written.
    clean: bool,
}

/// An entry of a leaf in memory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pos {
    frame: u32,
    index: usize,
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_verify)]
pub(crate) struct Core<D: Device> {
    pub dev: D,
    psz: usize,
    /// Device blocks per page.
    bpp: u64,
    /// Pages the device holds.
    pages: u64,
    frames: Vec<Option<Frame<D::Buf>>>,
    /// Where [`Core::draft`] goes on.
    draft_next: u32,
    free_frames: Vec<u32>,
    map: AddrMap<u32>,
    root: ChildRef,
    /// Levels of the tree: 1 when the root is a leaf.
    height: u8,
    /// The pages in use. Pages 0 and 1 are the root slots, the last two their copies.
    alloc: Bitmap,
    /// Pages the tree no longer uses but the latest checkpoint still does. They are free once the next checkpoint is
    /// durable.
    retired: AddrSet,
    /// The delta chains, by the address of their leaf version. Usually one per address.
    chains: AddrMap<Vec<Chain>>,
    chain_bytes: usize,
    /// Most bytes of chains to keep in memory; 0 turns leaf deltas off.
    delta_cap: usize,
    /// The delta pages on the device, and the pages of their directory.
    dpages: AddrMap<DeltaPage>,
    /// For each delta page, the addresses of the leaf versions with an entry in it, so that cleaning a page does
    /// not look at every chain. An address may stay here after its chain is gone.
    dbases: AddrMap<Vec<u64>>,
    dir: Vec<u64>,
    dir_head: ChildRef,
    /// The set of delta pages changed since the directory was written.
    dir_dirty: bool,
    /// Number of frames with the dirty mark: kept as a count, because every commit asks for it.
    dirty: usize,
    /// Leaf versions whose chains wait to be folded back into a whole leaf, oldest first from the end; and how many
    /// were folded since the latest freeze. `fold_built`: the queue was built since then, so an empty one is not
    /// built again.
    fold_queue: Vec<Base>,
    fold_built: bool,
    folded: usize,
    /// Bytes of the chains folded since the latest freeze: they are still counted in `chain_bytes` until the
    /// checkpoint that writes their leaves is done.
    fold_freed: usize,
    fold_skipped: u64,
    /// The pages of the latest whole bitmap written.
    chain: Vec<u64>,
    /// The pages of the change lists written since, the newest list last, and the newest page of them.
    changes: Vec<u64>,
    changes_head: ChildRef,
    /// The pages of `chain`, `changes` and `dir`, as a set: every page that comes from the device is looked up here.
    own: AddrSet,
    /// The bitmap as the latest checkpoint left it on the device: that bitmap with those lists applied. The next
    /// checkpoint writes how its own bitmap differs from this one.
    saved: Bitmap,
    /// The number of the latest checkpoint.
    seq: u64,
    /// The caller's bytes of the latest checkpoint.
    meta: Vec<u8>,
    /// The first bitmap page of the latest bitmap written.
    bitmap_head: ChildRef,
    /// Counts checkpoints started. A page remembers the generation in which it became dirty.
    generation: u64,
    /// The checkpoint that is being written.
    ckpt: Option<Ckpt<D::Buf>>,
    /// Bytes of delta entries built in the freeze that is running.
    pending: usize,
    /// Subtrees a range delete unlinked: their pages are still in use until [`Core::reap`] has gone through them.
    dead: Vec<Dead>,
    /// Pages of the living tree that [`Core::reap`] asked for and that could not be read. It does not ask again.
    unreadable: AddrSet,
    /// Dead subtrees that could not be read: their pages stay in use until a repair.
    leaked: u64,
    /// Most pages to keep in memory. Dirty pages cannot leave, so there may be more for a while.
    cache_pages: usize,
    /// Calls of `Tree::check` that run now. The cache limit applies only while there is none.
    pub checks: Cell<usize>,
    /// The clock hand: the next frame to look at for eviction.
    hand: usize,
    /// Counts installs and evictions.
    installs: u64,
    evictions: u64,
    /// The interior pages of the latest [`Core::locate`], root first.
    path: Vec<Hop>,
    /// Counts the changes of the tree's shape: a page added or dropped, an entry of an interior page added or
    /// removed. While it stands still, a path that [`Core::locate`] found is still the path.
    shape: u64,
    /// The paths the prepare phase of [`Core::apply`] found, one after the other, and the leaf each one ends in.
    plan: Vec<Hop>,
    plan_leaf: Vec<u32>,
    /// Scratch for [`Core::entry_changes`], so that an entry is allocated once, at its size.
    scratch: Vec<u8>,
    /// Keys whose delete left an empty leaf, each with the frame of that leaf; [`Core::finish`] removes those leaves.
    emptied: Vec<(Vec<u8>, u32)>,
    /// Keys whose delete left a leaf under a third full; [`Core::finish`] tries to merge those leaves.
    thinned: Vec<Vec<u8>>,
}

impl<D: Device> std::fmt::Debug for Core<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("root", &self.root)
            .field("height", &self.height)
            .field("pages_in_memory", &self.map.len())
            .finish_non_exhaustive()
    }
}

impl<D: Device> Core<D> {
    fn with(dev: D, cfg: Config) -> Result<Self> {
        let bpp = Core::blocks_per_page(&dev, cfg)?;
        let (psz, geo) = (cfg.page_size, dev.geometry());
        if cfg.cache_pages < 64 {
            return Err(Error::BadConfig("the cache must hold at least 64 pages"));
        }
        Ok(Core {
            dev,
            psz,
            bpp,
            pages: geo.blocks / bpp,
            frames: Vec::new(),
            draft_next: 0,
            free_frames: Vec::new(),
            map: AddrMap::default(),
            root: ChildRef::default(),
            height: 1,
            alloc: Bitmap::new(geo.blocks / bpp),
            retired: AddrSet::default(),
            chains: AddrMap::default(),
            chain_bytes: 0,
            delta_cap: cfg.delta_cap,
            dpages: AddrMap::default(),
            dbases: AddrMap::default(),
            dir: Vec::new(),
            dir_head: ChildRef::default(),
            dir_dirty: false,
            dirty: 0,
            fold_queue: Vec::new(),
            fold_built: false,
            folded: 0,
            fold_freed: 0,
            fold_skipped: 0,
            chain: Vec::new(),
            changes: Vec::new(),
            changes_head: ChildRef::default(),
            own: AddrSet::default(),
            saved: Bitmap::new(geo.blocks / bpp),
            seq: 0,
            meta: Vec::new(),
            bitmap_head: ChildRef::default(),
            generation: 1,
            ckpt: None,
            pending: 0,
            dead: Vec::new(),
            unreadable: AddrSet::default(),
            leaked: 0,
            cache_pages: cfg.cache_pages,
            checks: Cell::new(0),
            hand: 0,
            installs: 0,
            evictions: 0,
            path: Vec::new(),
            shape: 0,
            plan: Vec::new(),
            plan_leaf: Vec::new(),
            scratch: Vec::new(),
            emptied: Vec::new(),
            thinned: Vec::new(),
        })
    }

    /// Device blocks per page for this configuration, after checking it.
    pub fn blocks_per_page(dev: &D, cfg: Config) -> Result<u64> {
        let geo = dev.geometry();
        let (psz, bs) = (cfg.page_size, geo.block_size as usize);
        if !psz.is_power_of_two() || !(page::MIN_PAGE..=page::MAX_PAGE).contains(&psz) {
            return Err(Error::BadConfig(
                "page size must be a power of two from 4 KiB to 32 KiB",
            ));
        }
        if !psz.is_multiple_of(bs) || psz / bs > geo.max_transfer as usize {
            return Err(Error::BadConfig(
                "a page must be a whole number of blocks in one transfer",
            ));
        }
        Ok((psz / bs) as u64)
    }

    /// A new, empty tree. Nothing is on the device before the first checkpoint.
    pub fn format(dev: D, cfg: Config) -> Result<Self> {
        let mut t = Core::with(dev, cfg)?;
        if t.pages < meta::MIN_PAGES {
            return Err(Error::NoSpace);
        }
        for slot in 0..2 {
            t.alloc.set(slot);
            t.alloc.set(meta::copy_of(slot, t.pages));
        }
        let root = t.new_page(LEAF, 0);
        t.root = t.child_ref(root);
        Ok(t)
    }

    /// The tree of the checkpoint that `slot` describes. Its pages are loaded when they are needed. `alloc`: its
    /// bitmap, read from the pages of the whole bitmap and of the change lists, given after it.
    pub fn load(
        dev: D,
        cfg: Config,
        slot: Slot,
        alloc: Bitmap,
        (chain, changes): (Vec<u64>, Vec<u64>),
        dir: Vec<u64>,
        mut deltas: LoadedDeltas,
    ) -> Result<Self> {
        let mut t = Core::with(dev, cfg)?;
        let used = |a: u64| alloc.is_set(a);
        if alloc.pages() != t.pages
            || (0..2).any(|s| !used(s) || !used(meta::copy_of(s, t.pages)))
            || !used(slot.root.addr)
        {
            return Err(Error::Corrupt("the root slot does not fit the device".into()));
        }
        // The pages of the chains are in use, each once. A list could say otherwise, and then a page of the bitmap
        // would be given out again while the checkpoint still needs it.
        let mut seen = AddrSet::default();
        for &addr in chain.iter().chain(&changes).chain(&dir) {
            if !used(addr) || !seen.insert(addr) {
                return Err(Error::Corrupt(
                    "a page of the bitmap or the directory is not in use, or used twice".into(),
                ));
            }
        }
        (t.root, t.height, t.seq, t.bitmap_head) = (slot.root, slot.height, slot.seq, slot.bitmap);
        // from here on the bitmap notes its changes: against what is on the device now
        let mut alloc = alloc;
        drop(alloc.take_changed());
        (t.saved, t.changes, t.changes_head) = (alloc.clone(), changes, slot.changes);
        (t.alloc, t.chain, t.meta) = (alloc, chain, slot.meta);
        (t.dir, t.dir_head, t.own) = (dir, slot.deltas, seen);
        // the chains, in the order their entries were written
        deltas.sort_by_key(|(at, checkpoint, _)| (*checkpoint, at.addr));
        for (at, checkpoint, entries) in deltas {
            // else the entries of later checkpoints would be applied before these, and an old value would come back
            if checkpoint > t.seq {
                return Err(Error::Corrupt(format!(
                    "delta page {} is newer than the root slot",
                    at.addr
                )));
            }
            // else the next checkpoint would free it again, or its address would be given out while it is needed
            if !t.alloc.is_set(at.addr) {
                return Err(Error::Corrupt(format!("delta page {} is not in use", at.addr)));
            }
            let page = DeltaPage {
                crc: at.crc,
                checkpoint,
                live: 0,
                total: entries.len() as u32,
            };
            // each once: the count of live entries would start again, while the chains keep the entries counted before
            if t.dpages.insert(at.addr, page).is_some() {
                return Err(Error::Corrupt(format!("delta page {} is named twice", at.addr)));
            }
            for (base, changes, restart) in entries {
                // a leaf version whose address is free is gone, and its entries with it
                if !t.alloc.is_set(base.at.addr) {
                    continue;
                }
                if restart {
                    // this entry holds everything since the base: what was loaded for it before is void
                    let chains = t.chains.entry(base.at.addr).or_default();
                    if let Some(chain) = chains.iter_mut().find(|c| c.base == base) {
                        t.chain_bytes -= chain.bytes;
                        chain.bytes = 0;
                        for (_, page) in chain.entries.drain(..) {
                            t.dpages.get_mut(&page).expect("a delta page loaded before").live -= 1;
                        }
                    }
                }
                t.chain_add(base, changes, at.addr);
                t.dpages.get_mut(&at.addr).expect("this delta page").live += 1;
            }
        }
        // a delta page with nothing live is not needed
        let empty: Vec<u64> = t.dpages.iter().filter(|(_, d)| d.live == 0).map(|(&a, _)| a).collect();
        for addr in empty {
            t.drop_dpage(addr);
        }
        Ok(t)
    }

    /// Remember an entry of the chain of `base`, held by the delta page at `page`.
    fn chain_add(&mut self, base: Base, changes: Vec<u8>, page: u64) {
        self.chain_bytes += changes.len();
        let chains = self.chains.entry(base.at.addr).or_default();
        let at = chains.iter().position(|c| c.base == base).unwrap_or_else(|| {
            chains.push(Chain {
                base,
                entries: Vec::new(),
                bytes: 0,
            });
            chains.len() - 1
        });
        chains[at].bytes += changes.len();
        chains[at].entries.push((changes, page));
        self.dbases.entry(page).or_default().push(base.at.addr);
    }

    /// Forget a delta page in which nothing is live. The next checkpoint frees it.
    fn drop_dpage(&mut self, addr: u64) {
        self.dpages.remove(&addr);
        self.dbases.remove(&addr);
        self.retired.insert(addr);
        self.dir_dirty = true;
    }

    /// Bytes of the chain of `base`.
    fn chain_len(&self, base: Base) -> usize {
        let chain = self
            .chains
            .get(&base.at.addr)
            .and_then(|v| v.iter().find(|c| c.base == base));
        chain.map_or(0, |c| c.bytes)
    }

    pub fn height(&self) -> u8 {
        self.height
    }

    /// The number of the latest checkpoint.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The caller's bytes of the latest checkpoint.
    pub fn meta(&self) -> &[u8] {
        &self.meta
    }

    /// Pages of the device that are free.
    pub fn free_pages(&self) -> u64 {
        self.alloc.free()
    }

    /// The cache limit that applies now.
    pub fn cache_pages(&self) -> usize {
        if self.checks.get() == 0 {
            self.cache_pages
        } else {
            usize::MAX
        }
    }

    pub fn page_size(&self) -> usize {
        self.psz
    }

    /// The device block where the page at `addr` starts.
    pub fn block_of(&self, addr: u64) -> u64 {
        addr * self.bpp
    }

    /// Addresses of the pages in memory.
    #[cfg(test)]
    pub fn loaded_addrs(&self) -> Vec<u64> {
        self.map.keys().copied().collect()
    }

    /// Addresses of the leaves in memory.
    #[cfg(test)]
    pub fn loaded_leaves(&self) -> Vec<u64> {
        let leaf = |&(_, &f): &(&u64, &u32)| page::is_leaf(self.buf(f));
        self.map.iter().filter(leaf).map(|(&a, _)| a).collect()
    }

    /// The root page, to damage it: for tests of [`Core::check`].
    #[cfg(test)]
    pub fn root_page_mut(&mut self) -> &mut [u8] {
        let Ok(f) = self.resident(self.root, self.height - 1) else {
            panic!("the root is not in memory");
        };
        self.buf_mut(f)
    }

    #[cfg(test)]
    pub fn root_addr(&self) -> u64 {
        self.root.addr
    }

    /// Let the next checkpoint write every dirty page whole.
    #[cfg(test)]
    pub fn write_whole(&mut self) {
        self.frames.iter_mut().flatten().for_each(|f| f.whole |= f.dirty);
    }

    /// The clean pages in memory at `level`, in key order: the frame, what the parent names, and the first key.
    #[cfg(test)]
    pub fn clean_pages(&self, level: u8) -> Vec<(u32, ChildRef, Vec<u8>)> {
        let page = |(i, f): (usize, &Option<Frame<D::Buf>>)| {
            let f = f.as_ref()?;
            let p = f.buf.as_ref()?.as_ref();
            let clean = page::level(p) == level && !f.dirty;
            clean.then(|| {
                (
                    i as u32,
                    f.base.expect("a clean page has a base").at,
                    page::key(p, 0).into_owned(),
                )
            })
        };
        let mut pages: Vec<_> = self.frames.iter().enumerate().filter_map(page).collect();
        pages.sort_by(|a, b| a.2.cmp(&b.2));
        pages
    }

    /// The frame of the page at `addr`, which must be in memory.
    #[cfg(test)]
    pub fn frame_at(&self, addr: u64) -> u32 {
        self.map[&addr]
    }

    /// The page in frame `f`, to damage it.
    #[cfg(test)]
    pub fn page_mut(&mut self, f: u32) -> &mut [u8] {
        self.buf_mut(f)
    }

    /// Give the root, which must be in memory, an entry of a delta chain, as a wrong delta page would: for the test
    /// of [`Core::install`].
    #[cfg(test)]
    pub fn chain_on_root(&mut self, changes: Vec<u8>) {
        let checkpoint = page::lsn(self.root_page_mut());
        self.chain_on(self.root, checkpoint, changes);
    }

    /// Give the version `at` that `checkpoint` wrote an entry of a delta chain.
    #[cfg(test)]
    pub fn chain_on(&mut self, at: ChildRef, checkpoint: u64, changes: Vec<u8>) {
        self.chain_add(Base { at, checkpoint }, changes, 0);
    }

    /// The pages of the latest whole bitmap, and of the change lists written since.
    #[cfg(test)]
    pub fn bitmap_pages(&self) -> (Vec<u64>, Vec<u64>) {
        (self.chain.clone(), self.changes.clone())
    }

    /// The delta pages, and the pages of their directory.
    #[cfg(test)]
    pub fn delta_pages(&self) -> (Vec<u64>, Vec<u64>) {
        (self.dpages.keys().copied().collect(), self.dir.clone())
    }

    #[cfg(test)]
    pub fn pages_in_memory(&self) -> usize {
        self.map.len()
    }

    // ------------------------------------------------------------ frames

    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::live(self, f) ensures proof::frame_post(self, f, r)))]
    fn frame(&self, f: u32) -> &Frame<D::Buf> {
        self.frames[f as usize].as_ref().expect("a live frame")
    }

    fn frame_mut(&mut self, f: u32) -> &mut Frame<D::Buf> {
        self.frames[f as usize].as_mut().expect("a live frame")
    }

    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::in_memory(self, f)))]
    fn buf(&self, f: u32) -> &[u8] {
        self.frame(f).buf.as_ref().expect("the page is in memory").as_ref()
    }

    fn buf_mut(&mut self, f: u32) -> &mut [u8] {
        self.frame_mut(f).buf.as_mut().expect("the page is in memory").as_mut()
    }

    /// How a parent names the dirty page in frame `f`. The checksum is filled in when the page is written.
    fn child_ref(&self, f: u32) -> ChildRef {
        ChildRef {
            addr: self.frame(f).addr,
            crc: 0,
        }
    }

    fn alloc_addr(&mut self) -> u64 {
        self.alloc.alloc().expect("space was reserved before the change")
    }

    fn add_frame(&mut self, frame: Frame<D::Buf>) -> u32 {
        let addr = frame.addr;
        let f = match self.free_frames.pop() {
            Some(f) => {
                self.frames[f as usize] = Some(frame);
                f
            }
            None => {
                self.frames.push(Some(frame));
                (self.frames.len() - 1) as u32
            }
        };
        self.map.insert(addr, f);
        self.dirty += usize::from(self.frame(f).dirty);
        f
    }

    /// Set the dirty mark of frame `f`, keeping the count of dirty pages right.
    fn set_dirty(&mut self, f: u32, dirty: bool) {
        let was = std::mem::replace(&mut self.frame_mut(f).dirty, dirty);
        self.dirty = self.dirty + usize::from(dirty) - usize::from(was);
    }

    /// A new empty page in memory, dirty, at a fresh address.
    fn new_page(&mut self, kind: u8, level: u8) -> u32 {
        self.shape += 1;
        let mut buf = self.dev.alloc(self.psz);
        page::init(buf.as_mut(), kind, level);
        let addr = self.alloc_addr();
        self.add_frame(Frame {
            buf: Some(buf),
            addr,
            dirty: true,
            generation: self.generation,
            referenced: Cell::new(true),
            installed: None,
            base: None,
            whole: false,
            log: Vec::new(),
            draft: None,
        })
    }

    /// Remove the page in frame `f` from the tree.
    fn drop_page(&mut self, f: u32) {
        self.shape += 1;
        let frozen = self.is_frozen(f);
        let frame = self.frames[f as usize].take().expect("a live frame");
        self.map.remove(&frame.addr);
        self.free_frames.push(f);
        self.dirty -= usize::from(frame.dirty);
        if frozen {
            // the running checkpoint still writes it: it keeps the image, and the next checkpoint frees the page
            let ck = self.ckpt.as_mut().expect("a checkpoint is running");
            ck.images.insert(frame.addr, frame.buf.expect("the page is in memory"));
            self.retired.insert(frame.addr);
        } else if frame.dirty {
            // it got this address after the latest freeze and was never written there
            self.alloc.clear(frame.addr);
        } else {
            self.retired.insert(frame.addr);
        }
    }

    /// Forget a clean page; it stays on the device.
    pub fn evict(&mut self, f: u32) {
        let frame = self.frames[f as usize].take().expect("a live frame");
        debug_assert!(!frame.dirty);
        debug_assert_eq!(self.map.get(&frame.addr), Some(&f), "one frame per address");
        self.map.remove(&frame.addr);
        self.free_frames.push(f);
    }

    /// The frame of the page `child` names, if it is in memory and its buffer is not out for a write.
    fn resident(&self, child: ChildRef, level: u8) -> Try<u32> {
        match self.map.get(&child.addr) {
            Some(&f) if self.frame(f).buf.is_some() => {
                self.is_named(f, child, level)?;
                self.frame(f).referenced.set(true);
                Ok(f)
            }
            _ => {
                self.is_in_use(child)?;
                Err(Stop::Want(Want {
                    child,
                    level,
                    scan: false,
                }))
            }
        }
    }

    /// Check that the page `child` names, which is not usable now, is one to wait for. Within a step the tree and the
    /// pages in use agree, so a parent that names an address with no page of the tree is damaged. A read would not
    /// help: [`Core::install`] keeps such a page out, and the step would want it again without end.
    fn is_in_use(&self, child: ChildRef) -> Result<()> {
        let addr = child.addr;
        if self.no_tree_page(addr) {
            return Err(Error::Corrupt(format!(
                "page {addr}: a parent names it, but it is no page of the tree"
            )));
        }
        Ok(())
    }

    /// Check the page in frame `f` against what its parent says about it. [`Core::install`] checked it against the
    /// parent that asked for it; a damaged page can name the same address, at another level or as another version.
    fn is_named(&self, f: u32, child: ChildRef, level: u8) -> Result<()> {
        let frame = self.frame(f);
        // a dirty page has no checksum yet
        let other = !frame.dirty && frame.base.is_none_or(|base| base.at.crc != child.crc);
        if other || page::level(self.buf(f)) != level {
            let addr = child.addr;
            return Err(Error::Corrupt(format!(
                "page {addr}: in memory, but not the page its parent names"
            )));
        }
        Ok(())
    }

    /// Like [`Core::resident`] for a leaf a scan reads: the use is not noted, so a long scan does not push out the
    /// pages of point reads.
    fn resident_for_scan(&self, child: ChildRef) -> Try<u32> {
        match self.map.get(&child.addr) {
            Some(&f) if self.frame(f).buf.is_some() => {
                self.is_named(f, child, 0)?;
                Ok(f)
            }
            _ => {
                self.is_in_use(child)?;
                Err(Stop::Want(Want {
                    child,
                    level: 0,
                    scan: true,
                }))
            }
        }
    }

    /// True from the freeze of a checkpoint until its root slot is durable.
    pub fn checkpoint_began(&self) -> bool {
        self.ckpt.is_some()
    }

    /// Where the page at `addr` is right now.
    pub fn state_of(&self, addr: u64) -> PageState {
        match self.map.get(&addr) {
            None => PageState::Absent,
            Some(&f) if self.frame(f).buf.is_some() => PageState::Ready,
            Some(_) => PageState::Busy,
        }
    }

    /// True if no page of the tree is at `addr`. The tree gave it up: the address is free, or it will be when the
    /// running checkpoint or the next one is durable. Or the store uses it for itself: a root slot, a delta page, or a
    /// page of the bitmap, of the change lists or of the delta directory. All but the slots get their address before
    /// they are written, and until then the device still holds what was there before: maybe an old page of the tree.
    fn no_tree_page(&self, addr: u64) -> bool {
        !self.alloc.is_set(addr)
            || self.retired.contains(&addr)
            || self.ckpt.as_ref().is_some_and(|ck| ck.retired.contains(&addr))
            || !meta::in_tree(addr, self.pages)
            || self.dpages.contains_key(&addr)
            || self.own.contains(&addr)
    }

    /// Take a page read from the device into memory, after checking it against what its parent says about it.
    pub fn install(&mut self, want: Want, mut buf: D::Buf) -> Result<()> {
        let addr = want.child.addr;
        if self.map.contains_key(&addr) {
            return Ok(());
        }
        // The read may have started before the tree gave this page up (a range delete, or a change that moved it):
        // what arrives is then a version nothing names any more. It must not enter memory under an address that a
        // page of the tree may come back to, or that the store has taken for itself since. The caller runs its step
        // again and asks for what it needs now.
        if self.no_tree_page(addr) {
            return Ok(());
        }
        let p = buf.as_ref();
        let bad = |why: &str| Error::Corrupt(format!("page {addr}: {why}"));
        let checkpoint = page::arrives(p, self.psz, want.child, want.level).map_err(bad)?;
        let base = Base {
            at: want.child,
            checkpoint,
        };
        // the leaf is this version plus the entries written for exactly this version
        if let Some(chain) = self.chains.get(&addr).and_then(|v| v.iter().find(|c| c.base == base)) {
            // the entries are leaf entries: on an interior page they would be written over child references
            if want.level != 0 {
                return Err(bad("a delta chain names a page that is not a leaf"));
            }
            for (changes, _) in &chain.entries {
                delta::apply(buf.as_mut(), changes).map_err(bad)?;
            }
        }
        self.installs += 1;
        self.make_room();
        self.add_frame(Frame {
            buf: Some(buf),
            addr,
            dirty: false,
            generation: 0,
            // a page a scan brought in is not marked as used: it leaves before the pages of point reads
            referenced: Cell::new(!want.scan),
            installed: Some(self.installs),
            base: Some(base),
            whole: false,
            log: Vec::new(),
            draft: None,
        });
        Ok(())
    }

    /// Evict pages until there is room for one more, as far as pages can leave.
    pub fn make_room(&mut self) {
        while self.map.len() >= self.cache_pages() && self.evict_one() {}
    }

    /// CLOCK: go round the frames; a page that was used since the hand last passed gets another round, the first one
    /// that was not is evicted. A page cannot leave while it is dirty, while its buffer is out, or shortly after it
    /// came in (the task that asked for it has not used it yet). `false`: no page can leave now.
    fn evict_one(&mut self) -> bool {
        let n = self.frames.len();
        let fresh = (self.cache_pages / 2) as u64;
        for _ in 0..2 * n {
            let f = self.hand;
            self.hand = (self.hand + 1) % n;
            let Some(frame) = &self.frames[f] else {
                continue;
            };
            let just_came = frame.installed.is_some_and(|at| self.installs - at < fresh);
            if frame.dirty || frame.buf.is_none() || just_came {
                continue;
            }
            if !frame.referenced.replace(false) {
                self.evict(f as u32);
                self.evictions += 1;
                return true;
            }
        }
        false
    }

    /// Number of dirty pages in memory.
    pub fn dirty_pages(&self) -> usize {
        debug_assert_eq!(self.dirty, self.frames.iter().flatten().filter(|f| f.dirty).count());
        self.dirty
    }

    #[cfg(test)]
    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Forget every clean page, so that the next use loads it again.
    #[cfg(test)]
    pub fn evict_clean(&mut self) {
        for f in 0..self.frames.len() as u32 {
            if self.frames[f as usize].as_ref().is_some_and(|fr| !fr.dirty) {
                self.evict(f);
            }
        }
    }

    // ------------------------------------------------------------ descent

    /// The frame of the leaf that holds `key`.
    fn find_leaf(&self, key: &[u8]) -> Try<u32> {
        let mut f = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.buf(f);
            f = self.resident(page::child(p, page::route(p, key)), level - 1)?;
        }
        Ok(f)
    }

    /// Like [`Core::find_leaf`], and remember the way in `self.path`.
    fn locate(&mut self, key: &[u8]) -> Try<u32> {
        self.path.clear();
        let mut f = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.buf(f);
            let index = page::route(p, key);
            let child = page::child(p, index);
            self.path.push(Hop { frame: f, index });
            f = self.resident(child, level - 1)?;
        }
        Ok(f)
    }

    /// Like [`Core::locate`], and check that each page on the way lies in the range its parent gives it. A wrong
    /// interior page can name a good page in the wrong place, and no check of that page alone finds this. A split
    /// there would link a separator that the parent has already, or one out of order.
    fn locate_in_range(&mut self, key: &[u8]) -> Try<u32> {
        let leaf = self.locate(key)?;
        self.check_range(leaf)?;
        Ok(leaf)
    }

    /// Check that `leaf`, which `self.path` leads to, and each page on the way lie in the range their parent gives
    /// them.
    fn check_range(&self, leaf: u32) -> Result<()> {
        let mut range = Range::default();
        for &Hop { frame, index } in &self.path {
            range = self.narrow(range, frame, index)?;
        }
        self.check_leaf(range, leaf)
    }

    /// Check that each page on the way to `key` lies in the range its parent gives it. Not a part of
    /// [`Core::find_leaf`], because few reads need it.
    fn check_way(&self, key: &[u8]) -> Try<()> {
        let mut range = Range::default();
        let mut f = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.buf(f);
            let index = page::route(p, key);
            range = self.narrow(range, f, index)?;
            f = self.resident(page::child(p, index), level - 1)?;
        }
        Ok(self.check_leaf(range, f)?)
    }

    /// The range that entry `index` of the interior page in frame `f` gives its child. An error if that page is not
    /// in `range`, its own.
    fn narrow<'a>(&'a self, range: Range<'a>, f: u32, index: usize) -> Result<Range<'a>> {
        let Range { mut low, mut high } = range;
        let p = self.buf(f);
        let n = page::nslots(p);
        // entry 0 also takes the keys below its own key, so its separator may lie below the range
        if n > 1
            && (low.is_some_and(|low| page::suffix(p, 1) <= low)
                || high.is_some_and(|high| page::suffix(p, n - 1) >= high))
        {
            return Err(self.out_of_range(f));
        }
        if index > 0 {
            low = Some(page::suffix(p, index));
        }
        if index + 1 < n {
            high = Some(page::suffix(p, index + 1));
        }
        Ok(Range { low, high })
    }

    /// Check that the keys of the leaf in frame `f` lie in `range`.
    fn check_leaf(&self, Range { low, high }: Range<'_>, f: u32) -> Result<()> {
        let p = self.buf(f);
        let n = page::nslots(p);
        // an empty leaf would be in every range, so two parents could name it
        if (n == 0 && self.height > 1)
            || low.is_some_and(|low| !matches!(page::search(p, low), Ok(0) | Err(0)))
            || high.is_some_and(|high| page::search(p, high) != Err(n))
        {
            return Err(self.out_of_range(f));
        }
        Ok(())
    }

    fn out_of_range(&self, f: u32) -> Error {
        Error::Corrupt(format!(
            "page {}: not in the range its parent gives it",
            self.frame(f).addr
        ))
    }

    /// Make every page on the path, and `leaf`, changeable, root first. See [`Core::touch`].
    fn touch_path(&mut self, leaf: u32) {
        let mut parent: Option<(u32, usize)> = None;
        for i in 0..=self.path.len() {
            let f = self.path.get(i).map_or(leaf, |hop| hop.frame);
            self.touch(f, parent);
            parent = self.path.get(i).map(|hop| (hop.frame, hop.index));
        }
    }

    /// Make the page in frame `f` changeable. `parent`: where it is named (`None`: by the root), already changeable.
    ///
    /// * A page that is dirty since the latest freeze is changeable as it is.
    /// * A clean page is on the device at its address. It moves to a new address, so the image on the device stays
    ///   valid.
    /// * A dirty page of the running checkpoint will be written at its address as it was at the freeze. A copy is set
    ///   aside for the checkpoint, and the page moves to a new address too. This is the copy-before-write.
    ///
    /// The old address stays in use until the next checkpoint is durable.
    fn touch(&mut self, f: u32, parent: Option<(u32, usize)>) {
        let frozen = self.is_frozen(f);
        if self.frame(f).dirty && !frozen {
            return;
        }
        let old = self.frame(f).addr;
        if frozen {
            let mut copy = self.dev.alloc(self.psz);
            copy.as_mut().copy_from_slice(self.buf(f));
            self.ckpt
                .as_mut()
                .expect("a checkpoint is running")
                .images
                .insert(old, copy);
            // the copy is written at the old address; the page in memory no longer builds on a version on the device
            let frame = self.frame_mut(f);
            (frame.base, frame.whole) = (None, false);
            frame.log.clear();
            frame.draft = None;
        }
        let new = self.alloc_addr();
        let generation = self.generation;
        self.set_dirty(f, true);
        let frame = self.frame_mut(f);
        (frame.addr, frame.generation) = (new, generation);
        self.map.remove(&old);
        self.map.insert(new, f);
        self.retired.insert(old);
        let named = self.child_ref(f);
        match parent {
            None => self.root = named,
            Some((pf, index)) => page::set_child(self.buf_mut(pf), index, named),
        }
    }

    // ------------------------------------------------------------ reads

    /// Where the entry of `key` is. `None`: there is no such key.
    pub fn find(&self, key: &[u8]) -> Try<Option<Pos>> {
        let frame = self.find_leaf(key)?;
        match page::search(self.buf(frame), key) {
            Ok(index) => Ok(Some(Pos { frame, index })),
            // a key between two keys of the leaf belongs to that leaf
            Err(i) if i > 0 && i < page::nslots(self.buf(frame)) => Ok(None),
            // at its end, the leaf can be one of another place, which a damaged page names here
            Err(_) => self.check_way(key).map(|()| None),
        }
    }

    /// The key at `pos`, written to `out`: its leaf may store the first bytes of its keys only once.
    pub fn key_into(&self, pos: Pos, out: &mut Vec<u8>) {
        page::key_into(self.buf(pos.frame), pos.index, out);
    }

    /// The value at `pos`, in place.
    pub fn value(&self, pos: Pos) -> &[u8] {
        page::value(self.buf(pos.frame), pos.index)
    }

    // ------------------------------------------------------------ writes

    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::entry_pre(self.psz, key, val) ensures proof::entry_post(self.psz, key, val, r)))]
    fn check_entry(&self, key: &[u8], val: &[u8]) -> Result<()> {
        let max = page::max_key(self.psz);
        if key.len() > max {
            return Err(Error::KeyTooLong { len: key.len(), max });
        }
        let (len, max) = (key.len() + val.len(), page::max_entry(self.psz));
        if len > max {
            return Err(Error::EntryTooLarge { len, max });
        }
        Ok(())
    }

    /// Apply the operations of a batch in order, all or nothing.
    ///
    /// Two phases. *Prepare* checks every operation, that there is space, and that every page on the way to every key
    /// is in memory and in its place; if anything is wrong or missing, nothing has changed. *Apply* then makes all
    /// the changes in one step and cannot fail.
    ///
    /// `damaged`: pages that an earlier try of this batch asked for and that are damaged on the device. A range delete
    /// does not ask again for one that two entries name.
    pub fn apply(&mut self, ops: Ops<'_>, damaged: &[ChildRef]) -> Try<()> {
        let inside = |ranges: &[(&[u8], &[u8])], key: &[u8]| ranges.iter().any(|&(a, b)| a <= key && key < b);
        let mut count = 0u64;
        // the range deletes of the batch, in order
        let mut ranges: Vec<(&[u8], &[u8])> = Vec::new();
        for op in ops.clone() {
            match op {
                Op::Put { key, val } => {
                    self.check_entry(key, val)?;
                    if inside(&ranges, key) {
                        return Err(Error::BadBatch("a put lies inside an earlier range delete of the batch").into());
                    }
                }
                Op::Del { key } => self.check_entry(key, &[])?,
                Op::DelRange { start, end } => {
                    self.check_entry(start, &[])?;
                    self.check_entry(end, &[])?;
                    if start < end {
                        if ranges.iter().any(|&(a, b)| start < b && a < end) {
                            return Err(Error::BadBatch("range deletes of one batch overlap").into());
                        }
                        ranges.push((start, end));
                        // it changes two paths
                        count += 1;
                    }
                }
            }
            count += 1;
        }
        // an operation dirties at most one page per level, and splits at most one page per level plus the root
        if self.alloc.free() < count * (2 * u64::from(self.height) + 1) + self.ckpt_reserve() {
            return Err(Error::NoSpace.into());
        }
        // The way to each key is remembered. The apply phase uses it again as long as the shape of the tree is the
        // one it was found in, which saves the second descent of every operation up to the first split.
        let mut plan = std::mem::take(&mut self.plan);
        let mut plan_leaf = std::mem::take(&mut self.plan_leaf);
        plan.clear();
        plan_leaf.clear();
        let hops = usize::from(self.height) - 1;
        let mut note = |core: &mut Self, key: &[u8]| -> Try<()> {
            let found = core.locate_in_range(key);
            if let Ok(leaf) = found {
                plan.extend_from_slice(&core.path);
                plan_leaf.push(leaf);
            }
            found.map(drop)
        };
        let mut prepared = Ok(());
        let mut done = 0;
        for op in ops.clone() {
            let r = match op {
                Op::Put { key, .. } => note(self, key),
                // a key inside an earlier range delete is gone by then: nothing to find
                Op::Del { key } if inside(&ranges[..done], key) => Ok(()),
                Op::Del { key } => note(self, key),
                Op::DelRange { start, end } if start < end => {
                    done += 1;
                    self.prepare_del_range(start, end, damaged)
                }
                Op::DelRange { .. } => Ok(()),
            };
            if r.is_err() {
                prepared = r;
                break;
            }
        }
        let shape = self.shape;
        let planned = |core: &mut Self, n: usize, key: &[u8]| -> u32 {
            if core.shape != shape {
                return core.locate(key).expect("prepared");
            }
            core.path.clear();
            core.path.extend_from_slice(&plan[n * hops..(n + 1) * hops]);
            plan_leaf[n]
        };
        if let Err(want) = prepared {
            (self.plan, self.plan_leaf) = (plan, plan_leaf);
            return Err(want);
        }
        // Prepared. From here on, up to `finish`, no page can be missing. Applying only splits pages that are in memory into pages
        // that are in memory. A range delete unlinks subtrees, but only keys inside its range were routed there, and
        // no later operation of the batch uses such a key. Empty pages are unlinked only in `finish`. So no key is
        // routed to a page that was not prepared.
        let (mut done, mut n) = (0, 0);
        let waiting = self.dead.len();
        for op in ops {
            match op {
                Op::Put { key, val } => {
                    let leaf = planned(self, n, key);
                    n += 1;
                    self.touch_path(leaf);
                    self.put_in(leaf, key, val);
                }
                Op::Del { key } if inside(&ranges[..done], key) => {}
                Op::Del { key } => {
                    let leaf = planned(self, n, key);
                    n += 1;
                    if page::search(self.buf(leaf), key).is_ok() {
                        self.touch_path(leaf);
                        self.del_in(leaf, key);
                    }
                }
                Op::DelRange { start, end } if start < end => {
                    self.del_range(start, end);
                    done += 1;
                }
                Op::DelRange { .. } => {}
            }
        }
        (self.plan, self.plan_leaf) = (plan, plan_leaf);
        // Free what can be freed without reading. Before `finish`: the way to a dead key still ends at a page on the edge
        // of the range, and not at an entry before it, which can be damaged and name the dead page. So a page that
        // waits does not hold up the others. What earlier batches left waits for `Tree::reap`: to look at all of it in
        // each batch would be slow.
        let new = self.dead.split_off(waiting);
        self.reap_all(new, true);
        self.finish();
        Ok(())
    }

    // ------------------------------------------------------------ range delete

    /// Check the two paths to `a` and `b`, and that each page [`Core::del_range_in`] must look into is in memory.
    fn prepare_del_range(&mut self, a: &[u8], b: &[u8], damaged: &[ChildRef]) -> Try<()> {
        self.locate_in_range(a)?;
        let low = self.path.clone();
        self.locate_in_range(b)?;
        for (depth, (l, h)) in low.iter().zip(&self.path).enumerate() {
            let level = self.height - 1 - depth as u8;
            if l.frame == h.frame {
                self.want_shared(l.frame, level, l.index + 1..h.index, damaged)?;
            } else {
                let n = page::nslots(self.buf(l.frame));
                self.want_shared(l.frame, level, l.index + 1..n, damaged)?;
                self.want_shared(h.frame, level, 0..h.index, damaged)?;
            }
        }
        Ok(())
    }

    /// Ask for the pages that both an entry in `gone` and another one of the interior page in frame `f` name. One of
    /// the two entries is damaged, and only the keys of the page tell which. A sound tree has no such page.
    fn want_shared(&self, f: u32, level: u8, gone: std::ops::Range<usize>, damaged: &[ChildRef]) -> Try<()> {
        let p = self.buf(f);
        if gone.is_empty() {
            return Ok(());
        }
        let stay = (0..page::nslots(p))
            .filter(|c| !gone.contains(c))
            .map(|c| page::child(p, c));
        let kept: AddrSet = stay.clone().map(|c| c.addr).collect();
        for child in gone
            .clone()
            .map(|c| page::child(p, c))
            .filter(|c| kept.contains(&c.addr))
        {
            // Not in memory, and the two entries name different versions: no read can take the page on the device for
            // both, so the damage is found without a look at it. A read through the damaged entry would be an error.
            if self.state_of(child.addr) == PageState::Absent && !stay.clone().any(|c| c == child) {
                continue;
            }
            // Damaged on the device: a read through the entry that stays is an error too. The batch must not fail for
            // it: with the page in memory it passes, and a replay may not have it there.
            // Any other error: the page is not the one this entry names, so it stays.
            if let Err(Stop::Want(want)) = self.telling_page(child, level - 1)
                && !damaged.contains(&want.child)
            {
                return Err(want.into());
            }
        }
        Ok(())
    }

    /// The first page with a key that tells where the page `child` names belongs: that page, or one below it. The only
    /// separator of an interior page may lie outside its range, and no check finds that: with it, a page on the way to a
    /// key of the batch could be given up.
    fn telling_page(&self, mut child: ChildRef, mut level: u8) -> Try<u32> {
        loop {
            let f = self.resident(child, level)?;
            let p = self.buf(f);
            if level == 0 || page::nslots(p) != 1 {
                return Ok(f);
            }
            (child, level) = (page::child(p, 0), level - 1);
        }
    }

    /// The entry that the keys of the page `child` names lead to from the root, and the frame of its page. `None`: the
    /// way there is not in memory or damaged, or no key of the page can tell.
    fn own_entry(&self, child: ChildRef, level: u8) -> Option<(u32, usize)> {
        let of = self.telling_page(child, level).ok()?;
        let p = self.buf(of);
        // the last key: the first one of an interior page may lie below its range
        let key = match page::nslots(p) {
            // the newest note: after an older one, a split may have moved that key to another leaf
            0 => Cow::Borrowed(self.emptied.iter().rfind(|e| e.1 == of)?.0.as_slice()),
            n => page::key(p, n - 1),
        };
        self.parent_of((self.root, self.height - 1), &key, level).ok()?
    }

    /// Remove every key from `a` to `b` (excluded). Only the two paths to `a` and `b` are used: a subtree that lies
    /// wholly between them is unlinked without being read.
    fn del_range(&mut self, a: &[u8], b: &[u8]) {
        // it removes entries of interior pages without dropping a page that is in memory
        self.shape += 1;
        let leaf = self.locate(a).expect("prepared");
        self.touch_path(leaf);
        let leaf = self.locate(b).expect("prepared");
        self.touch_path(leaf);
        let root = self.map[&self.root.addr];
        self.del_range_in(root, &Arc::new((a.to_vec(), b.to_vec())), true, true);
    }

    /// Remove the keys of the range, `a` to `b`, from the subtree in frame `f`. `low`: the page is on the way to `a`, so
    /// it may hold keys below the range; otherwise all its keys are at or above `a`. `high`: the same for `b` and the
    /// keys at or above the range.
    fn del_range_in(&mut self, f: u32, range: &Arc<(Vec<u8>, Vec<u8>)>, low: bool, high: bool) {
        let (a, b) = (range.0.as_slice(), range.1.as_slice());
        let p = self.buf(f);
        let n = page::nslots(p);
        if page::is_leaf(p) {
            let from = if low {
                page::search(p, a).unwrap_or_else(|i| i)
            } else {
                0
            };
            let to = if high {
                page::search(p, b).unwrap_or_else(|i| i)
            } else {
                n
            };
            for i in (from..to).rev() {
                page::remove(self.buf_mut(f), i);
            }
            if to > from {
                self.frame_mut(f).whole = true;
            }
            if to > from && page::nslots(self.buf(f)) == 0 && self.height > 1 {
                // `finish` finds this leaf again on the way to `a` or to `b`
                self.emptied.push((if low { a.to_vec() } else { b.to_vec() }, f));
            } else if to > from && self.height > 1 {
                self.thinned.push(if low { a.to_vec() } else { b.to_vec() });
            }
            return;
        }
        let level = page::level(p);
        // the edge children: the one on the way to `a` and the one on the way to `b`. Every child between them, and
        // every child on a side without an edge, lies wholly inside the range.
        let (i, j) = (low.then(|| page::route(p, a)), high.then(|| page::route(p, b)));
        let (first, last) = (i.map_or(0, |i| i + 1), j.unwrap_or(n));
        if first < last {
            let kept: AddrSet = (0..first).chain(last..n).map(|c| page::child(p, c).addr).collect();
            self.frame_mut(f).whole = true;
            for c in (first..last).rev() {
                let child = page::child(self.buf(f), c);
                if !kept.contains(&child.addr) {
                    self.dead.push(Dead {
                        child,
                        level: level - 1,
                        range: range.clone(),
                    });
                } else if let Ok(of) = self.resident(child, level - 1)
                    && self.own_entry(child, level - 1) == Some((f, c))
                {
                    // A damaged entry that stays names it too, and must not keep it: its range can grow over the page
                    // when the leaves beside the range get empty, and no read would find the damage then.
                    let children = self.give_up(of, range);
                    self.dead.extend(children);
                    // the batch can use the frame again
                    self.emptied.retain(|e| e.1 != of);
                }
                // else this entry is a damaged one: the page belongs to another entry, maybe of another parent
                page::remove(self.buf_mut(f), c);
            }
        }
        if let Some(i) = i {
            let left = self.map[&page::child(self.buf(f), i).addr];
            self.del_range_in(left, range, true, j == Some(i));
        }
        if let Some(j) = j
            && i != Some(j)
        {
            // after the removal it is the first child that was not removed
            let right = self.map[&page::child(self.buf(f), first).addr];
            self.del_range_in(right, range, false, true);
        }
    }

    /// Drop the page in frame `f`, which died in the delete of `range`. Returns its children: they are dead too.
    fn give_up(&mut self, f: u32, range: &Arc<(Vec<u8>, Vec<u8>)>) -> Vec<Dead> {
        let p = self.buf(f);
        let level = page::level(p);
        let n = if level > 0 { page::nslots(p) } else { 0 };
        let dead = |i| Dead {
            child: page::child(p, i),
            level: level - 1,
            range: range.clone(),
        };
        let children = (0..n).map(dead).collect();
        self.drop_page(f);
        children
    }

    /// Go through the dead subtrees and give up their pages. A leaf that is not in memory is given up by its address
    /// alone, unread. An interior page must be in memory to name its children, and so must the way to a page that may
    /// be of the living tree: `Some(want)` asks for the first one that is not, and the rest waits.
    pub fn reap(&mut self) -> Option<Want> {
        let dead = std::mem::take(&mut self.dead);
        self.reap_all(dead, false)
    }

    /// [`Core::reap`] for the subtrees `dead`. What is left of them goes back into the list. `past`: go on past a page
    /// that waits, else stop there.
    fn reap_all(&mut self, mut dead: Vec<Dead>, past: bool) -> Option<Want> {
        let (mut waits, mut first) = (Vec::new(), None);
        while (past || first.is_none())
            && let Some(Dead { child, level, range }) = dead.pop()
        {
            match self.map.get(&child.addr) {
                Some(&f) if self.frame(f).buf.is_some() => {
                    // A page of another level is not the one the dead parent named: it is a page of the tree, and
                    // it stays. The checksum is not compared: a leaf that was dirty when it died may have been
                    // written since, and nothing brings the dead reference to a leaf up to date.
                    if page::level(self.buf(f)) != level {
                        continue;
                    }
                    let p = self.buf(f);
                    let n = page::nslots(p);
                    // A page of the tree with a key in the range is on the way to one of its ends, or got the key later:
                    // it is dirty until the next freeze, and that waits for the dead pages. So a clean page with such a
                    // key is the one that died, also if the tree names it: then a damaged entry does. The last key
                    // tells, as the first one of an interior page may lie below its range. So its only one does not.
                    let died = !self.frame(f).dirty
                        && child.addr != self.root.addr
                        && n > usize::from(level > 0)
                        && (range.0.as_slice() < &*page::key(p, n - 1) && &*page::key(p, n - 1) < range.1.as_slice());
                    // a leaf that this batch emptied is still in the tree: the last key it lost leads to it
                    let key = match n {
                        0 => self.emptied.iter().rfind(|e| e.1 == f).map(|e| e.0.as_slice().into()),
                        _ => None,
                    };
                    let key = key.unwrap_or_else(|| first_key(p));
                    // nor is a page that the tree still names: a damaged page named it a second time
                    let live = if died {
                        Ok(false)
                    } else {
                        self.is_live(child.addr, level, &key)
                    };
                    match live {
                        Ok(true) => continue,
                        Err(Stop::Want(way)) if !self.unreadable.contains(&way.child.addr) => {
                            waits.push(Dead { child, level, range });
                            first.get_or_insert(way);
                            continue;
                        }
                        // on a damaged way it cannot be reached either
                        Ok(false) | Err(_) => {}
                    }
                    dead.extend(self.give_up(f, &range));
                }
                // a damaged page named it: there is nothing to give up
                None if child.addr == self.root.addr || self.no_tree_page(child.addr) => {}
                None if level == 0 => drop(self.retired.insert(child.addr)),
                _ => {
                    waits.push(Dead { child, level, range });
                    first.get_or_insert(Want {
                        child,
                        level,
                        scan: false,
                    });
                }
            }
        }
        // in the order they had
        dead.extend(waits.into_iter().rev());
        if self.dead.is_empty() {
            // always so in `reap`, which comes here for each page it reads: copy nothing
            self.dead = dead;
        } else {
            self.dead.append(&mut dead);
        }
        if self.dead.is_empty() {
            self.unreadable.clear();
        }
        first
    }

    /// True if a range delete left subtrees that [`Core::reap`] has not given up yet.
    pub fn has_dead(&self) -> bool {
        !self.dead.is_empty()
    }

    /// The dead page `addr` cannot be read, or is not the page the dead entry names. It stays in use, with what lies
    /// below it: a leak that only a repair can undo. Its address is not given up, because a damaged entry can name a
    /// live page.
    pub fn forget_dead(&mut self, addr: u64) {
        if let Some(i) = self.dead.iter().position(|dead| dead.child.addr == addr) {
            self.dead.swap_remove(i);
            self.leaked += 1;
        }
    }

    /// The page `want` names, which [`Core::reap`] asked for, could not be read. Returns `true` if it is a page of the
    /// living tree, on the way to a page that may be dead: then `reap` goes on without it.
    pub fn is_way_lost(&mut self, want: Want) -> bool {
        let lost = !self.dead.iter().any(|d| (d.child, d.level) == (want.child, want.level));
        if lost {
            self.unreadable.insert(want.child.addr);
        }
        lost
    }

    /// Dead subtrees that could not be read.
    #[cfg(test)]
    pub fn leaked(&self) -> u64 {
        self.leaked
    }

    fn put_in(&mut self, leaf: u32, key: &[u8], val: &[u8]) {
        let p = self.buf_mut(leaf);
        let at = match page::search(p, key) {
            Ok(i) if page::set_value(p, i, val) => {
                self.log_key(leaf, key);
                return;
            }
            Ok(i) => {
                page::remove(p, i);
                i
            }
            Err(i) => i,
        };
        if page::insert_leaf(p, at, key, val) {
            self.log_key(leaf, key);
            return;
        }
        let at = page::split_point(self.buf(leaf), key);
        let right = self.split_page(leaf, at);
        // The key lies between the two pages if the split was at its place. Then it may go to either, and it goes to
        // the one with more room: the right one becomes its page, and the separator is the key itself. The room is
        // counted for this key, because a page that is small thanks to a long prefix grows if the key cuts it.
        let (l, r) = (self.buf(leaf), self.buf(right));
        let first = (page::nslots(r) > 0).then(|| page::key(r, 0).into_owned());
        let above_left = page::nslots(l) == 0 || page::key(l, page::nslots(l) - 1).as_ref() < key;
        let to_right = match &first {
            None => true,
            Some(first) if key >= first.as_slice() => true,
            Some(_) => above_left && page::free_space_for(r, key) > page::free_space_for(l, key),
        };
        let sep = match first {
            Some(first) if !to_right || key >= first.as_slice() => first,
            _ => key.to_vec(),
        };
        let into = if to_right { right } else { leaf };
        let p = self.buf_mut(into);
        let at = page::search(p, key).expect_err("the key was removed");
        assert!(page::insert_leaf(p, at, key, val), "an entry fits after one split");
        self.add_child(self.path.len(), &sep, right);
    }

    /// Move the entries of `left` from index `at` on to a new page and return that page.
    fn split_page(&mut self, left: u32, at: usize) -> u32 {
        let (kind, level) = (page::kind(self.buf(left)), page::level(self.buf(left)));
        let right = self.new_page(kind, level);
        self.frame_mut(left).whole = true;
        let [l, r] = self
            .frames
            .get_disjoint_mut([left as usize, right as usize])
            .expect("two different frames");
        let (l, r) = (l.as_mut().unwrap(), r.as_mut().unwrap());
        page::split(l.buf.as_mut().unwrap().as_mut(), r.buf.as_mut().unwrap().as_mut(), at);
        right
    }

    /// Link `right` into the tree as the next sibling of the page reached by the first `depth` hops of the path. `sep`
    /// is the lowest key of `right`.
    fn add_child(&mut self, depth: usize, sep: &[u8], right: u32) {
        let right_ref = self.child_ref(right);
        if depth == 0 {
            // the root was split: a new root above both halves
            let old = self.root;
            let root = self.new_page(INTERIOR, self.height);
            let p = self.buf_mut(root);
            assert!(page::insert_child(p, 0, b"", old) && page::insert_child(p, 1, sep, right_ref));
            self.root = self.child_ref(root);
            self.height += 1;
            return;
        }
        let Hop { frame: parent, index } = self.path[depth - 1];
        if index == 0 && sep <= page::suffix(self.buf(parent), 0) {
            // The page that was split is the first child, and it holds keys below its separator: the children before
            // it were removed. It is linked again under its lowest key, which lies in the range of the parent.
            let left_ref = page::child(self.buf(parent), 0);
            let low = page::key(self.buf(self.map[&left_ref.addr]), 0).into_owned();
            page::remove(self.buf_mut(parent), 0);
            // if this splits the parent, the half that stays has room for the second entry too
            self.add_entry(depth, 0, &low, left_ref);
        }
        self.add_entry(depth, index + 1, sep, right_ref);
    }

    /// Put an entry at `index` of the interior page that the first `depth` hops of the path end in, and split that
    /// page if it is full.
    fn add_entry(&mut self, depth: usize, index: usize, sep: &[u8], child: ChildRef) {
        let parent = self.path[depth - 1].frame;
        self.frame_mut(parent).whole = true;
        if page::insert_child(self.buf_mut(parent), index, sep, child) {
            return;
        }
        let at = page::split_point(self.buf(parent), sep);
        let uncle = self.split_page(parent, at);
        let up = page::key(self.buf(uncle), 0).into_owned();
        let into = if sep < up.as_slice() { parent } else { uncle };
        let p = self.buf_mut(into);
        let at = page::search(p, sep).expect_err("a new separator");
        assert!(page::insert_child(p, at, sep, child), "an entry fits after one split");
        self.add_child(depth - 1, &up, uncle);
    }

    fn del_in(&mut self, leaf: u32, key: &[u8]) {
        let p = self.buf_mut(leaf);
        let i = page::search(p, key).expect("the key is there");
        page::remove(p, i);
        let (left, used) = (page::nslots(p), page::used(p));
        self.log_key(leaf, key);
        if self.height == 1 {
            return;
        }
        if left == 0 {
            self.emptied.push((key.to_vec(), leaf));
        } else if used < Self::thin(self.psz) {
            self.thinned.push(key.to_vec());
        }
    }

    /// Note that a put or delete changed `key` in the leaf `f`: it goes into the delta entry if the leaf settles.
    fn log_key(&mut self, f: u32, key: &[u8]) {
        let frame = self.frame_mut(f);
        frame.draft = None;
        if frame.base.is_some() && !frame.whole {
            frame.log.push(key.to_vec());
        }
    }

    /// A leaf with fewer bytes in use than this is worth merging: a third of a page.
    fn thin(psz: usize) -> usize {
        (psz - page::HDR) / 3
    }

    /// Structural clean-up after a change: unlink the leaves a delete left empty.
    ///
    /// It runs after the change and not inside it, so that the way to a key does not move while a change is applied. It
    /// runs after [`Core::reap`] too: else a damaged entry that names a dead page could lead it there.
    fn finish(&mut self) {
        while let Some((key, of)) = self.emptied.pop() {
            // Another key of the same leaf may have unlinked it already. This key then leads to another leaf, which the
            // prepare phase did not ask for: if the way there ends at a page not in memory, or a bad one, there is
            // nothing to do.
            let Ok(leaf) = self.locate(&key) else { continue };
            // Nor if it leads to another leaf, even an empty one: a wrong parent can name that one here, and only its
            // own key leads to its true entry. No frame in the list is used again before.
            if leaf != of {
                continue;
            }
            // a put may have filled the leaf again
            if page::nslots(self.buf(leaf)) == 0 && self.height > 1 {
                self.unlink(leaf);
            }
        }
        while let Some(key) = self.thinned.pop() {
            // as above: the leaf may be unlinked, and the one the key leads to now may be in the wrong place
            let Ok(leaf) = self.locate_in_range(&key) else {
                continue;
            };
            // A merge changes the parent, so it must be changeable. It is if the leaf is, and the leaf that the key of
            // an unlinked one leads to need not be.
            if self.frame(leaf).dirty && !self.is_frozen(leaf) {
                self.merge(leaf);
            }
        }
    }

    /// Join the thin leaf `leaf`, which the path leads to, with a neighbour under the same parent, if one is in
    /// memory and in its place, and both fit in 65 % of a page. Best effort: no page is read for it.
    fn merge(&mut self, leaf: u32) {
        let Some(&Hop { frame: parent, index }) = self.path.last() else {
            return;
        };
        if page::nslots(self.buf(leaf)) == 0 || page::used(self.buf(leaf)) >= Self::thin(self.psz) {
            return;
        }
        // counted without prefixes: the two pages may not share theirs
        let used = page::full_used(self.buf(leaf));
        let room = (self.psz - page::HDR) * 65 / 100;
        let n = page::nslots(self.buf(parent));
        // (left, right) as entries of the parent: the leaf with the neighbour before it, or after it
        for (l, r) in [(index.wrapping_sub(1), index), (index, index + 1)] {
            if l >= n || r >= n {
                continue;
            }
            let other = if l == index { r } else { l };
            let named = page::child(self.buf(parent), other);
            let Some(&of) = self.map.get(&named.addr) else {
                continue;
            };
            // A page that is not the leaf the parent names is left alone: the call that goes to it gets the error. In a
            // damaged parent the entry can also name `leaf` itself.
            if of == leaf || self.frame(of).buf.is_none() || self.is_named(of, named, 0).is_err() {
                continue;
            }
            if used + page::full_used(self.buf(of)) > room {
                continue;
            }
            // A wrong parent can name a good leaf in the wrong place. If the two were joined, the keys would be out of
            // order, or where no read finds them. The path leads to the neighbour from here on.
            self.path.last_mut().expect("it has the parent").index = other;
            if self.check_range(of).is_err() {
                continue;
            }
            let (lf, rf) = if l == index { (leaf, of) } else { (of, leaf) };
            // the left page takes the entries; the right page and its entry in the parent go
            self.touch(lf, Some((parent, l)));
            self.frame_mut(lf).whole = true;
            self.frame_mut(parent).whole = true;
            let [left, right] = self
                .frames
                .get_disjoint_mut([lf as usize, rf as usize])
                .expect("two frames");
            let (left, right) = (
                left.as_mut().unwrap().buf.as_mut().unwrap(),
                right.as_ref().unwrap().buf.as_ref().unwrap(),
            );
            let (left, right) = (left.as_mut(), right.as_ref());
            for i in 0..page::nslots(right) {
                let at = page::nslots(left);
                assert!(
                    page::insert_leaf(left, at, &page::key(right, i), page::value(right, i)),
                    "it fits"
                );
            }
            page::remove(self.buf_mut(parent), r);
            self.drop_page(rf);
            self.collapse_root();
            return;
        }
    }

    /// A root with one child is not needed: the child becomes the root.
    ///
    /// Only a page in memory that is what the root names does. A damaged entry can name a page that is given up, or one
    /// of the bitmap, which the next checkpoint may give up: with that as the root, the tree could not be opened again.
    /// For a good child that is not in memory, or whose buffer is out for a write, the root stays until the next unlink
    /// or merge.
    fn collapse_root(&mut self) {
        while self.height > 1 {
            let Ok(root) = self.resident(self.root, self.height - 1) else {
                break;
            };
            if page::nslots(self.buf(root)) != 1 {
                break;
            }
            let child = page::child(self.buf(root), 0);
            if self.resident(child, self.height - 2).is_err() {
                break;
            }
            self.root = child;
            self.drop_page(root);
            self.height -= 1;
        }
    }

    /// Remove the empty page `f`, which the path leads to, from its parent; and the parent too if that empties it.
    /// The pages of the path are dirty: the delete that emptied the leaf touched them.
    fn unlink(&mut self, mut f: u32) {
        for depth in (0..self.path.len()).rev() {
            self.drop_page(f);
            let Hop { frame: parent, index } = self.path[depth];
            self.frame_mut(parent).whole = true;
            let p = self.buf_mut(parent);
            page::remove(p, index);
            if page::nslots(p) > 0 {
                break;
            }
            f = parent;
            if depth == 0 {
                // the last leaf is gone: the tree is one empty leaf again
                self.drop_page(f);
                let root = self.new_page(LEAF, 0);
                self.root = self.child_ref(root);
                self.height = 1;
            }
        }
        self.collapse_root();
    }

    // ------------------------------------------------------------ checkpoint

    /// Pages kept back so that a checkpoint can always write its bitmap.
    fn ckpt_reserve(&self) -> u64 {
        // twice the bitmap (a checkpoint writes at most one bitmap, as a whole or as a list, while the pages of the one
        // before are still in use), twice the directory of the delta pages, and one delta page
        let dir = (self.dpages.len() + 64) * meta::DIR_ENTRY / meta::bits_per_page(self.psz) + 1;
        2 * self.alloc.byte_len().div_ceil(meta::bits_per_page(self.psz)) as u64 + 2 * dir as u64 + 1
    }

    /// Start a checkpoint: from this step on it owns the tree as it is now. Returns how many pages it will write.
    ///
    /// Nothing is copied here. A change that comes later and meets a page of the checkpoint that is not written yet
    /// sets a copy aside first ([`Core::touch`]).
    pub fn freeze(&mut self) -> usize {
        assert!(self.ckpt.is_none(), "one checkpoint at a time");
        assert!(self.dead.is_empty(), "dead subtrees are given up before a freeze");
        // settle what can settle: afterwards those pages are clean, at their old addresses
        let mut entries = Vec::new();
        self.pending = 0;
        if let Some(&root) = self.map.get(&self.root.addr)
            && self.frame(root).dirty
        {
            self.settle(root, None, &mut entries);
        }
        // clean the emptiest delta pages: their live chains are written again, merged, with the entries of this freeze
        entries.extend(self.clean_delta_pages(&entries));
        // the queue of chains to fold is built anew before each freeze: chains die at the end of a checkpoint
        self.folded = 0;
        self.fold_freed = 0;
        self.fold_queue.clear();
        self.fold_built = false;
        let (plan, dir_due) = self.plan_delta_pages(entries);
        // the dirty pages that are left, every child before its parent, the root last
        let (mut order, mut also) = (Vec::new(), Vec::new());
        if let Some(&root) = self.map.get(&self.root.addr)
            && self.frame(root).dirty
        {
            self.dirty_below(root, None, (&mut order, &mut also), &mut vec![false; self.frames.len()]);
        }
        let retired = std::mem::take(&mut self.retired);
        let clean = order.is_empty() && retired.is_empty() && plan.is_empty() && !dir_due && self.seq > 0;
        let ckpt = Ckpt {
            generation: self.generation,
            order,
            also,
            plan,
            dir_due,
            images: AddrMap::default(),
            // A checkpoint with nothing to write leaves the changed words where they are, for the next one. Else
            // these are all words in which the bitmap now can differ from the one on the device.
            bitmap: if clean {
                Changes::default()
            } else {
                self.alloc.take_changed()
            },
            retired,
            root: self.root,
            height: self.height,
            clean,
        };
        self.generation += 1;
        let pages = ckpt.order.len();
        self.ckpt = Some(ckpt);
        pages
    }

    /// Decide, for the dirty page in frame `f` and the dirty pages below it, whether the checkpoint writes it.
    /// Returns `true` if it does, or if this entry is not the one that the page's own keys lead to: then the page can
    /// still settle later in the same walk, through that one.
    ///
    /// A page that is not written goes back to its base: its old address, which is still on the device. A leaf does
    /// that when its changes fit a delta entry, which is added to `entries`. An interior page does it when it has no
    /// change of its own and none of its children is written. The new address the page had was never written and is
    /// free again.
    fn settle(&mut self, f: u32, parent: Option<(u32, usize)>, entries: &mut Vec<Pending>) -> bool {
        let mut child_written = false;
        let leaf = page::is_leaf(self.buf(f));
        if !leaf {
            for i in 0..page::nslots(self.buf(f)) {
                if let Some(c) = self.dirty_child(f, i) {
                    child_written |= self.settle(c, Some((f, i)), entries);
                }
            }
        }
        let frame = self.frame(f);
        let Some(base) = frame.base else {
            return true;
        };
        if frame.whole || child_written {
            return true;
        }
        // Only the entry this walk came through is corrected. If it is a damaged one, the good entry would be left with
        // an address that is free: the page waits for the entry that its own keys lead to.
        let p = self.buf(f);
        let way = self.parent_of((self.root, self.height - 1), &first_key(p), page::level(p));
        if way.ok() != Some(parent) {
            return true;
        }
        let mut changes = Vec::new();
        if leaf && !frame.log.is_empty() {
            changes = match self.frame_mut(f).draft.take() {
                Some(draft) => draft,
                None => self.entry_changes(f),
            };
            if !self.delta_room(base, changes.len()) {
                return true;
            }
        }
        let new = self.frame(f).addr;
        self.set_dirty(f, false);
        let frame = self.frame_mut(f);
        frame.addr = base.at.addr;
        frame.log.clear();
        self.map.remove(&new);
        self.map.insert(base.at.addr, f);
        self.alloc.clear(new);
        self.retired.remove(&base.at.addr);
        match parent {
            None => self.root = base.at,
            Some((pf, index)) => page::set_child(self.buf_mut(pf), index, base.at),
        }
        if !changes.is_empty() {
            self.pending += changes.len();
            entries.push((base, changes, false));
        }
        false
    }

    /// The delta entry of the leaf in frame `f`: the net change of every key in its log, which is its value now, or
    /// that it is gone.
    fn entry_changes(&mut self, f: u32) -> Vec<u8> {
        // built in a buffer that is kept, then copied once at its size: growing a new vector for every entry was a
        // tenth of the time of a run of overwrites
        let mut changes = std::mem::take(&mut self.scratch);
        changes.clear();
        let (p, frame) = (self.buf(f), self.frame(f));
        let mut keys: Vec<&[u8]> = frame.log.iter().map(Vec::as_slice).collect();
        keys.sort_unstable();
        keys.dedup();
        for key in keys {
            match page::search(p, key) {
                Ok(i) => delta::push_put(&mut changes, key, page::value(p, i)),
                Err(_) => delta::push_del(&mut changes, key),
            }
        }
        let entry = changes.to_vec();
        self.scratch = changes;
        entry
    }

    /// Build the delta entries of up to `budget` dirty leaves ahead of the freeze, so that the freeze finds them
    /// ready. Nothing of the tree changes: an entry built here is only kept beside its leaf, and dropped when the
    /// leaf changes again. Returns `true` while there may be more leaves to look at: call again, in a later step.
    pub fn draft(&mut self, budget: usize) -> bool {
        if self.delta_cap == 0 {
            return false;
        }
        let (mut built, mut seen) = (0, 0);
        while (self.draft_next as usize) < self.frames.len() {
            if built == budget || seen == 16 * budget {
                return true;
            }
            let f = self.draft_next;
            (self.draft_next, seen) = (f + 1, seen + 1);
            let Some(frame) = &self.frames[f as usize] else {
                continue;
            };
            let wanted = frame.dirty && !frame.whole && frame.draft.is_none() && !frame.log.is_empty();
            if wanted && frame.base.is_some() && frame.buf.is_some() {
                let changes = self.entry_changes(f);
                self.frame_mut(f).draft = Some(changes);
                built += 1;
            }
        }
        self.draft_next = 0;
        false
    }

    /// Bytes of the chain of the leaf that holds `key`. The leaf must be in memory.
    #[cfg(test)]
    pub fn chain_of(&self, key: &[u8]) -> usize {
        let f = self.find_leaf(key).expect("the leaf is in memory");
        self.frame(f).base.map_or(0, |base| self.chain_len(base))
    }

    /// Number of leaves with an entry built ahead.
    #[cfg(test)]
    pub fn drafts(&self) -> usize {
        self.frames.iter().flatten().filter(|f| f.draft.is_some()).count()
    }

    /// Most delta pages to have on the device: four times the cap, and at most a sixteenth of the device.
    fn max_delta_pages(&self) -> usize {
        (4 * self.delta_cap / self.psz).min(self.pages as usize / 16)
    }

    /// Pick the delta pages in which at most a quarter of the entries is live, at most 16 per freeze, and take their
    /// live chains out: each such chain is returned as one merged entry, to be written again in this freeze. The
    /// picked pages then hold nothing live and are retired. `pending`: entries this freeze already built; their
    /// chains are left alone, so that a chain never gets two entries in one checkpoint.
    fn clean_delta_pages(&mut self, pending: &[Pending]) -> Vec<Pending> {
        let mut victims: Vec<u64> = self
            .dpages
            .iter()
            .filter(|(_, d)| d.live * 4 <= d.total)
            .map(|(&a, _)| a)
            .collect();
        victims.sort_unstable();
        victims.truncate(16);
        let mut out = Vec::new();
        if victims.is_empty() {
            return out;
        }
        let busy: HashSet<Base> = pending.iter().map(|(base, _, _)| *base).collect();
        // only the chains with an entry in a picked page: the leaf versions those pages name
        let mut bases: Vec<u64> = victims
            .iter()
            .flat_map(|page| self.dbases.get(page).into_iter().flatten().copied())
            .collect();
        bases.sort_unstable();
        bases.dedup();
        let Core {
            chains,
            dpages,
            chain_bytes,
            ..
        } = self;
        for addr in &bases {
            for chain in chains.get_mut(addr).into_iter().flatten() {
                let hit = chain
                    .entries
                    .iter()
                    .any(|(_, page)| victims.binary_search(page).is_ok());
                if !hit || busy.contains(&chain.base) {
                    continue;
                }
                let merged = delta::merge(chain.entries.iter().map(|(changes, _)| changes.as_slice()));
                // older entries of this chain may stay on the device in pages that are not cleaned: this one voids them
                out.push((chain.base, merged, true));
                for (_, page) in chain.entries.drain(..) {
                    dpages.get_mut(&page).expect("the delta page of an entry").live -= 1;
                }
                *chain_bytes -= chain.bytes;
                chain.bytes = 0;
            }
        }
        // the list of leaf versions of each page must name every chain with an entry there
        debug_assert!(self.chains.values().flatten().all(|chain| {
            busy.contains(&chain.base)
                || chain
                    .entries
                    .iter()
                    .all(|(_, page)| victims.binary_search(page).is_err())
        }));
        let empty: Vec<u64> = self
            .dpages
            .iter()
            .filter(|(_, d)| d.live == 0)
            .map(|(&a, _)| a)
            .collect();
        for addr in empty {
            self.drop_dpage(addr);
        }
        out
    }

    /// Fold chains back into whole leaves: the leaf is brought into memory and marked to be written whole by the next
    /// checkpoint, which ends its chain. `Err(want)`: a page must be loaded first; call again.
    ///
    /// * When the chains pass [`FOLD_AT`] of the cap: the longest chains first, until what is left is under that
    ///   mark again, at most [`FOLD_LONGEST`] between two freezes. A whole leaf costs one page whatever the length of
    ///   its chain, so the longest chain gives the most room for the write. Without this the cap fills, and then
    ///   every dirty leaf that finds no room is written whole, however short its chain is.
    /// * When the delta pages pass half their bound: the oldest chains first, at most [`FOLD_OLDEST`], because a
    ///   delta page is free only when all its entries are dead.
    pub fn fold(&mut self) -> Try<()> {
        let mark = self.delta_cap / 100 * FOLD_AT;
        let long = self.chain_bytes.saturating_sub(self.fold_freed) > mark && self.folded < FOLD_LONGEST;
        let old = self.dpages.len() * 2 > self.max_delta_pages() && self.folded < FOLD_OLDEST;
        if !long && !old {
            self.fold_queue.clear();
            return Ok(());
        }
        if !self.fold_built {
            // Built once: a chain that was skipped must not come back before the freeze, or a checkpoint whose last
            // chain does not load would never end.
            self.fold_built = true;
            // The next one to fold is at the end. The queue is built for every freeze that folds, and with a small
            // cache there are a hundred freezes a second: the order by length looks at each chain and at nothing
            // else. (It also asked for the age of each chain, a look-up that this order does not use; that was a
            // tenth of the time of such a run. Keeping the queue across freezes instead was tried and was worse:
            // chains that are no longer the longest get folded, which takes more folds and so more page reads.)
            let mut all: Vec<(u64, usize, Base)> = if long {
                let live = self.chains.values().flatten().filter(|c| !c.entries.is_empty());
                live.map(|c| (0, c.bytes, c.base)).collect()
            } else {
                let age = |c: &Chain| c.entries.first().map(|(_, page)| self.dpages[page].checkpoint);
                let aged = self.chains.values().flatten();
                aged.filter_map(|c| Some((age(c)?, c.bytes, c.base))).collect()
            };
            if long {
                all.sort_unstable_by_key(|&(_, bytes, base)| (bytes, base.at.addr));
            } else {
                all.sort_unstable_by_key(|&(age, _, base)| std::cmp::Reverse((age, base.at.addr)));
            }
            self.fold_queue = all.into_iter().map(|(_, _, base)| base).collect();
        }
        loop {
            let long = self.chain_bytes.saturating_sub(self.fold_freed) > mark && self.folded < FOLD_LONGEST;
            let old = self.dpages.len() * 2 > self.max_delta_pages() && self.folded < FOLD_OLDEST;
            if !long && !old {
                self.fold_queue.clear();
                break;
            }
            let Some(&base) = self.fold_queue.last() else {
                break;
            };
            let addr = base.at.addr;
            // A version the tree gave up needs no folding: its chain dies with it. After a restart the chain of a
            // version that is gone can come back, because the store uses its address again.
            let alive = self.chain_len(base) > 0 && !self.no_tree_page(addr);
            if alive && self.alloc.free() > self.ckpt_reserve() + 256 {
                let f = match self.map.get(&addr) {
                    Some(&f) if self.frame(f).buf.is_some() => f,
                    _ => {
                        let want = Want {
                            child: base.at,
                            level: 0,
                            scan: false,
                        };
                        return Err(want.into());
                    }
                };
                let frame = self.frame(f);
                if !frame.dirty && frame.base == Some(base) && page::nslots(self.buf(f)) > 0 {
                    let key = page::key(self.buf(f), 0).into_owned();
                    let leaf = self.locate(&key)?;
                    if leaf == f {
                        self.touch_path(leaf);
                        self.frame_mut(leaf).whole = true;
                        self.folded += 1;
                        self.fold_freed += self.chain_len(base);
                    }
                }
            }
            self.fold_queue.pop();
        }
        Ok(())
    }

    /// Give up folding the chain that is next in line (its leaf could not be brought in), and count it.
    pub fn skip_fold(&mut self) {
        self.fold_queue.pop();
        self.fold_skipped += 1;
    }

    /// Chains whose leaf could not be loaded for folding.
    pub fn fold_skipped(&self) -> u64 {
        self.fold_skipped
    }

    /// Number of delta pages on the device, and bytes of chains in memory.
    pub fn delta_stats(&self) -> (usize, usize) {
        (self.dpages.len(), self.chain_bytes)
    }

    /// May a leaf version get one more delta entry of `len` bytes? One entry up to a quarter page, a chain up to half
    /// a page, all chains under the cap, the delta pages under their bound, and space left on the device.
    fn delta_room(&self, base: Base, len: usize) -> bool {
        let max_pages = self.max_delta_pages();
        len <= self.psz / 4
            && self.chain_len(base) + len <= self.psz / 2
            && self.chain_bytes + self.pending + len <= self.delta_cap
            && self.dpages.len() + self.pending / self.psz < max_pages
            && self.alloc.free() > self.ckpt_reserve() + 64
    }

    /// Plan the delta pages of a freeze: which entries go into which page. Each page gets its address and each
    /// entry its place in the chain of its leaf version now; the pages are filled later
    /// ([`Core::ckpt_extra_pages`]). Returns the plan, and whether the directory must be written anew; its
    /// addresses are given here too. All these addresses are in use from now on.
    fn plan_delta_pages(&mut self, entries: Vec<Pending>) -> (std::collections::VecDeque<DeltaPlan>, bool) {
        let mut plan = std::collections::VecDeque::new();
        let mut open: Option<(usize, Vec<Pending>)> = None;
        for (base, changes, restart) in entries {
            let used = open.as_ref().map_or(delta::EMPTY, |(used, _)| *used);
            match delta::room(used, changes.len(), self.psz) {
                Some(end) if open.is_some() => open.as_mut().expect("it is open").0 = end,
                _ => {
                    if let Some((_, full)) = open.take() {
                        plan.push_back(self.place_delta_page(full));
                    }
                    let end = delta::room(delta::EMPTY, changes.len(), self.psz);
                    open = Some((end.expect("an entry is at most a quarter page"), Vec::new()));
                }
            }
            open.as_mut().expect("a page is open").1.push((base, changes, restart));
        }
        if let Some((_, last)) = open {
            plan.push_back(self.place_delta_page(last));
        }
        let dir_due = !plan.is_empty() || self.dir_dirty;
        if dir_due {
            // the directory: every delta page with its checksum and checkpoint, as a chain of pages
            for addr in std::mem::take(&mut self.dir) {
                self.own.remove(&addr);
                self.retired.insert(addr);
            }
            let pages = (self.dpages.len() * meta::DIR_ENTRY).div_ceil(self.dir_page_bytes());
            self.dir = (0..pages).map(|_| self.alloc_addr()).collect();
            self.own.extend(&self.dir);
            self.dir_dirty = false;
        }
        (plan, dir_due)
    }

    /// Bytes of directory entries in one directory page.
    fn dir_page_bytes(&self) -> usize {
        meta::bits_per_page(self.psz) / meta::DIR_ENTRY * meta::DIR_ENTRY
    }

    /// Give a planned delta page its address, and remember its entries in their chains.
    fn place_delta_page(&mut self, entries: Vec<Pending>) -> DeltaPlan {
        let addr = self.alloc_addr();
        let page = DeltaPage {
            // not known before the page is filled
            crc: 0,
            checkpoint: self.seq + 1,
            live: entries.len() as u32,
            total: entries.len() as u32,
        };
        self.dpages.insert(addr, page);
        let mut named = Vec::with_capacity(entries.len());
        for (base, changes, restart) in entries {
            self.chain_add(base, changes, addr);
            named.push((base, restart));
        }
        (addr, named)
    }

    /// The next delta pages of the running checkpoint, at most `max`, filled and ready to write; after the last of
    /// them, the pages of the directory. Empty: all were given. They are written before the bitmap.
    pub fn ckpt_extra_pages(&mut self, max: usize) -> Vec<(u64, D::Buf)> {
        let mut out = Vec::new();
        while out.len() < max {
            let ck = self.ckpt.as_mut().expect("a checkpoint is running");
            let Some((addr, named)) = ck.plan.pop_front() else {
                break;
            };
            let mut buf = self.dev.alloc(self.psz);
            let mut used = delta::start(buf.as_mut());
            for (base, restart) in named {
                // the entry this checkpoint gave the chain is the one in this page
                let chain = self.chains[&base.at.addr]
                    .iter()
                    .find(|c| c.base == base)
                    .expect("the chain of an entry of the running checkpoint");
                let (changes, _) = chain
                    .entries
                    .iter()
                    .rev()
                    .find(|(_, page)| *page == addr)
                    .expect("the entry of this page");
                let entry = delta::Entry {
                    base: base.at,
                    checkpoint: base.checkpoint,
                    restart,
                    changes,
                };
                assert!(delta::append(buf.as_mut(), &mut used, entry), "the plan counted it");
            }
            let crc = delta::seal(buf.as_mut(), addr, used);
            self.dpages.get_mut(&addr).expect("a planned delta page").crc = crc;
            out.push((addr, buf));
        }
        let ck = self.ckpt.as_mut().expect("a checkpoint is running");
        if out.is_empty() && std::mem::take(&mut ck.dir_due) {
            let mut list: Vec<_> = self
                .dpages
                .iter()
                .map(|(&addr, d)| (d.checkpoint, addr, d.crc))
                .collect();
            list.sort_unstable();
            let bytes: Vec<u8> = list
                .iter()
                .flat_map(|&(c, a, crc)| {
                    c.to_le_bytes()
                        .into_iter()
                        .chain(a.to_le_bytes())
                        .chain(crc.to_le_bytes())
                })
                .collect();
            let per_page = self.dir_page_bytes();
            debug_assert_eq!(bytes.len().div_ceil(per_page), self.dir.len());
            let mut next = ChildRef::default();
            for (i, part) in bytes.chunks(per_page).enumerate().rev() {
                let addr = self.dir[i];
                let mut buf = self.dev.alloc(self.psz);
                let crc = meta::encode_bits(buf.as_mut(), addr, next, part);
                next = ChildRef { addr, crc };
                out.push((addr, buf));
            }
            self.dir_head = next;
        }
        out
    }

    /// The frame of the child that entry `i` of the interior page in frame `f` names, if it is dirty. A page that is
    /// not of the level below is not that child: a damaged entry can name any page, also one above.
    fn dirty_child(&self, f: u32, i: usize) -> Option<u32> {
        let p = self.buf(f);
        let named = page::child(p, i);
        let &child = self.map.get(&named.addr)?;
        let dirty = self.frame(child).dirty && self.is_named(child, named, page::level(p) - 1).is_ok();
        dirty.then_some(child)
    }

    /// Put the dirty page in frame `frame` and the dirty pages below it into `order`. `seen`: a mark for each frame
    /// the walk came to. A damaged page can name a page that another one names too: it is written once, and the
    /// second entry goes into `also`.
    fn dirty_below(
        &self,
        frame: u32,
        parent: Option<(u64, usize)>,
        (order, also): (&mut Vec<Frozen>, &mut Vec<Frozen>),
        seen: &mut [bool],
    ) {
        let (p, addr) = (self.buf(frame), self.frame(frame).addr);
        if std::mem::replace(&mut seen[frame as usize], true) {
            also.push(Frozen { addr, parent });
            return;
        }
        if !page::is_leaf(p) {
            for i in 0..page::nslots(p) {
                // the way from the root to a dirty page is dirty, so a clean or absent child has nothing dirty below
                if let Some(child) = self.dirty_child(frame, i) {
                    self.dirty_below(child, Some((addr, i)), (order, also), seen);
                }
            }
        }
        order.push(Frozen { addr, parent });
    }

    /// True if the page in frame `f` belongs to the running checkpoint and is not written yet.
    fn is_frozen(&self, f: u32) -> bool {
        let frame = self.frame(f);
        frame.dirty && self.ckpt.as_ref().is_some_and(|ck| frame.generation <= ck.generation)
    }

    /// Take the `i`-th page of the checkpoint for writing: seal it and put its checksum where its parent, as the
    /// checkpoint sees it, names it. Returns its address, its image, and whether the image is the page in memory.
    pub fn ckpt_take(&mut self, i: usize) -> (u64, D::Buf, bool) {
        let mut ck = self.ckpt.take().expect("a checkpoint is running");
        let Frozen { addr, parent } = ck.order[i];
        // the copy that was set aside, or the page in memory if nothing changed it since the freeze
        let (mut buf, live) = match ck.images.remove(&addr) {
            Some(buf) => (buf, false),
            None => {
                let f = self.map[&addr];
                (self.frame_mut(f).buf.take().expect("the page is in memory"), true)
            }
        };
        let named = ChildRef {
            addr,
            // the number of this checkpoint: a page written later at this address never repeats the checksum
            crc: page::seal(buf.as_mut(), addr, self.seq + 1),
        };
        if parent.is_none() {
            ck.root = named;
        }
        let also = ck.also.iter().filter(|a| a.addr == addr).filter_map(|a| a.parent);
        for (pa, index) in parent.into_iter().chain(also) {
            match ck.images.get_mut(&pa) {
                Some(image) => page::set_child(image.as_mut(), index, named),
                None => page::set_child(self.buf_mut(self.map[&pa]), index, named),
            }
        }
        if live {
            // the tree in memory still uses this page: its parent there must name the written version too
            let p = buf.as_ref();
            self.name_in_parent(&first_key(p), page::level(p), named);
            self.name_in_dead(&first_key(p), page::level(p), named);
        }
        self.ckpt = Some(ck);
        (addr, buf, live)
    }

    /// Put `named` where the tree in memory names the page with that address, found on the way to `key`.
    fn name_in_parent(&mut self, key: &[u8], level: u8, named: ChildRef) {
        if self.root.addr == named.addr {
            self.root = named;
            return;
        }
        self.name_below((self.root, self.height - 1), key, level, named);
    }

    /// Put `named` where the dead subtrees name the page with that address: [`Core::reap`] may have to read it again.
    /// It does not read a leaf, so an old reference to one does no harm.
    fn name_in_dead(&mut self, key: &[u8], level: u8, named: ChildRef) {
        if level == 0 {
            return;
        }
        for d in 0..self.dead.len() {
            let top = (self.dead[d].child, self.dead[d].level);
            if top.0.addr == named.addr {
                self.dead[d].child = named;
            } else if top.1 > level {
                // a page that changed after the freeze and then died: the checkpoint has only its copy
                self.name_below(top, key, level, named);
            }
        }
    }

    /// Put `named` where the subtree `top` names the page with that address, found on the way to `key`.
    fn name_below(&mut self, top: (ChildRef, u8), key: &[u8], level: u8, named: ChildRef) {
        if let Ok(Some((f, i))) = self.parent_of(top, key, level)
            && page::child(self.buf(f), i).addr == named.addr
        {
            page::set_child(self.buf_mut(f), i, named);
        }
    }

    /// The page above `level` on the way from `top`, a page and its level, to `key`, and its entry that leads on.
    /// `None`: `top` is not above that level.
    fn parent_of(&self, top: (ChildRef, u8), key: &[u8], level: u8) -> Try<Option<(u32, usize)>> {
        let (mut child, mut parent) = (top.0, None);
        for lv in (level + 1..=top.1).rev() {
            let f = self.resident(child, lv)?;
            let p = self.buf(f);
            let i = page::route(p, key);
            (child, parent) = (page::child(p, i), Some((f, i)));
        }
        Ok(parent)
    }

    /// True if the tree names the page at `addr`, found on the way to `key`, its first key.
    fn is_live(&self, addr: u64, level: u8, key: &[u8]) -> Try<bool> {
        let parent = self.parent_of((self.root, self.height - 1), key, level)?;
        Ok(self.root.addr == addr || parent.is_some_and(|(f, i)| page::child(self.buf(f), i).addr == addr))
    }

    /// After the write of a page from [`Core::ckpt_take`]: give the buffer back; `written`: the page is clean now.
    pub fn ckpt_wrote(&mut self, addr: u64, buf: D::Buf, live: bool, written: bool) {
        if live {
            let checkpoint = self.seq + 1;
            let crc = page::stored_crc(buf.as_ref());
            let f = self.map[&addr];
            self.set_dirty(f, !written);
            let frame = self.frame_mut(f);
            frame.buf = Some(buf);
            if written {
                // the page in memory is exactly this version: it is the base of what comes next
                frame.base = Some(Base {
                    at: ChildRef { addr, crc },
                    checkpoint,
                });
                frame.whole = false;
                frame.log.clear();
                frame.draft = None;
            }
        }
    }

    /// After the pages are written: what this checkpoint writes about the pages in use, ready to write.
    ///
    /// Its bitmap shows the device as it will be once this checkpoint is durable: the pages in use when it started,
    /// without those its tree had already given up, and with the pages written here.
    ///
    /// Written is a **change list**: the runs of pages where this bitmap differs from the one of the checkpoint
    /// before. Its size follows what the checkpoint changed, not the size of the device. The lists since the latest
    /// whole bitmap are all read at open, so when they would take more pages than the bitmap itself, the **whole
    /// bitmap** is written instead and the lists are given up. A device costs at most twice its bitmap to open, and a
    /// checkpoint never writes more than the bitmap.
    pub fn ckpt_bitmap_pages(&mut self) -> Vec<(u64, D::Buf)> {
        let mut ck = self.ckpt.take().expect("a checkpoint is running");
        let mut out = Vec::new();
        if !ck.clean {
            for &addr in &ck.retired {
                ck.bitmap.clear(&self.saved, addr);
            }
            let per_page = meta::bits_per_page(self.psz);
            let whole = self.saved.byte_len().div_ceil(per_page);
            // Runs in one page. The pages of the list are in use too, and each can add a run to the list: with one
            // run of room kept in every page, they always fit.
            let runs_per_page = per_page / 8;
            let count = ck.bitmap.runs(&self.saved).len().div_ceil(runs_per_page - 1);
            if !self.chain.is_empty() && self.changes.len() + count <= whole {
                let pages: Vec<u64> = (0..count).map(|_| self.alloc_addr()).collect();
                for &addr in &pages {
                    ck.bitmap.set(&self.saved, addr);
                }
                let runs = ck.bitmap.runs(&self.saved);
                let bytes: Vec<u8> = runs.iter().flat_map(|r| r.to_le_bytes()).collect();
                // every page is written, also one that the runs did not reach: the newest list comes first, then
                // the older ones
                let mut next = self.changes_head;
                for (i, &addr) in pages.iter().enumerate().rev() {
                    let part = bytes.chunks(runs_per_page * 8).nth(i).unwrap_or_default();
                    let mut buf = self.dev.alloc(self.psz);
                    let crc = meta::encode_bits(buf.as_mut(), addr, next, part);
                    next = ChildRef { addr, crc };
                    out.push((addr, buf));
                }
                assert!(
                    bytes.len() <= count * runs_per_page * 8,
                    "a list fits the pages counted for it"
                );
                self.changes_head = next;
                self.own.extend(&pages);
                self.changes.extend(pages);
            } else {
                // the old bitmap and its lists are free once this checkpoint is durable
                let old: Vec<u64> = self.chain.drain(..).chain(self.changes.drain(..)).collect();
                for &addr in &old {
                    ck.bitmap.clear(&self.saved, addr);
                    self.own.remove(&addr);
                }
                ck.retired.extend(old);
                self.chain = (0..whole).map(|_| self.alloc_addr()).collect();
                for &addr in &self.chain {
                    ck.bitmap.set(&self.saved, addr);
                    self.own.insert(addr);
                }
                let bits = ck.bitmap.to_bytes(&self.saved);
                // last page first: each page names the next one and its checksum
                let mut next = ChildRef::default();
                for (i, part) in bits.chunks(per_page).enumerate().rev() {
                    let addr = self.chain[i];
                    let mut buf = self.dev.alloc(self.psz);
                    let crc = meta::encode_bits(buf.as_mut(), addr, next, part);
                    next = ChildRef { addr, crc };
                    out.push((addr, buf));
                }
                self.bitmap_head = next;
                self.changes_head = ChildRef::default();
            }
        }
        self.ckpt = Some(ck);
        out
    }

    /// After the bitmap pages are durable: the root slot of this checkpoint, and the two pages to write it to.
    pub fn ckpt_slot_page(&mut self, meta: &[u8]) -> ([u64; 2], D::Buf) {
        let ck = self.ckpt.as_ref().expect("a checkpoint is running");
        let slot = Slot {
            seq: self.seq + 1,
            root: ck.root,
            height: ck.height,
            pages: self.pages,
            bitmap: self.bitmap_head,
            bitmap_pages: self.chain.len() as u32,
            changes: self.changes_head,
            change_pages: self.changes.len() as u32,
            deltas: self.dir_head,
            delta_pages: self.dir.len() as u32,
            meta: meta.to_vec(),
        };
        let mut buf = self.dev.alloc(self.psz);
        slot.encode(buf.as_mut());
        let at = (self.seq + 1) & 1;
        ([at, meta::copy_of(at, self.pages)], buf)
    }

    /// After the root slot is durable: the checkpoint is the current one, and what it replaced is free.
    pub fn ckpt_done(&mut self, meta: &[u8]) {
        let ck = self.ckpt.take().expect("a checkpoint is running");
        self.seq += 1;
        self.meta = meta.to_vec();
        if !ck.clean {
            ck.bitmap.apply(&mut self.saved);
        }
        for addr in ck.retired {
            self.alloc.clear(addr);
            // a leaf version that is gone from the device takes its chain with it
            for chain in self.chains.remove(&addr).unwrap_or_default() {
                self.chain_bytes -= chain.bytes;
                for (_, page) in chain.entries {
                    let live = &mut self.dpages.get_mut(&page).expect("the delta page of an entry").live;
                    *live -= 1;
                    if *live == 0 {
                        // no entry of this delta page is needed: the next checkpoint frees it
                        self.drop_dpage(page);
                    }
                }
            }
        }
        // the pages it wrote are clean now: back under the limit
        self.make_room();
    }

    // ------------------------------------------------------------ checks

    /// Walk the whole tree and check its shape. Returns the number of keys.
    ///
    /// Checked: levels count down to the leaves, keys are in order across the tree and inside the range their parent
    /// gives them, only the root may be an empty leaf, a clean page has the checksum its parent names, every page in
    /// memory is reached exactly once, and the pages in use are exactly the pages that are accounted for.
    pub fn check(&self) -> Try<usize> {
        let mut seen = Vec::new();
        let mut last: Option<Vec<u8>> = None;
        let keys = self.check_page(self.root, self.height - 1, None, None, &mut last, &mut seen)?;
        if seen.len() != self.map.len() {
            let bad = format!("{} pages in memory, {} reached", self.map.len(), seen.len());
            return Err(Error::Corrupt(bad).into());
        }
        // every page in use is accounted for: a root slot, a tree page, a bitmap page, or one waiting to be freed
        let mut used = Bitmap::new(self.pages);
        let waiting = self.ckpt.iter().flat_map(|ck| ck.retired.iter().copied());
        let deltas = self.dpages.keys().chain(self.dir.iter()).copied();
        let known = [0, 1, self.pages - 2, self.pages - 1]
            .into_iter()
            .chain(seen)
            .chain(self.chain.iter().copied())
            .chain(self.changes.iter().copied())
            .chain(deltas);
        let all = known.chain(self.retired.iter().copied()).chain(waiting);
        for addr in all {
            if used.is_set(addr) {
                return Err(Error::Corrupt(format!("page {addr} is used twice")).into());
            }
            used.set(addr);
        }
        // the set of the store's own pages holds its lists, and no more: no address is in two lists
        let mut lists = self.chain.iter().chain(&self.changes).chain(&self.dir);
        if lists.clone().count() != self.own.len() || !lists.all(|addr| self.own.contains(addr)) {
            return Err(Error::Corrupt("the set of the store's own pages does not match its lists".into()).into());
        }
        if self.leaked == 0 && (!self.dead.is_empty() || used != self.alloc_without_hint()) {
            let bad = format!(
                "{} pages in use, {} accounted for",
                self.pages - self.alloc.free(),
                self.pages - used.free()
            );
            return Err(Error::Corrupt(bad).into());
        }
        Ok(keys)
    }

    /// The pages of the tree that are not in memory while their parent is: where a walk of the whole tree would
    /// stop. Loading them all brings the next level of the tree in.
    pub fn absent(&self) -> Vec<Want> {
        let mut out = Vec::new();
        self.absent_below(self.root, self.height - 1, &mut out);
        out
    }

    fn absent_below(&self, child: ChildRef, level: u8, out: &mut Vec<Want>) {
        match self.resident(child, level) {
            Err(Stop::Want(want)) => out.push(want),
            // the operation that goes this way gets the error
            Err(Stop::Err(_)) => {}
            Ok(f) if level > 0 => {
                let p = self.buf(f);
                for i in 0..page::nslots(p) {
                    self.absent_below(page::child(p, i), level - 1, out);
                }
            }
            Ok(_) => {}
        }
    }

    fn alloc_without_hint(&self) -> Bitmap {
        Bitmap::from_bytes(&self.alloc.to_bytes(), self.pages).expect("its own bytes")
    }

    fn check_page(
        &self,
        child: ChildRef,
        level: u8,
        low: Option<&[u8]>,
        high: Option<&[u8]>,
        last: &mut Option<Vec<u8>>,
        seen: &mut Vec<u64>,
    ) -> Try<usize> {
        let f = self.resident(child, level)?;
        seen.push(child.addr);
        let p = self.buf(f);
        let n = page::nslots(p);
        let bad = |why: &str| Stop::Err(Error::Corrupt(format!("page {}: {why}", child.addr)));
        if page::level(p) != level || page::is_leaf(p) != (level == 0) {
            return Err(bad("wrong level or kind"));
        }
        if n == 0 && (level > 0 || self.height > 1) {
            return Err(bad("empty"));
        }
        if !self.frame(f).dirty && self.frame(f).base.is_none_or(|base| base.at.crc != child.crc) {
            return Err(bad("clean, but not the version its parent names"));
        }
        if level > 0 {
            if (1..n).any(|i| page::suffix(p, i - 1) >= page::suffix(p, i)) {
                return Err(bad("separators out of order"));
            }
            let mut keys = 0;
            for i in 0..n {
                // entry 0 also takes the keys below its own key, so its range starts where the parent's does
                let from = if i == 0 { low } else { Some(page::suffix(p, i)) };
                if i > 0 && low.is_some_and(|low| page::suffix(p, i) <= low) {
                    return Err(bad("separator below its range"));
                }
                // the range of a child ends where the next one starts, or where the range of this page ends
                let to = if i + 1 < n { Some(page::suffix(p, i + 1)) } else { high };
                if i > 0 && high.is_some_and(|high| page::suffix(p, i) >= high) {
                    return Err(bad("separator above its range"));
                }
                keys += self.check_page(page::child(p, i), level - 1, from, to, last, seen)?;
            }
            return Ok(keys);
        }
        for i in 0..n {
            let k = page::key(p, i);
            let k = &*k;
            if low.is_some_and(|low| k < low) {
                return Err(bad("key below its range"));
            }
            if high.is_some_and(|high| k >= high) {
                return Err(bad("key above its range"));
            }
            if last.as_deref().is_some_and(|last| last >= k) {
                return Err(bad("keys out of order"));
            }
            *last = Some(k.to_vec());
        }
        Ok(n)
    }
}
