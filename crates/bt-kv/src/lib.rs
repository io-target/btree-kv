//! A key-value store: a B+tree, a log, and the rules that join them.
//!
//! ```text
//! one device:   | superblock | log ring ............ | tree: slot A | slot B | pages ... |
//! ```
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

use bt_io::{Clock, Device, Event, Slice, crc32c};
use bt_tree::{Batch, Cursor, Tree};
use bt_wal::{Lsn, Position, Wal};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::ops::ControlFlow;
use std::time::Duration;

pub use bt_tree::{Batch as WriteBatch, Cursor as ScanCursor};

/// Why a store call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The tree failed. See [`bt_tree::Error`].
    Tree(bt_tree::Error),
    /// The log failed. See [`bt_wal::Error`].
    Log(bt_wal::Error),
    /// The device failed.
    Io(bt_io::Error),
    /// The device does not hold a store of this configuration.
    NotAStore(&'static str),
    /// The configuration is not usable.
    BadConfig(&'static str),
    /// A write failed earlier. The store must be opened again.
    Poisoned,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Tree(e) => write!(f, "{e}"),
            Error::Log(e) => write!(f, "{e}"),
            Error::Io(e) => write!(f, "{e}"),
            Error::NotAStore(m) => write!(f, "not a store: {m}"),
            Error::BadConfig(m) => write!(f, "bad configuration: {m}"),
            Error::Poisoned => f.write_str("a write failed earlier; open the store again"),
        }
    }
}

impl std::error::Error for Error {}

impl From<bt_tree::Error> for Error {
    fn from(e: bt_tree::Error) -> Self {
        match e {
            bt_tree::Error::Poisoned => Error::Poisoned,
            e => Error::Tree(e),
        }
    }
}

impl From<bt_wal::Error> for Error {
    fn from(e: bt_wal::Error) -> Self {
        Error::Log(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// How a store is set up. It must be the same at every open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Bytes per tree page.
    pub page_size: usize,
    /// Most tree pages to keep in memory.
    pub cache_pages: usize,
    /// Most bytes of leaf delta chains to keep in memory; 0 turns leaf deltas off. See `bt_tree::Config`.
    pub delta_cap: usize,
    /// Device blocks of the log ring.
    pub log_blocks: u64,
    /// A number that is new for every format of the device. It keeps a log of an earlier store from being replayed.
    pub id: u64,
    /// [`Store::run`] makes a checkpoint when this much time passed since the last one and something changed.
    pub checkpoint_interval: Duration,
}

/// [`Store::run`] makes a checkpoint when this share of the log ring is in use.
const LOG_TRIGGER_PERCENT: u64 = 50;
/// ... or when this share of the cache is dirty pages.
const DIRTY_TRIGGER: usize = 8;
/// A commit waits for a checkpoint when this share of the cache is dirty pages.
const DIRTY_LIMIT: usize = 2;
/// How often [`Store::run`] looks.
const TICK: Duration = Duration::from_millis(10);

const SB_MAGIC: u32 = 0x564b_5442; // "BTKV"
const SB_VERSION: u32 = 1;
const SB_LEN: usize = 40;

/// Where the log ring and the tree lie on the device, in blocks.
#[derive(Clone, Copy, Debug)]
struct Layout {
    log: (u64, u64),
    tree: (u64, u64),
}

impl Layout {
    fn of<D: Device>(dev: &D, cfg: Config) -> Result<Layout> {
        let geo = dev.geometry();
        let bs = geo.block_size as usize;
        if bs < SB_LEN || !cfg.page_size.is_multiple_of(bs) {
            return Err(Error::BadConfig("a page must be a whole number of device blocks"));
        }
        let tree_start = 1 + cfg.log_blocks;
        let Some(tree_blocks) = geo.blocks.checked_sub(tree_start).filter(|&b| b > 0) else {
            return Err(Error::BadConfig("the log does not leave room for the tree"));
        };
        Ok(Layout {
            log: (1, cfg.log_blocks),
            tree: (tree_start, tree_blocks),
        })
    }
}

fn superblock(b: &mut [u8], cfg: Config) {
    b.fill(0);
    b[4..8].copy_from_slice(&SB_MAGIC.to_le_bytes());
    b[8..12].copy_from_slice(&SB_VERSION.to_le_bytes());
    b[12..16].copy_from_slice(&(cfg.page_size as u32).to_le_bytes());
    b[16..24].copy_from_slice(&cfg.log_blocks.to_le_bytes());
    b[24..32].copy_from_slice(&cfg.id.to_le_bytes());
    let crc = crc32c(0, &b[4..SB_LEN]);
    b[0..4].copy_from_slice(&crc.to_le_bytes());
}

/// What a checkpoint stores in the tree's root slot: the LSN it covers and where replay starts.
fn encode_meta(lsn: Lsn, pos: Position) -> [u8; 28] {
    let mut m = [0; 28];
    m[0..8].copy_from_slice(&lsn.to_le_bytes());
    m[8..16].copy_from_slice(&pos.block.to_le_bytes());
    m[16..24].copy_from_slice(&pos.lsn.to_le_bytes());
    m[24..28].copy_from_slice(&pos.prev_crc.to_le_bytes());
    m
}

fn decode_meta(m: &[u8]) -> Option<(Lsn, Position)> {
    let m: &[u8; 28] = m.try_into().ok()?;
    let pos = Position {
        block: u64::from_le_bytes(m[8..16].try_into().unwrap()),
        lsn: u64::from_le_bytes(m[16..24].try_into().unwrap()),
        prev_crc: u32::from_le_bytes(m[24..28].try_into().unwrap()),
    };
    Some((u64::from_le_bytes(m[0..8].try_into().unwrap()), pos))
}

/// Counters of a store since it was opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Tree pages read from the device.
    pub page_reads: u64,
    /// Bytes written by checkpoints: tree pages, bitmap pages, root slots.
    pub tree_bytes: u64,
    /// Bytes written to the log.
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
    stopped: Cell<bool>,
    /// The caller's hook for its own state; see [`Store::set_checkpoint_hook`].
    hook: RefCell<Option<Hook>>,
}

type Hook = Box<dyn FnMut(&mut Batch, bool)>;

impl<D: Device + Clone> fmt::Debug for Store<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store")
            .field("tree", &self.tree)
            .field("wal", &self.wal)
            .finish_non_exhaustive()
    }
}

impl<D: Device + Clone> Store<D> {
    /// Format `dev` and return the new, empty store.
    pub async fn create(dev: D, cfg: Config) -> Result<Self> {
        let lay = Layout::of(&dev, cfg)?;
        let tcfg = bt_tree::Config {
            page_size: cfg.page_size,
            cache_pages: cfg.cache_pages,
            delta_cap: cfg.delta_cap,
        };
        let wal = Wal::create(
            Slice::new(dev.clone(), lay.log.0, lay.log.1).map_err(Error::Io)?,
            cfg.id,
        )?;
        let tree = Tree::create(
            Slice::new(dev.clone(), lay.tree.0, lay.tree.1).map_err(Error::Io)?,
            tcfg,
        )
        .await?;
        // the first checkpoint says: nothing to replay
        tree.checkpoint(&encode_meta(0, Position::START)).await?;
        // the superblock last: a device is a store only once everything else is in place
        let mut sb = dev.alloc(dev.geometry().block_size as usize);
        superblock(sb.as_mut(), cfg);
        dev.write_at(0, sb).await.0.map_err(Error::Io)?;
        dev.sync().await.map_err(Error::Io)?;
        Ok(Store {
            tree,
            wal,
            checkpointed: Cell::new(0),
            poisoned: Cell::new(false),
            cfg,
            checkpointing: Cell::new(false),
            checkpoint_done: Event::default(),
            stopped: Cell::new(false),
            hook: RefCell::new(None),
        })
    }

    /// Open the store on `dev` and recover it: the tree of the latest checkpoint, plus every log record after it.
    ///
    /// `replay` is called for each record that is applied again, in LSN order, with the payload its batch carried.
    pub async fn open(dev: D, cfg: Config, mut replay: impl FnMut(Lsn, &[u8])) -> Result<Self> {
        let lay = Layout::of(&dev, cfg)?;
        let bs = dev.geometry().block_size as usize;
        let (r, got) = dev.read_at(0, dev.alloc(bs)).await;
        r.map_err(Error::Io)?;
        let mut want = vec![0; bs];
        superblock(&mut want, cfg);
        if got.as_ref()[..SB_LEN] != want[..SB_LEN] {
            return Err(Error::NotAStore("no superblock of this configuration"));
        }
        let tcfg = bt_tree::Config {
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
        // the records after the checkpoint, oldest first
        let mut records = Vec::new();
        let log_dev = Slice::new(dev, lay.log.0, lay.log.1).map_err(Error::Io)?;
        let keep = |lsn, rec: &[u8]| {
            if lsn > ckpt {
                records.push((lsn, rec.to_vec()));
            }
        };
        let wal = Wal::open(log_dev, cfg.id, start, keep).await?;
        for (lsn, rec) in &records {
            let (payload, ops) = bt_tree::decode(rec)?;
            replay(*lsn, payload);
            tree.apply_if(ops, || true).await?;
        }
        Ok(Store {
            tree,
            wal,
            checkpointed: Cell::new(ckpt),
            poisoned: Cell::new(false),
            cfg,
            checkpointing: Cell::new(false),
            checkpoint_done: Event::default(),
            stopped: Cell::new(false),
            hook: RefCell::new(None),
        })
    }

    fn usable(&self) -> Result<()> {
        if self.poisoned.get() {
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
    /// fails for that reason, unless the batch is larger than the log can ever hold.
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
            if self.tree.dirty_pages() >= self.cfg.cache_pages / DIRTY_LIMIT {
                self.checkpoint().await?;
                continue;
            }
            // the log must have room in the very step that applies: afterwards it is too late to refuse
            if self
                .tree
                .apply_if(batch.ops(), || self.wal.check_room(len).is_ok())
                .await?
            {
                break;
            }
            match self.wal.check_room(len) {
                Ok(()) => {}
                // nothing to release: the record can never fit
                Err(bt_wal::Error::Full) if self.checkpointed.get() == self.wal.last_lsn() => {
                    return Err(bt_wal::Error::Full.into());
                }
                Err(bt_wal::Error::Full) => self.checkpoint().await?,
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
    pub async fn apply_unlogged(&self, batch: &Batch) -> Result<()> {
        self.usable()?;
        self.or_poison(self.tree.apply(batch).await.map_err(Error::from))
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
    ///
    /// The hook must not call the store.
    pub fn set_checkpoint_hook(&self, hook: impl FnMut(&mut Batch, bool) + 'static) {
        *self.hook.borrow_mut() = Some(Box::new(hook));
    }

    /// Return when the batch with this LSN, and every batch before it, is durable.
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
    /// returns: a caller that needs more looks again.
    pub async fn checkpoint(&self) -> Result<()> {
        self.usable()?;
        if self.checkpointing.replace(true) {
            self.checkpoint_done.wait().await;
            return self.usable();
        }
        let r = self.checkpoint_now().await;
        self.checkpointing.set(false);
        self.checkpoint_done.notify();
        r
    }

    async fn checkpoint_now(&self) -> Result<()> {
        // the last batch in the tree the checkpoint writes: noted in the step that freezes the tree
        let frozen = Cell::new(0);
        // the hook is out of its place while the checkpoint may call it
        let mut hook = self.hook.borrow_mut().take();
        let ask = |batch: &mut Batch, again: bool| {
            if let Some(hook) = hook.as_mut() {
                hook(batch, again)
            }
        };
        let begin = self
            .tree
            .checkpoint_begin_with(ask, || frozen.set(self.wal.last_lsn()))
            .await;
        // back in its place, unless the caller set another one meanwhile
        if let Some(hook) = hook {
            self.hook.borrow_mut().get_or_insert(hook);
        }
        self.or_poison(begin.map_err(Error::from))?;
        let lsn = frozen.get();
        // the log first: the checkpoint must never be ahead of the log
        if let Err(e) = self.wal.durable(lsn).await {
            self.tree.checkpoint_abort();
            return self.or_poison(Err(e.into()));
        }
        let start = self.wal.position_after(lsn);
        self.or_poison(
            self.tree
                .checkpoint_end(&encode_meta(lsn, start))
                .await
                .map_err(Error::from),
        )?;
        self.checkpointed.set(lsn);
        self.wal.release(start);
        Ok(())
    }

    /// True when a checkpoint is worth making now: the log is half full, or an eighth of the cache is dirty.
    fn wants_checkpoint(&self) -> bool {
        let log_used = self.cfg.log_blocks - self.wal.free_blocks();
        self.wal.last_lsn() > self.checkpointed.get()
            && (log_used * 100 >= self.cfg.log_blocks * LOG_TRIGGER_PERCENT
                || self.tree.dirty_pages() >= self.cfg.cache_pages / DIRTY_TRIGGER)
    }

    /// The background work of the store: checkpoints when they are due. The caller spawns this on its executor; the
    /// store itself never spawns anything. It returns after [`Store::stop`], or when the store fails.
    ///
    /// A checkpoint is due when the log ring is half full, when an eighth of the cache is dirty pages, or when
    /// `checkpoint_interval` passed since the last one and something changed. The first bounds recovery time.
    pub async fn run<C: Clock>(&self, clock: &C) {
        let mut last = clock.now();
        while !self.stopped.get() {
            clock.sleep(TICK).await;
            let changed = self.wal.last_lsn() > self.checkpointed.get();
            let timed = changed && clock.now() - last >= self.cfg.checkpoint_interval;
            if self.wants_checkpoint() || timed {
                if self.checkpoint().await.is_err() {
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
        Ok(self.tree.check().await?)
    }

    /// Blocks of the log ring that are free.
    pub fn log_free_blocks(&self) -> u64 {
        self.wal.free_blocks()
    }
}

#[cfg(test)]
mod tests;
