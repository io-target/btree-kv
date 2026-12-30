//! A key-value store: a B+tree, a log, and the rules that join them.
//!
//! ```text
//! one device:   | superblock | its copy | log ring ............ | tree: slot A | slot B | pages ... |
//! ```
//!
//! **The superblock** (blocks 0 and 1, the same bytes; written once):
//!
//! ```text
//!  0 crc u32 (bytes 4 to header_len)  |  4 magic u32  |  8 version u32  | 12 header_len u32
//! 16 id u64          | 24 compat u64     | 32 ro_compat u64  | 40 incompat u64
//! 48 block_size u32  | 52 page_size u32  | 56 log_start u64  | 64 log_blocks u64
//! 72 tree_start u64  | 80 checksum_type u8 (1: CRC-32C)      | 81 zero, to header_len (128)
//! ```
//!
//! The three feature words are how the format changes from here on. A bit in `compat` is a feature a reader may
//! ignore. A bit in `ro_compat` allows reading but not writing, and a bit in `incompat` allows neither. This code
//! knows no bit and only opens stores for writing, so a store with an unknown bit in either of the last two is refused.
//!
//! * A **commit** applies a batch to the tree in memory and appends it to the log in one step, then waits until the
//!   log record is durable. Apply order = LSN order = log order = replay order.
//! * A **checkpoint** makes the tree durable up to an LSN and lets the log forget everything up to it.
//! * **Recovery** opens the tree of the latest checkpoint and applies the log records after it, with the same code
//!   that applied them the first time.
//!
//! **Visible before durable.** A batch can be read by other tasks as soon as it is applied, which is before
//! [`Store::commit`] returns. A crash in between loses it. A later commit can never be durable without it, but a
//! reader that shows a value to the outside world should first wait with [`Store::durable`].

use crate::io::{Clock, Device, Event, Geometry, Slice, crc32c};
use crate::tree::{Batch, Cursor, Tree};
use crate::wal::{Lsn, MAX_UNIT_BLOCKS, Position, Wal};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::ops::ControlFlow;
use std::time::Duration;
#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
mod proof;

pub use crate::tree::{Batch as WriteBatch, Cursor as ScanCursor};

/// Why a store call failed.
///
/// Each variant is something a caller can act on; the [table of errors][errors] says what to do. New variants may
/// come in a minor release.
///
/// [errors]: https://github.com/io-target/btree/blob/main/docs/getting-started.md#53-errors
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The key is longer than a page of this size takes.
    KeyTooLong { len: usize, max: usize },
    /// Key plus value is longer than a page of this size takes. The caller splits such a value.
    EntryTooLarge { len: usize, max: usize },
    /// The batch touches more pages than the cache can hold at once, its log record is larger than one unit of the
    /// log takes, or it has 4 GiB or more. Nothing changed: make it smaller. But a batch of the checkpoint hook or of
    /// [`Store::apply_unlogged`] that touches too many pages poisons the store.
    BatchTooLarge,
    /// The batch breaks a rule of batches: a put inside an earlier range delete of the same batch, or two range
    /// deletes of it that overlap. Nothing changed.
    BadBatch(&'static str),
    /// The device has no room for the change.
    NoSpace,
    /// The batch does not fit in the log even right after a checkpoint. A smaller batch, or a larger
    /// [`Config::log_blocks`].
    LogFull,
    /// What was read from the device is not what was written there. From a read, that call fails and other pages
    /// keep working. From [`Store::open`], a checkpoint or the log is damaged, or two reads of the
    /// log do not agree, and the store does not open. From a checkpoint, also: a damaged one started the log, or has a
    /// number, so high that the LSNs or the checkpoint numbers run out, or its tree has more levels than a real one
    /// can have, and the store is poisoned.
    Corrupt(String),
    /// The device failed. If it failed a write (of a commit, `durable`, `apply_unlogged` or a checkpoint), the store
    /// is poisoned: every later call returns [`Error::Poisoned`]. A failed read fails only its own call. A call that
    /// waits for the log gets this error too if the call that writes the log is dropped.
    Io(crate::io::Error),
    /// The device does not hold a store of this configuration.
    NotAStore(&'static str),
    /// The configuration is not usable.
    BadConfig(&'static str),
    /// A write or a checkpoint failed earlier, a call was dropped while it wrote the log, or the future of a checkpoint
    /// was dropped after it started to write (see [`Store::checkpoint`]). The store must be opened again.
    Poisoned,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::KeyTooLong { len, max } => write!(f, "key of {len} bytes, at most {max}"),
            Error::EntryTooLarge { len, max } => {
                write!(f, "key plus value of {len} bytes, at most {max}")
            }
            Error::BatchTooLarge => {
                f.write_str("the batch is too large for the cache or for one log unit, or has 4 GiB or more")
            }
            Error::BadBatch(m) => write!(f, "bad batch: {m}"),
            Error::NoSpace => f.write_str("no space left on the device"),
            Error::LogFull => f.write_str("the batch does not fit in the log"),
            Error::Corrupt(m) => write!(f, "corrupt: {m}"),
            Error::Io(e) => write!(f, "{e}"),
            Error::NotAStore(m) => write!(f, "not a store: {m}"),
            Error::BadConfig(m) => write!(f, "bad configuration: {m}"),
            Error::Poisoned => f.write_str("a write or a checkpoint failed earlier; open the store again"),
        }
    }
}

impl std::error::Error for Error {}

impl From<crate::tree::Error> for Error {
    fn from(e: crate::tree::Error) -> Self {
        use crate::tree::Error as T;
        match e {
            T::KeyTooLong { len, max } => Error::KeyTooLong { len, max },
            T::EntryTooLarge { len, max } => Error::EntryTooLarge { len, max },
            T::BatchTooLarge => Error::BatchTooLarge,
            T::NoSpace => Error::NoSpace,
            T::Io(e) => Error::Io(e),
            T::Corrupt(m) => Error::Corrupt(m),
            T::BadBatch(m) => Error::BadBatch(m),
            T::BadConfig(m) => Error::BadConfig(m),
            T::Poisoned => Error::Poisoned,
        }
    }
}

impl From<crate::wal::Error> for Error {
    fn from(e: crate::wal::Error) -> Self {
        use crate::wal::Error as W;
        match e {
            W::Io(e) => Error::Io(e),
            W::Full => Error::LogFull,
            W::TooLarge { .. } => Error::BatchTooLarge,
            W::BadDevice(m) => Error::BadConfig(m),
            W::Corrupt(m) => Error::Corrupt(m),
        }
    }
}

/// An error of the tree while it replays a log record. Each batch in the log was applied once already, so what
/// the tree refuses now is not the batch's fault: a record that is not a batch is damage, and a batch too large for
/// the cache means the cache is smaller than when it was committed.
fn in_log(e: crate::tree::Error) -> Error {
    match e {
        crate::tree::Error::BadBatch(m) => Error::Corrupt(format!("a log record is not a batch: {m}")),
        crate::tree::Error::BatchTooLarge => {
            Error::BadConfig("cache_pages is too small to replay the log: open with the cache it was written with")
        }
        e => e.into(),
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// How a store is set up. It must be the same at every open.
///
/// Start from [`Config::default`] and set the fields that differ: new fields may come in a minor release.
///
/// ```
/// let mut cfg = btree_kv::Config::default();
/// cfg.id = 7;
/// cfg.cache_pages = 4096;
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Config {
    /// Bytes per tree page.
    pub page_size: usize,
    /// Most tree pages to keep in memory.
    pub cache_pages: usize,
    /// Most bytes of leaf delta chains to keep in memory. A checkpoint then writes the changes of a leaf, not the
    /// whole leaf, until its chain is folded. 0 turns leaf deltas off: every changed leaf is written whole.
    pub delta_cap: usize,
    /// Device blocks of the log ring.
    pub log_blocks: u64,
    /// A number that is new for every format of the device. The log's units carry it, so units of an earlier store
    /// are not read as this one's.
    pub id: u64,
    /// [`Store::run`] makes a checkpoint when this much time passed since the last one and something changed.
    pub checkpoint_interval: Duration,
    /// [`Store::run`] makes a checkpoint when this share of the log ring is in use, in percent: 1 to 100. A greater
    /// share lets more changes of one page go into one checkpoint; recovery then replays more. [`Config::LOG_SHARE`]
    /// is the usual value.
    pub checkpoint_log_percent: u8,
    /// ... or when this share of the cache is dirty pages, in percent: 1 to 50. At half, a commit waits for a
    /// checkpoint in any case. A greater share lets more changes go into one checkpoint; more memory is then held by
    /// pages that cannot leave the cache. [`Config::DIRTY_SHARE`] is the usual value.
    pub checkpoint_dirty_percent: u8,
}

impl Default for Config {
    /// 8 KiB pages, 8 MiB of cache, 16 MiB of leaf deltas, a log of 1024 blocks (4 MiB on 4 KiB blocks), `id` 1, and
    /// the usual checkpoint triggers. Set `id` to a number of your own for each format of a device.
    fn default() -> Self {
        Config {
            page_size: 8192,
            cache_pages: 1024,
            delta_cap: 16 << 20,
            log_blocks: 1024,
            id: 1,
            checkpoint_interval: Duration::from_secs(5),
            checkpoint_log_percent: Config::LOG_SHARE,
            checkpoint_dirty_percent: Config::DIRTY_SHARE,
        }
    }
}

impl Config {
    /// The usual [`Config::checkpoint_log_percent`].
    pub const LOG_SHARE: u8 = 50;
    /// The usual [`Config::checkpoint_dirty_percent`].
    pub const DIRTY_SHARE: u8 = 25;

    /// What can be told to be wrong without a device.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::check_post(*self, r)))]
    fn check(&self) -> Result<()> {
        if !(1..=100).contains(&self.checkpoint_log_percent) {
            return Err(Error::BadConfig("checkpoint_log_percent must be 1 to 100"));
        }
        if !(1..=100 / DIRTY_LIMIT as u8).contains(&self.checkpoint_dirty_percent) {
            return Err(Error::BadConfig("checkpoint_dirty_percent must be 1 to 50"));
        }
        Ok(())
    }
}

/// A commit waits for a checkpoint when this share of the cache is dirty pages.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)] // so that the contract of `Config::check` can use it
const DIRTY_LIMIT: usize = 2;
/// How often [`Store::run`] looks.
const TICK: Duration = Duration::from_millis(10);

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SB_MAGIC: u32 = 0x564b_5442; // "BTKV"
/// Version 3: a copy of each root slot in the last two pages of the tree. Older versions are not read.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SB_VERSION: u32 = 3;
/// Bytes of the superblock that this code writes; a later one may be longer, and says so in `header_len`.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SB_LEN: usize = 128;
/// The blocks that hold the superblock and its copy.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SB_BLOCKS: u64 = 2;
/// The feature bits this code knows.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SB_COMPAT: u64 = 0;
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SB_RO_COMPAT: u64 = 0;
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SB_INCOMPAT: u64 = 0;
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SB_CRC32C: u8 = 1;

/// Where the log ring and the tree lie on the device, in blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    log: (u64, u64),
    tree: (u64, u64),
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_verify)]
impl Layout {
    /// The layout of a new store.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::of_post(geo, cfg, r)))]
    fn of(geo: Geometry, cfg: Config) -> Result<Layout> {
        cfg.check()?;
        let bs = geo.block_size as usize;
        if bs < SB_LEN || !cfg.page_size.is_multiple_of(bs) {
            return Err(Error::BadConfig("a page must be a whole number of device blocks"));
        }
        match SB_BLOCKS.checked_add(cfg.log_blocks) {
            Some(start) if start < geo.blocks => Ok(Layout {
                log: (SB_BLOCKS, cfg.log_blocks),
                tree: (start, geo.blocks - start),
            }),
            _ => Err(Error::BadConfig("the log does not leave room for the tree")),
        }
    }
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::superblock_pre(old(b), cfg) ensures proof::superblock_post(old(b), final(b), cfg, lay)))]
fn superblock(b: &mut [u8], cfg: Config, lay: Layout) {
    let block_size = b.len() as u32;
    b.fill(0);
    put_u32(b, 4, SB_MAGIC);
    put_u32(b, 8, SB_VERSION);
    put_u32(b, 12, SB_LEN as u32);
    put_u64(b, 16, cfg.id);
    put_u64(b, 24, SB_COMPAT);
    put_u64(b, 32, SB_RO_COMPAT);
    put_u64(b, 40, SB_INCOMPAT);
    put_u32(b, 48, block_size);
    put_u32(b, 52, cfg.page_size as u32);
    put_u64(b, 56, lay.log.0);
    put_u64(b, 64, lay.log.1);
    put_u64(b, 72, lay.tree.0);
    b[80] = SB_CRC32C;
    let crc = crc32c(0, &b[4..SB_LEN]);
    put_u32(b, 0, crc);
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(b), at, 4) ensures proof::put_u32_post(old(b), final(b), at, v)))]
fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(b), at, 8) ensures proof::put_u64_post(old(b), final(b), at, v)))]
fn put_u64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(b, at, 4) ensures proof::u32_post(b, at, r)))]
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(b, at, 8) ensures proof::u64_post(b, at, r)))]
fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes([
        b[at],
        b[at + 1],
        b[at + 2],
        b[at + 3],
        b[at + 4],
        b[at + 5],
        b[at + 6],
        b[at + 7],
    ])
}

/// True if `b` is a whole superblock: its checksum fits the length it states. Nothing else is looked at.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::whole_post(b, r)))]
fn superblock_whole(b: &[u8]) -> bool {
    if b.len() < SB_LEN {
        return false;
    }
    let len = u32_at(b, 12) as usize;
    u32_at(b, 4) == SB_MAGIC && (SB_LEN..=b.len()).contains(&len) && u32_at(b, 0) == crc32c(0, &b[4..len])
}

/// Read a whole superblock: the layout it gives for this device and configuration.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::whole(b) ensures proof::read_post(b, geo, cfg, r)))]
fn read_superblock(b: &[u8], geo: Geometry, cfg: Config) -> Result<Layout> {
    if u32_at(b, 8) != SB_VERSION {
        return Err(Error::NotAStore("a superblock of another version"));
    }
    // `compat` is not looked at: that is what it is for
    if u64_at(b, 32) & !SB_RO_COMPAT != 0 || u64_at(b, 40) & !SB_INCOMPAT != 0 || b[80] != SB_CRC32C {
        return Err(Error::NotAStore("the store uses a feature this code does not know"));
    }
    let same = u64_at(b, 16) == cfg.id
        && u32_at(b, 48) == geo.block_size
        && u32_at(b, 52) as usize == cfg.page_size
        && u64_at(b, 64) == cfg.log_blocks;
    if !same {
        return Err(Error::NotAStore("no superblock of this configuration"));
    }
    // the log and the tree are where the superblock says, if that is on the device
    let (log_start, log_blocks, tree_start) = (u64_at(b, 56), u64_at(b, 64), u64_at(b, 72));
    let log_fits = match log_start.checked_add(log_blocks) {
        Some(end) => end <= tree_start,
        None => false,
    };
    if log_start < SB_BLOCKS || !log_fits || tree_start >= geo.blocks {
        return Err(Error::NotAStore("the superblock does not fit the device"));
    }
    Ok(Layout {
        log: (log_start, log_blocks),
        tree: (tree_start, geo.blocks - tree_start),
    })
}

/// What a checkpoint stores in the tree's root slot: the LSN it covers and where replay starts.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::meta_written(lsn, pos, r)))]
fn encode_meta(lsn: Lsn, pos: Position) -> [u8; 28] {
    let mut m = [0; 28];
    m[0..8].copy_from_slice(&lsn.to_le_bytes());
    m[8..16].copy_from_slice(&pos.block.to_le_bytes());
    m[16..24].copy_from_slice(&pos.lsn.to_le_bytes());
    m[24..28].copy_from_slice(&pos.prev_crc.to_le_bytes());
    m
}

/// The highest LSN a checkpoint may start the log at. A store that counts from 1 never gets there, and the LSNs above
/// it are more than anyone can commit: 2^63, or 292 years at a billion commits a second.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const MAX_START_LSN: Lsn = u64::MAX / 2;

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::meta_post(m, r)))]
fn decode_meta(m: &[u8]) -> Option<(Lsn, Position)> {
    if m.len() != 28 {
        return None;
    }
    let pos = Position {
        block: u64_at(m, 8),
        lsn: u64_at(m, 16),
        prev_crc: u32_at(m, 24),
    };
    // the first LSN is 1, and opening the log takes 1 from this one
    if pos.lsn == 0 {
        return None;
    }
    // the log adds 1 for each record, and must not run out of LSNs
    if pos.lsn > MAX_START_LSN {
        return None;
    }
    Some((u64_at(m, 0), pos))
}

/// True if the replay leaves no gap after batch `ckpt`, the last one that the checkpoint holds: it starts at `start`,
/// at most one batch later, and the log ends at `last`, not before `ckpt`. `last` is `None` until the log is read.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::replay_pre(start) ensures proof::replay_post(ckpt, start, last, r)))]
fn replay_reaches(ckpt: Lsn, start: Lsn, last: Option<Lsn>) -> bool {
    start - 1 <= ckpt
        && match last {
            Some(last) => ckpt <= last,
            None => true,
        }
}

/// True if a record that finds the log full can never fit: the checkpoint covers the last batch, so another
/// checkpoint would release nothing.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::never_fits_post(checkpointed, last, r)))]
fn never_fits(checkpointed: Lsn, last: Lsn) -> bool {
    checkpointed == last
}

/// True if `used` is `percent` of `total`, or more: a checkpoint is due.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::due_post(used, total, percent, r)))]
fn due(used: u64, total: u64, percent: u8) -> bool {
    #[cfg(feature = "verify")]
    proof!(proof::share_fits(total, percent));
    // `Config::cache_pages` has no upper limit: in `u64`, its product can overflow
    u128::from(used) * 100 >= u128::from(total) * u128::from(percent)
}

/// [`due`] for a log ring with `free` of its `total` blocks free.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::log_pre(free, total) ensures proof::due_post((total - free) as u64, total, percent, r)))]
fn log_due(free: u64, total: u64, percent: u8) -> bool {
    due(total - free, total, percent)
}

/// Counters of a store since it was opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Stats {
    /// Tree pages read from the device.
    pub page_reads: u64,
    /// Bytes written by checkpoints: tree pages, bitmap pages, root slots.
    pub tree_bytes: u64,
    /// Bytes of the units written to the log, pads included. A block that is only cleared does not count.
    pub log_bytes: u64,
    /// The longest freeze step so far, in microseconds: the one step of a checkpoint that other tasks wait for.
    pub freeze_max_micros: u64,
}

/// A key-value store on the device `D`.
pub struct Store<D: Device + Clone> {
    tree: Tree<Slice<D>>,
    wal: Wal<Slice<D>>,
    /// The LSN the latest checkpoint covers.
    checkpointed: Cell<Lsn>,
    poisoned: Cell<bool>,
    cfg: Config,
    /// True while a checkpoint runs; `checkpoint_done` is notified when it ends.
    checkpointing: Cell<bool>,
    checkpoint_done: Event,
    /// Checkpoints made since the store was opened, for the calls that wait for one: it may fail.
    checkpoints: Cell<u64>,
    stopped: Cell<bool>,
    /// The caller's hook for its own state; see [`Store::set_checkpoint_hook`].
    hook: RefCell<Option<Hook>>,
}

type Hook = Box<dyn FnMut(&mut Batch, bool)>;

/// A checkpoint of the store runs. It may be dropped at any `.await`: so its end is in the `Drop`.
struct Checkpointing<'a, D: Device + Clone> {
    store: &'a Store<D>,
    /// The caller's hook: out of its place while the checkpoint may call it.
    hook: Option<Hook>,
}

impl<D: Device + Clone> Drop for Checkpointing<'_, D> {
    fn drop(&mut self) {
        let s = self.store;
        // back in its place, unless the caller set another one meanwhile
        if let Some(hook) = self.hook.take() {
            s.hook.borrow_mut().get_or_insert(hook);
        }
        // the halves of the tree's checkpoint end themselves: one that ended between them, at the log, is given up here
        s.tree.checkpoint_abort();
        if s.tree.usable().is_err() {
            s.poisoned.set(true);
        }
        s.checkpointing.set(false);
        s.checkpoint_done.notify();
    }
}

impl<D: Device + Clone> fmt::Debug for Store<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store")
            .field("tree", &self.tree)
            .field("wal", &self.wal)
            .finish_non_exhaustive()
    }
}

impl<D: Device + Clone> Store<D> {
    /// Format `dev` and return the new, empty store. Before its first write the device ends the requests of calls that
    /// were dropped ([`Device::quiesce`]).
    pub async fn create(dev: D, cfg: Config) -> Result<Self> {
        let lay = Layout::of(dev.geometry(), cfg)?;
        let tcfg = crate::tree::Config {
            page_size: cfg.page_size,
            cache_pages: cfg.cache_pages,
            delta_cap: cfg.delta_cap,
        };
        let tree_dev = Slice::new(dev.clone(), lay.tree.0, lay.tree.1).map_err(Error::Io)?;
        // before the first write: a `create` that is refused must leave an older store with its log
        Tree::check_create(tree_dev.clone(), tcfg)?;
        let log_dev = Slice::new(dev.clone(), lay.log.0, lay.log.1).map_err(Error::Io)?;
        Wal::check_create(log_dev.clone())?;
        // a write of a call that was dropped, by whoever used the device before, must not land on the new store
        dev.quiesce().await.map_err(Error::Io)?;
        // an older superblock and its copy first: until they are gone, the older store must stay whole
        let geo = log_dev.geometry();
        for block in 0..SB_BLOCKS {
            let zeroes = dev.alloc(geo.block_size as usize);
            dev.write_at(block, zeroes).await.0.map_err(Error::Io)?;
        }
        dev.sync().await.map_err(Error::Io)?;
        // until its first block is cleared, an older log of the same id could be replayed
        let wal = Wal::create(log_dev.clone(), cfg.id).await?;
        // the rest of the ring: no unit in it is older than this store. The first sync of the tree covers this.
        // All writes as long as the largest unit, the last one over a part of the one before: a device that keeps used
        // buffers by length then keeps only one, which such a unit can use again
        let step = geo.max_transfer.min(MAX_UNIT_BLOCKS) as usize;
        for block in (1..geo.blocks).step_by(step) {
            let zeroes = log_dev.alloc(step * geo.block_size as usize);
            let at = block.min(geo.blocks - step as u64);
            log_dev.write_at(at, zeroes).await.0.map_err(Error::Io)?;
        }
        let tree = Tree::create(tree_dev, tcfg).await?;
        // the first checkpoint says: nothing to replay
        tree.checkpoint(&encode_meta(0, Position::START)).await?;
        // the superblock last: a device is a store only once everything else is in place. The copy first, and
        // durable: once block 0 is there, both are.
        for block in (0..SB_BLOCKS).rev() {
            let mut sb = dev.alloc(dev.geometry().block_size as usize);
            superblock(sb.as_mut(), cfg, lay);
            dev.write_at(block, sb).await.0.map_err(Error::Io)?;
            dev.sync().await.map_err(Error::Io)?;
        }
        Ok(Store {
            tree,
            wal,
            checkpointed: Cell::new(0),
            poisoned: Cell::new(false),
            cfg,
            checkpointing: Cell::new(false),
            checkpoint_done: Event::default(),
            checkpoints: Cell::new(0),
            stopped: Cell::new(false),
            hook: RefCell::new(None),
        })
    }

    /// Open the store on `dev` and recover it: the tree of the latest checkpoint, plus every log record after it.
    ///
    /// `replay` is called for each record that is applied again, in LSN order, with the payload its batch carried.
    ///
    /// Each root slot is on the device twice, and one good copy is enough. If both copies of the newest one are damaged,
    /// the checkpoint before it is used, as long as the log still has every record after it. If not, this is
    /// [`Error::Corrupt`]. So are two valid root slots whose checkpoint
    /// numbers do not follow each other, unless a page of the older one is damaged.
    ///
    /// First the device ends the requests of calls that were dropped ([`Device::quiesce`]), such as a `commit` of a
    /// store on it before: such a write must not land on what this store writes later. Only `dev` itself knows its
    /// requests. So if you open the same file or drive as a new device, drop the old device first. `open` cannot wait
    /// for the writes of another process, also not of one that was just killed.
    ///
    /// Then the device is synced, before the first read, so a power loss cannot take away what `open` found. An error of
    /// either step is returned as [`Error::Io`]. The only writes are the last steps, and rare: a root slot that is good
    /// in one of its two pages only is written to the other one again, and a unit of the log that the log had no room
    /// for is cleared. An error of these is returned too, except that of the write to a root slot: its other page is good.
    pub async fn open(dev: D, cfg: Config, mut replay: impl FnMut(Lsn, &[u8])) -> Result<Self> {
        cfg.check()?;
        let bs = dev.geometry().block_size as usize;
        if bs < SB_LEN || !cfg.page_size.is_multiple_of(bs) {
            return Err(Error::BadConfig("a page must be a whole number of device blocks"));
        }
        // before the sync, which covers only writes that have landed
        dev.quiesce().await.map_err(Error::Io)?;
        // if only the process died, the reads below can find writes that no sync covered; a later power loss must not
        // take away what this store builds on
        dev.sync().await.map_err(Error::Io)?;
        // block 0, or its copy if block 0 is damaged or cannot be read
        let mut lay = Err(Error::NotAStore("no superblock"));
        for block in 0..SB_BLOCKS {
            let (r, got) = dev.read_at(block, dev.alloc_for_read(bs)).await;
            match r {
                Ok(()) if superblock_whole(got.as_ref()) => {
                    lay = read_superblock(got.as_ref(), dev.geometry(), cfg);
                    break;
                }
                Ok(()) => {}
                Err(e) => lay = Err(Error::Io(e)),
            }
        }
        let lay = lay?;
        let tcfg = crate::tree::Config {
            page_size: cfg.page_size,
            cache_pages: cfg.cache_pages,
            delta_cap: cfg.delta_cap,
        };
        let tree = Tree::open(
            Slice::new(dev.clone(), lay.tree.0, lay.tree.1).map_err(Error::Io)?,
            tcfg,
        )
        .await?;
        let Some((ckpt, start)) = decode_meta(&tree.meta()) else {
            return Err(Error::NotAStore("the checkpoint does not say where the log starts"));
        };
        // the batches between would be in neither the tree nor the replay
        if !replay_reaches(ckpt, start.lsn, None) {
            return Err(Error::Corrupt(format!(
                "the checkpoint holds batch {ckpt}, but replay starts at {}",
                start.lsn
            )));
        }
        // the records after the checkpoint, oldest first
        let mut records = Vec::new();
        let log_dev = Slice::new(dev, lay.log.0, lay.log.1).map_err(Error::Io)?;
        let keep = |lsn, rec: &[u8]| {
            if lsn > ckpt {
                records.push((lsn, rec.to_vec()));
            }
        };
        let wal = Wal::open(log_dev, cfg.id, start, keep).await?;
        // Both copies of the newest root slot may be damaged. That checkpoint released the log that the older one needs,
        // and new units may lie there. A crash that tore a slot released nothing.
        if tree.other_damaged()
            && let Some(lsn) = wal.later_unit().await?
        {
            return Err(Error::Corrupt(format!(
                "a root slot is damaged, and the replay from the other one ends at batch {}, but the log has a unit at {lsn}",
                wal.last_lsn()
            )));
        }
        // new batches would get LSNs the checkpoint claims to hold, and the next open would skip them
        if !replay_reaches(ckpt, start.lsn, Some(wal.last_lsn())) {
            return Err(Error::Corrupt(format!(
                "the checkpoint holds batch {ckpt}, but the log ends at {}",
                wal.last_lsn()
            )));
        }
        for (lsn, rec) in &records {
            let (payload, ops) = crate::tree::decode(rec).map_err(in_log)?;
            replay(*lsn, payload);
            tree.apply_if(ops, || true).await.map_err(in_log)?;
        }
        // after the last check: a store that is refused is left as it was. Before the first commit: it can go over the
        // log that the older root slot needs, and then one bad page more would lose the newest checkpoint.
        tree.repair_slot().await?;
        // Before the first checkpoint: it releases units, and the next open could then replay a batch that this one did
        // not have.
        wal.clear_left_out().await.map_err(Error::Io)?;
        Ok(Store {
            tree,
            wal,
            checkpointed: Cell::new(ckpt),
            poisoned: Cell::new(false),
            cfg,
            checkpointing: Cell::new(false),
            checkpoint_done: Event::default(),
            checkpoints: Cell::new(0),
            stopped: Cell::new(false),
            hook: RefCell::new(None),
        })
    }

    fn usable(&self) -> Result<()> {
        // the log fails with no call of the store to note it, if a commit is dropped while it writes
        if self.poisoned.get() || self.wal.failed() {
            Err(Error::Poisoned)
        } else {
            Ok(())
        }
    }

    /// Run `r` through: an error from a write poisons the store.
    fn or_poison<T>(&self, r: Result<T>) -> Result<T> {
        if r.is_err() {
            self.poisoned.set(true);
        }
        r
    }

    // ------------------------------------------------------------ writes

    /// A new, empty batch. `payload`: opaque bytes that come back in the replay hook if the batch is replayed.
    pub fn batch(&self, payload: &[u8]) -> Batch {
        Batch::with_payload(payload)
    }

    /// Apply `batch` and make it durable. Returns its LSN.
    ///
    /// The batch is visible to other tasks from the moment it is applied, which is before this call returns.
    ///
    /// When the log is full or too many pages are dirty, the call waits for a checkpoint to make room. It never
    /// fails for that reason, unless the batch is larger than the log can ever hold. If that checkpoint fails, the call
    /// returns its error, and the batch is not applied.
    ///
    /// Do not drop the call before it returns, as a timeout does. The batch may be applied or not, and if the call was
    /// writing the log, nobody knows what of the batch is on the device: the store is poisoned, as after a failed write.
    /// Open the store again: it then has every batch whose commit returned, and may have this one. [`Store::open`] says
    /// what holds for a write that the device still has. If the call is dropped while it makes a checkpoint, the store
    /// can be poisoned too; see [`Store::checkpoint`].
    pub async fn commit(&self, batch: Batch) -> Result<Lsn> {
        self.commit_with(batch, |_| ()).await
    }

    /// Like [`Store::commit`]. `at_apply` runs in the step that applies the batch and gives it its LSN.
    ///
    /// A caller with state of its own that follows the batches (see [`Store::set_checkpoint_hook`]) changes that
    /// state here and nowhere else. Then a checkpoint, which asks for the state in the step it starts, gets exactly
    /// the state of the batches it holds. Before the call is too early: the call may wait, and a checkpoint may run
    /// in between. After the call is too late: the batch is in the tree from that step on.
    pub async fn commit_with(&self, batch: Batch, at_apply: impl FnOnce(Lsn)) -> Result<Lsn> {
        let len = batch.as_bytes().len();
        loop {
            self.usable()?;
            let ops = batch.ops()?;
            if self.tree.dirty_pages() >= self.cfg.cache_pages / DIRTY_LIMIT {
                self.checkpoint().await?;
                continue;
            }
            // the log must have room in the very step that applies: afterwards it is too late to refuse
            if self.tree.apply_if(ops, || self.wal.check_room(len).is_ok()).await? {
                break;
            }
            match self.wal.check_room(len) {
                Ok(()) => {}
                Err(crate::wal::Error::Full) if never_fits(self.checkpointed.get(), self.wal.last_lsn()) => {
                    return Err(Error::LogFull);
                }
                Err(crate::wal::Error::Full) => self.checkpoint().await?,
                Err(e) => return Err(e.into()),
            }
        }
        // no await since the batch was applied: its place in the log is its place in the order of changes
        let lsn = self.or_poison(self.wal.append(batch.into_bytes()).map_err(Error::from))?;
        at_apply(lsn);
        self.or_poison(self.wal.durable(lsn).await.map_err(Error::from))?;
        Ok(lsn)
    }

    /// Apply `batch` to the tree without a log record. Its payload is not used.
    ///
    /// Only for state that the caller can build again from the log: after a crash these changes are gone unless a
    /// checkpoint wrote them. A caller with much state to bring up to date can put most of it this way, in parts,
    /// before a checkpoint, and leave little for its hook.
    ///
    /// A batch of 4 GiB or more is refused with [`Error::BatchTooLarge`]: nothing changed, and the store works on.
    pub async fn apply_unlogged(&self, batch: &Batch) -> Result<()> {
        self.usable()?;
        // outside `or_poison`: nothing was read or changed
        let ops = batch.ops()?;
        self.or_poison(self.tree.apply_if(ops, || true).await.map(drop).map_err(Error::from))
    }

    /// Set the hook that every checkpoint calls for the caller's own state.
    ///
    /// Use it for state that must match the tree at a checkpoint and is not logged by itself, such as an allocator's
    /// map kept as keys. The rules:
    ///
    /// - The state is a function of the batches: it changes only in `at_apply` of [`Store::commit_with`].
    /// - The hook fills the batch with puts and deletes that bring the state in the tree up to date. They are applied
    ///   in the step that starts the checkpoint and are not logged.
    /// - The hook can be asked several times for one checkpoint. `true` means: the checkpoint has not started since
    ///   your last answer; give those changes again, with whatever changed since.
    /// - After a crash, the tree holds the state as of the checkpoint, and the replay hook of [`Store::open`] gets
    ///   every later batch: the caller reads the state and applies those payloads to it.
    /// - A batch of 4 GiB or more is not applied: the checkpoint fails with [`Error::BatchTooLarge`], and the store
    ///   works on. The next checkpoint asks with `true`, also a hook that was set in between. A batch that touches too
    ///   many pages gives the same error, but poisons the store.
    ///
    /// The hook must not call the store.
    pub fn set_checkpoint_hook(&self, hook: impl FnMut(&mut Batch, bool) + 'static) {
        *self.hook.borrow_mut() = Some(Box::new(hook));
    }

    /// Return when the batch with this LSN, and every batch before it, is durable.
    ///
    /// If this call is dropped while it writes the log, the store is poisoned, as for [`Store::commit`].
    pub async fn durable(&self, lsn: Lsn) -> Result<()> {
        self.usable()?;
        self.or_poison(self.wal.durable(lsn).await.map_err(Error::from))
    }

    /// The LSN of the latest batch applied; 0 if there is none.
    pub fn last_lsn(&self) -> Lsn {
        self.wal.last_lsn()
    }

    /// Make the tree durable up to the latest batch, and let the log forget everything up to it.
    ///
    /// Reads and commits go on while a checkpoint runs. If one is running already, this call waits for it and
    /// returns: a caller that needs more looks again. If that one refused the hook's batch, this call makes its own.
    ///
    /// Do not drop the future before it ends, such as by a timeout: once the checkpoint has started to write, that
    /// poisons the store. No commit that returned `Ok` is lost, but the store must be opened again; [`Store::open`] says
    /// what holds for a write that the device still has. If the checkpoint had not started to write, the store works on.
    ///
    /// Fails with [`Error::BatchTooLarge`] if the hook's batch has 4 GiB or more; see [`Store::set_checkpoint_hook`].
    pub async fn checkpoint(&self) -> Result<()> {
        self.usable()?;
        let before = self.checkpoints.get();
        while self.checkpointing.replace(true) {
            self.checkpoint_done.wait().await;
            self.usable()?;
            if self.checkpoints.get() > before {
                return Ok(());
            }
            // the one this call waited for did not start, because of the hook's batch or a drop: make one here
        }
        let mut running = Checkpointing {
            store: self,
            hook: self.hook.borrow_mut().take(),
        };
        self.checkpoint_now(&mut running.hook).await
    }

    async fn checkpoint_now(&self, hook: &mut Option<Hook>) -> Result<()> {
        // the last batch in the tree the checkpoint writes: noted in the step that freezes the tree
        let frozen = Cell::new(0);
        let ask = |batch: &mut Batch, again: bool| {
            if let Some(hook) = hook.as_mut() {
                hook(batch, again)
            }
        };
        let begin = self
            .tree
            .checkpoint_begin_with(ask, || frozen.set(self.wal.last_lsn()))
            .await;
        if !self.or_poison(begin.map_err(Error::from))? {
            // the hook's batch: nothing of it was read, and no checkpoint started
            return Err(Error::BatchTooLarge);
        }
        let lsn = frozen.get();
        // the log first: the checkpoint must never be ahead of the log
        self.or_poison(self.wal.durable(lsn).await.map_err(Error::from))?;
        let start = self.wal.position_after(lsn);
        // open would refuse this checkpoint; the one before it still reaches every commit
        if start.lsn > MAX_START_LSN {
            return self.or_poison(Err(Error::Corrupt("the log is out of LSNs".into())));
        }
        self.or_poison(
            self.tree
                .checkpoint_end(&encode_meta(lsn, start))
                .await
                .map_err(Error::from),
        )?;
        self.checkpointed.set(lsn);
        self.checkpoints.set(self.checkpoints.get() + 1);
        self.wal.release(start);
        Ok(())
    }

    /// True when a checkpoint is worth making now: the share of the log in use, or the share of the cache that is
    /// dirty, reached what [`Config`] says.
    fn wants_checkpoint(&self) -> bool {
        let log_due = log_due(
            self.wal.free_blocks(),
            self.cfg.log_blocks,
            self.cfg.checkpoint_log_percent,
        );
        let dirty_due = due(
            self.tree.dirty_pages() as u64,
            self.cfg.cache_pages as u64,
            self.cfg.checkpoint_dirty_percent,
        );
        self.wal.last_lsn() > self.checkpointed.get() && (log_due || dirty_due)
    }

    /// The background work of the store: checkpoints when they are due. The caller spawns this on its executor; the
    /// store itself never spawns anything. It returns after [`Store::stop`], or when the store fails. A checkpoint that
    /// refuses the batch of the hook is no such failure: `run` tries again when the next one is due.
    ///
    /// A checkpoint is due when `checkpoint_log_percent` of the log ring is in use, when `checkpoint_dirty_percent`
    /// of the cache is dirty pages, or when `checkpoint_interval` passed since the last one and something changed.
    /// The first bounds recovery time.
    ///
    /// End it with [`Store::stop`]. If its future is dropped during a checkpoint, the store can be poisoned; see
    /// [`Store::checkpoint`].
    pub async fn run<C: Clock>(&self, clock: &C) {
        let mut last = clock.now();
        while !self.stopped.get() {
            clock.sleep(TICK).await;
            let changed = self.wal.last_lsn() > self.checkpointed.get();
            let timed = changed && clock.now() - last >= self.cfg.checkpoint_interval;
            if self.wants_checkpoint() || timed {
                if self.checkpoint().await.is_err() && self.usable().is_err() {
                    return;
                }
                last = clock.now();
            }
        }
    }

    /// Make [`Store::run`] return.
    pub fn stop(&self) {
        self.stopped.set(true);
    }

    /// What the store read and wrote so far.
    pub fn stats(&self) -> Stats {
        let (reads, writes) = self.tree.io_counts();
        Stats {
            page_reads: reads,
            tree_bytes: writes * self.cfg.page_size as u64,
            log_bytes: self.wal.bytes_written(),
            freeze_max_micros: self.tree.freeze_max().as_micros() as u64,
        }
    }

    /// Delta pages on the device, bytes of delta chains in memory, and chains that could not be folded.
    pub fn delta_stats(&self) -> (usize, usize, u64) {
        let (pages, bytes) = self.tree.delta_stats();
        (pages, bytes, self.tree.fold_skipped())
    }

    /// Tree pages of the device that are free.
    pub fn free_pages(&self) -> u64 {
        self.tree.free_pages()
    }

    /// Number of dirty tree pages in memory.
    pub fn dirty_pages(&self) -> usize {
        self.tree.dirty_pages()
    }

    /// The LSN the latest checkpoint covers.
    pub fn checkpointed_lsn(&self) -> Lsn {
        self.checkpointed.get()
    }

    // ------------------------------------------------------------ reads

    /// Call `f` with the value of `key`, in place. `None`: there is no such key. `f` must not call the store.
    pub async fn get_with<R>(&self, key: &[u8], f: impl FnOnce(&[u8]) -> R) -> Result<Option<R>> {
        self.usable()?;
        Ok(self.tree.get_with(key, f).await?)
    }

    /// A copy of the value of `key`.
    pub async fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.get_with(key, <[u8]>::to_vec).await
    }

    /// Call `f` with the greatest entry whose key is at most `key`, in place. `f` must not call the store.
    pub async fn get_le_with<R>(&self, key: &[u8], f: impl FnOnce(&[u8], &[u8]) -> R) -> Result<Option<R>> {
        self.usable()?;
        Ok(self.tree.get_le_with(key, f).await?)
    }

    /// Deliver the entries from the cursor on, in key order, until the range ends or `f` breaks. `f` must not call
    /// the store.
    pub async fn scan(&self, cur: &mut Cursor, f: impl FnMut(&[u8], &[u8]) -> ControlFlow<()>) -> Result<()> {
        self.usable()?;
        Ok(self.tree.scan(cur, f).await?)
    }

    /// Walk the whole tree and check it. Returns the number of keys.
    pub async fn check(&self) -> Result<usize> {
        self.usable()?;
        Ok(self.tree.check().await?)
    }

    /// Blocks of the log ring that are free.
    pub fn log_free_blocks(&self) -> u64 {
        self.wal.free_blocks()
    }
}

#[cfg(test)]
mod tests;
