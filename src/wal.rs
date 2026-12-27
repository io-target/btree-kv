//! A write-ahead log: a ring of opaque records on a device.
//!
//! The log knows nothing about what a record means. A caller appends bytes and gets an LSN, waits until an LSN is
//! durable, and after a restart gets the records back in order.
//!
//! ```text
//! the ring:     | unit | unit | unit | ......free...... | unit | unit |
//!                               head ^            tail ^
//!
//! a unit:       header (40 bytes) | record | record | ... | padding to a whole block
//! header:       0 crc u32 | 4 magic u32 | 8 log id u64 | 16 first lsn u64 | 24 records u32 | 28 bytes u32
//!               32 crc of the unit before u32 | 36 flags u32
//! a record:     length u32 | bytes
//! ```
//!
//! * A unit is one device write. Its checksum covers the header and the records, so a torn unit is not a unit. The
//!   first write after a replay that ended at one clears its header: the next unit must not make it whole.
//! * Units are chained: each holds the checksum of the unit before it and the LSN it starts at. Replay follows the
//!   chain and stops at the first block that is not the next unit. Old bytes in the ring can never be taken for it.
//! * A unit never wraps around the end of the ring. If it does not fit there, a pad unit fills the rest and the unit
//!   goes to block 0, once the pad unit is durable.
//! * **Group commit.** One unit is written at a time. Records appended meanwhile wait and go out together in the next
//!   unit.

use crate::io::{Device, Event, Geometry, crc32c};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
mod proof;
#[cfg(feature = "verify")]
mod trusted;

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const MAGIC: u32 = 0x5557_5442; // "BTWU"
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const HDR: usize = 40;
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const PAD: u32 = 1;
/// Most blocks of one unit.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub const MAX_UNIT_BLOCKS: u32 = 64;

/// The number of a record: 1 for the first record ever appended, then counting up.
pub type Lsn = u64;

/// Why a log call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The device failed. The log accepts nothing more.
    Io(crate::io::Error),
    /// The ring has no room: release old units first.
    Full,
    /// The record is larger than one unit can hold.
    TooLarge { len: usize, max: usize },
    /// The device is too small or its blocks are too small for a log.
    BadDevice(&'static str),
    /// Two reads of the same blocks do not agree on what is there.
    Corrupt(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Full => f.write_str("the log is full"),
            Error::TooLarge { len, max } => write!(f, "record of {len} bytes, at most {max}"),
            Error::BadDevice(m) => write!(f, "bad log device: {m}"),
            Error::Corrupt(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// A place in the log where replay can start: the start of a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    /// The block where the unit starts.
    pub block: u64,
    /// The LSN of its first record.
    pub lsn: Lsn,
    /// The checksum of the unit before it.
    pub prev_crc: u32,
}

impl Position {
    /// The start of a new log.
    pub const START: Position = Position {
        block: 0,
        lsn: 1,
        prev_crc: 0,
    };
}

/// A unit that is in the ring.
#[derive(Clone, Copy, Debug)]
struct Unit {
    at: Position,
    blocks: u64,
    /// LSN of its last record; `at.lsn - 1` for a pad unit.
    last: Lsn,
}

/// The block and the bytes of a pad unit still to write.
type Pad<B> = (u64, B);

/// Records that will go out as one unit.
#[derive(Debug)]
struct Group {
    first: Lsn,
    records: Vec<Vec<u8>>,
    bytes: usize,
}

/// The sizes of a log, fixed when it is opened.
#[derive(Clone, Copy, Debug)]
struct Shape {
    /// Bytes of a block.
    bs: usize,
    /// Blocks of the ring.
    blocks: u64,
    /// Most bytes of records in one unit.
    max_unit: usize,
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_verify)]
impl Shape {
    /// The sizes of a log on a device of this geometry, or why it cannot hold one.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::of_pre(geo) ensures proof::of_post(geo, r)))]
    fn of(geo: Geometry) -> Result<Shape> {
        let bs = geo.block_size as usize;
        if bs < 512 {
            return Err(Error::BadDevice("blocks of at least 512 bytes are needed"));
        }
        if geo.max_transfer == 0 {
            return Err(Error::BadDevice("a transfer must hold at least one block"));
        }
        let unit_blocks = MAX_UNIT_BLOCKS.min(geo.max_transfer);
        if geo.blocks < 4 * u64::from(unit_blocks) {
            return Err(Error::BadDevice("the ring must hold at least four units"));
        }
        #[cfg(feature = "verify")]
        proof!(proof::unit_bytes(unit_blocks, bs));
        Ok(Shape {
            bs,
            blocks: geo.blocks,
            max_unit: unit_blocks as usize * bs - HDR,
        })
    }

    /// Largest record this log takes.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::shape_ok(self) ensures proof::max_record_post(self, r)))]
    fn max_record(&self) -> usize {
        self.max_unit - 4
    }

    /// Blocks of a unit that holds `bytes` bytes of records.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::unit_blocks_pre(self, bytes) ensures proof::unit_blocks_post(self, bytes, r)))]
    fn unit_blocks(&self, bytes: usize) -> u64 {
        (HDR + bytes).div_ceil(self.bs) as u64
    }

    /// Check the header in `b`, the first block of a unit of log `id` expected at `at`, and return how many blocks the
    /// unit covers.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::check_header_pre(self, b, at) ensures proof::check_header_post(self, id, b, at, r)))]
    fn check_header(&self, id: u64, b: &[u8], at: Position) -> Option<u64> {
        let (bytes, flags) = (u32_at(b, 28) as usize, u32_at(b, 36));
        let ours = u32_at(b, 4) == MAGIC && u64_at(b, 8) == id;
        let next = u64_at(b, 16) == at.lsn && u32_at(b, 32) == at.prev_crc;
        if !ours || !next || bytes > self.max_unit {
            return None;
        }
        let to_end = self.blocks - at.block;
        if flags & PAD != 0 {
            let empty = bytes == 0 && u32_at(b, 24) == 0;
            return if empty { Some(to_end) } else { None };
        }
        let blocks = self.unit_blocks(bytes);
        if blocks <= to_end { Some(blocks) } else { None }
    }

    /// Where the unit after `unit` starts.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::after_pre(self, unit) ensures proof::after_post(self, unit, crc, r)))]
    fn after(&self, unit: &Unit, crc: u32) -> Position {
        Position {
            block: (unit.at.block + unit.blocks) % self.blocks,
            lsn: unit.last + 1,
            prev_crc: crc,
        }
    }

    /// The unit of log `id` in `b`, if that is a whole unit of `blocks` blocks expected at `at`.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::check_unit_pre(self, b, at, blocks) ensures proof::check_unit_post(self, id, b, at, blocks, r)))]
    fn check_unit(&self, id: u64, b: &[u8], at: Position, blocks: u64) -> Option<Unit> {
        // a device can give another header than in the first read: `bytes` must still fit the buffer
        if self.check_header(id, b, at) != Some(blocks) {
            return None;
        }
        #[cfg(feature = "verify")]
        proof!(proof::header_is_enough(self, id, b, at, blocks));
        let (records, bytes) = (u64::from(u32_at(b, 24)), u32_at(b, 28) as usize);
        if u32_at(b, 0) != crc32c(0, &b[4..HDR + bytes]) {
            return None;
        }
        // the records must fill the unit exactly
        let mut rest = &b[HDR..HDR + bytes];
        for _ in 0..records {
            if rest.len() < 4 || rest.len() - 4 < u32_at(rest, 0) as usize {
                return None;
            }
            rest = &rest[4 + u32_at(rest, 0) as usize..];
        }
        if !rest.is_empty() {
            return None;
        }
        // an LSN that does not fit is not one of this log
        let last = at.lsn.checked_add(records)?.checked_sub(1)?;
        Some(Unit { at, blocks, last })
    }
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_verify)]
impl State {
    /// A log with no unit in the ring, where the next unit goes to `at`.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::new_pre(at) ensures proof::new_post(at, r)))]
    fn new(at: Position) -> State {
        State {
            units: VecDeque::new(),
            used: 0,
            head: at,
            groups: VecDeque::new(),
            next_lsn: at.lsn,
            durable: at.lsn - 1,
            writing: false,
            failed: None,
            written: 0,
        }
    }

    /// Add a unit that the replay found at the head, with its checksum. False: the ring has no room for it.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::replayed_pre(old(self), shape, unit) ensures proof::replayed_post(old(self), final(self), shape, unit, crc, r)))]
    fn replayed(&mut self, shape: &Shape, unit: Unit, crc: u32) -> bool {
        if unit.blocks > shape.blocks - self.used {
            return false;
        }
        self.head = shape.after(&unit, crc);
        self.next_lsn = self.head.lsn;
        self.durable = unit.last;
        self.push(unit);
        true
    }

    /// Add a unit at the end of the ring.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::push_pre(old(self), unit) ensures proof::push_post(old(self), final(self), unit)))]
    fn push(&mut self, unit: Unit) {
        self.used += unit.blocks;
        self.units.push_back(unit);
        #[cfg(feature = "verify")]
        proof!(proof::push_keeps(old(self), self, unit));
    }

    /// Blocks the waiting records need in the worst case (a pad before each unit), if a record joins that takes `len`
    /// bytes of its unit.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::needed_pre(self, shape, len) ensures proof::needed_post(self, shape, len, r)))]
    fn needed(&self, shape: &Shape, len: usize) -> u64 {
        let mut need = 0;
        #[cfg_attr(verus_only, vstd::prelude::verus_spec(it => invariant proof::summed(self, shape, len, it.index@, need)))]
        for g in self.groups.iter() {
            need += 2 * shape.unit_blocks(g.bytes);
        }
        let n = self.groups.len();
        if n > 0 && self.groups[n - 1].bytes + len <= shape.max_unit {
            // the record joins the last group
            let bytes = self.groups[n - 1].bytes;
            need - 2 * shape.unit_blocks(bytes) + 2 * shape.unit_blocks(bytes + len)
        } else {
            need + 2 * shape.unit_blocks(len)
        }
    }

    /// Is there room for a record of `len` bytes?
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::check_room_pre(self, shape) ensures proof::check_room_post(self, shape, len, r)))]
    fn check_room(&self, shape: &Shape, len: usize) -> Result<()> {
        if len > shape.max_record() {
            return Err(Error::TooLarge {
                len,
                max: shape.max_record(),
            });
        }
        if self.used + self.needed(shape, 4 + len) > shape.blocks {
            Err(Error::Full)
        } else {
            Ok(())
        }
    }

    /// Add a record that [`State::check_room`] took and return its LSN.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::append_pre(old(self), shape, record) ensures proof::append_post(old(self), final(self), shape, record, r)))]
    fn append(&mut self, shape: &Shape, record: Vec<u8>) -> Lsn {
        let len = 4 + record.len();
        let lsn = self.next_lsn;
        let n = self.groups.len();
        if n > 0 && self.groups[n - 1].bytes + len <= shape.max_unit {
            let group = &mut self.groups[n - 1];
            group.bytes += len;
            group.records.push(record);
        } else {
            self.groups.push_back(Group {
                first: lsn,
                records: vec![record],
                bytes: len,
            });
        }
        self.next_lsn += 1;
        #[cfg(feature = "verify")]
        proof!(proof::append_keeps(old(self), self, shape, record, lsn));
        lsn
    }

    /// Take the oldest waiting group to write it. Returns it, the blocks of its unit, and whether that unit does not
    /// fit before the end of the ring: then a pad unit goes first.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::next_group_pre(old(self), shape) ensures proof::next_group_post(old(self), final(self), shape, r)))]
    fn next_group(&mut self, shape: &Shape) -> (Group, u64, bool) {
        let group = self
            .groups
            .pop_front()
            .expect("a record above the durable LSN is waiting");
        self.writing = true;
        let blocks = shape.unit_blocks(group.bytes);
        let wraps = blocks > shape.blocks - self.head.block;
        #[cfg(feature = "verify")]
        proof!(proof::next_group_keeps(old(self), self, shape, (group, blocks, wraps)));
        (group, blocks, wraps)
    }

    /// Put a pad unit at the head: it takes the rest of the ring. `b` is its first block, the only one written.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::put_pad_pre(old(self), shape, old(b)) ensures proof::put_pad_post(old(self), final(self), shape, id, old(b), final(b))))]
    fn put_pad(&mut self, shape: &Shape, id: u64, b: &mut [u8]) {
        let unit = Unit {
            at: self.head,
            blocks: shape.blocks - self.head.block,
            last: self.head.lsn - 1,
        };
        let crc = encode(id, b, &unit, PAD, &[]);
        self.head = shape.after(&unit, crc);
        self.written += 1;
        self.push(unit);
    }

    /// Put the unit of `group` at the head. `b` is its `blocks` blocks.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::put_unit_pre(old(self), shape, old(b), group, blocks) ensures proof::put_unit_post(old(self), final(self), shape, id, old(b), final(b), group, blocks, r)))]
    fn put_unit(&mut self, shape: &Shape, id: u64, b: &mut [u8], group: &Group, blocks: u64) -> Unit {
        let unit = Unit {
            at: self.head,
            blocks,
            last: group.first + group.records.len() as u64 - 1,
        };
        debug_assert_eq!(unit.at.lsn, group.first);
        let crc = encode(id, b, &unit, 0, &group.records);
        self.head = shape.after(&unit, crc);
        self.written += blocks;
        // in the ring from now on, so that a position taken during the write does not skip it
        self.push(unit);
        unit
    }

    /// Where the unit that holds record `lsn + 1` starts, or the head if that record is not in the ring yet.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::position_after_post(self, r)))]
    fn position_after(&self, lsn: Lsn) -> Position {
        for u in self.units.iter() {
            if u.last > lsn {
                return u.at;
            }
        }
        self.head
    }

    /// Give the units before `pos` back to the ring.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::counted(old(self)) ensures proof::release_post(old(self), final(self))))]
    fn release(&mut self, pos: Position) {
        #[cfg_attr(verus_only, vstd::prelude::verus_spec(it => invariant proof::releasing(old(self), self) invariant_except_break proof::released(old(self), self, it.index@)))]
        for _ in 0..self.units.len() {
            if self.units[0].at == pos {
                break;
            }
            self.used -= self.units[0].blocks;
            self.units.pop_front();
        }
        #[cfg(feature = "verify")]
        proof!(proof::release_keeps(old(self), self));
    }
}

#[derive(Debug)]
struct State {
    /// Units in the ring, oldest first.
    units: VecDeque<Unit>,
    /// Blocks of all units in the ring: kept as a sum, because every append asks for it.
    used: u64,
    /// Where the next unit goes, and how it chains.
    head: Position,
    /// Records not yet written, oldest group first. Only the last group still takes records.
    groups: VecDeque<Group>,
    next_lsn: Lsn,
    durable: Lsn,
    writing: bool,
    failed: Option<Error>,
    /// Blocks written so far.
    written: u64,
}

/// A write-ahead log on the device `D`.
pub struct Wal<D: Device> {
    dev: D,
    id: u64,
    shape: Shape,
    st: RefCell<State>,
    /// The block of a torn unit, or of one that the ring has no room for, where the replay ended, until it
    /// is cleared: by the first write, or by [`Wal::clear_left_out`].
    torn: Cell<Option<u64>>,
    /// The ring has no room for the unit at `torn`.
    no_room: Cell<bool>,
    changed: Event,
}

impl<D: Device> fmt::Debug for Wal<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let st = self.st.borrow();
        f.debug_struct("Wal")
            .field("head", &st.head)
            .field("durable", &st.durable)
            .finish_non_exhaustive()
    }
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

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(b), at, 4) ensures proof::put_u32_post(old(b), final(b), at, v)))]
fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(b), at, 8) ensures proof::put_u64_post(old(b), final(b), at, v)))]
fn put_u64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// Write the header and the records of a unit into `b` and return its checksum.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::encode_pre(old(b), records) ensures proof::encode_post(id, old(b), final(b), unit, flags, records, r)))]
fn encode(id: u64, b: &mut [u8], unit: &Unit, flags: u32, records: &[Vec<u8>]) -> u32 {
    let mut at = HDR;
    #[cfg_attr(verus_only, vstd::prelude::verus_spec(it => invariant proof::encoding(old(b), b, records, it.index@, at)))]
    for r in records {
        put_u32(b, at, r.len() as u32);
        b[at + 4..at + 4 + r.len()].copy_from_slice(r);
        at += 4 + r.len();
    }
    put_u32(b, 4, MAGIC);
    put_u64(b, 8, id);
    put_u64(b, 16, unit.at.lsn);
    put_u32(b, 24, records.len() as u32);
    put_u32(b, 28, (at - HDR) as u32);
    put_u32(b, 32, unit.at.prev_crc);
    put_u32(b, 36, flags);
    let crc = crc32c(0, &b[4..at]);
    put_u32(b, 0, crc);
    crc
}

impl<D: Device> Wal<D> {
    fn with(dev: D, id: u64, at: Position) -> Result<Self> {
        Ok(Wal {
            shape: Shape::of(dev.geometry())?,
            dev,
            id,
            st: RefCell::new(State::new(at)),
            torn: Cell::new(None),
            no_room: Cell::new(false),
            changed: Event::default(),
        })
    }

    /// Whether [`Wal::create`] would take `dev`. Writes nothing.
    pub fn check_create(dev: D) -> Result<()> {
        Shape::of(dev.geometry()).map(drop)
    }

    /// A new, empty log on `dev`. `id` tells this log from any older log on the same device: units with another id
    /// are not part of it.
    ///
    /// The first block is written with zeroes, and made durable before this returns. A unit of an older log with the
    /// same id that started there would be read as the first unit of this one; every later unit must chain to the
    /// checksum of the one before it, so the first block is the only one to clear.
    pub async fn create(dev: D, id: u64) -> Result<Self> {
        let wal = Wal::with(dev, id, Position::START)?;
        wal.clear(0).await.map_err(Error::Io)?;
        Ok(wal)
    }

    /// Write `block` with zeroes and make that durable.
    async fn clear(&self, block: u64) -> crate::io::Result<()> {
        self.dev.write_at(block, self.dev.alloc(self.shape.bs)).await.0?;
        self.dev.sync().await
    }

    /// If the ring had no room for the unit where the replay ended, clear it and make that durable.
    ///
    /// That unit is whole. Without this, the caller can release units with no write to the log, and the next replay
    /// has the room and gives records that this one left out. [`Wal::open`] itself writes nothing, so the caller does
    /// this once it has accepted the log. A torn unit is left to the first write: it is no unit in the next replay
    /// either, and if it was only read wrong, that one can still find it.
    pub async fn clear_left_out(&self) -> crate::io::Result<()> {
        if self.no_room.get()
            && let Some(block) = self.torn.take()
        {
            self.clear(block).await?;
        }
        Ok(())
    }

    /// Open the log `id` and replay it from `start`: `f` gets every record from there on, in order, with its LSN.
    /// The slices lie in the buffer that was read. New records are appended after the last one found.
    pub async fn open(dev: D, id: u64, start: Position, mut f: impl FnMut(Lsn, &[u8])) -> Result<Self> {
        let wal = Wal::with(dev, id, start)?;
        // a ring of n blocks holds at most n units
        for _ in 0..wal.shape.blocks {
            let at = wal.st.borrow().head;
            let Some((unit, buf)) = wal.read_unit(at).await? else {
                break;
            };
            let b = buf.as_ref();
            if !wal.st.borrow_mut().replayed(&wal.shape, unit, u32_at(b, 0)) {
                // Only the first block of a pad is written. So if replay starts at units that were released, the last
                // pad can reach over them. No unit behind it is durable: that one goes to block 0, in the place of one
                // that was just read. The log ends here, and this unit is cleared as a torn one is.
                wal.torn.set(Some(at.block));
                wal.no_room.set(true);
                break;
            }
            let mut rest = &b[HDR..HDR + u32_at(b, 28) as usize];
            for lsn in at.lsn..=unit.last {
                let len = u32_at(rest, 0) as usize;
                f(lsn, &rest[4..4 + len]);
                rest = &rest[4 + len..];
            }
        }
        Ok(wal)
    }

    /// Read the unit that should start at `at`. `None`: what is there is not that unit, so the log ends here.
    ///
    /// The next append writes over the place where the log ends. So one bad read must not end it: what is not a whole
    /// unit is read again. It is an error if the header or the whole unit fits only the second time, or if
    /// a header that fits differs.
    async fn read_unit(&self, at: Position) -> Result<Option<(Unit, D::Buf)>> {
        let mut buf = self.read(at.block, self.shape.bs).await?;
        let differ = || Error::Corrupt(format!("two reads of the log unit at block {} differ", at.block));
        let Some(blocks) = self.shape.check_header(self.id, buf.as_ref(), at) else {
            // not compared byte by byte: a block that was never written may give other bytes each time
            let again = self.read(at.block, self.shape.bs).await?;
            let fits = self.shape.check_header(self.id, again.as_ref(), at).is_some();
            return if fits { Err(differ()) } else { Ok(None) };
        };
        let mut same = true;
        if blocks > 1 && u32_at(buf.as_ref(), 36) & PAD == 0 {
            let whole = self.read(at.block, blocks as usize * self.shape.bs).await?;
            same = whole.as_ref()[..HDR] == buf.as_ref()[..HDR];
            buf = whole;
        }
        if let Some(unit) = self.shape.check_unit(self.id, buf.as_ref(), at, blocks) {
            return Ok(Some((unit, buf)));
        }
        if same {
            // only the header is compared: what is behind it in a torn unit may never have been written, and may give
            // other bytes each time
            let again = self.read(at.block, buf.as_ref().len()).await?;
            let same = again.as_ref()[..HDR] == buf.as_ref()[..HDR];
            if same && self.shape.check_unit(self.id, again.as_ref(), at, blocks).is_none() {
                self.torn.set(Some(at.block));
                return Ok(None);
            }
        }
        Err(differ())
    }

    /// Look for a unit of this log that is later than the end of the replay. Call it right after [`Wal::open`].
    /// Returns the LSN such a unit starts at.
    ///
    /// Units are written one after the other, so a crash leaves none behind the place where the log ends. If there is
    /// one, the replay did not reach the end: a part of the log was released and written over.
    ///
    /// The chain cannot tell here what is a unit. So the ring must hold no unit of an older log with this id, and in
    /// a unit that was partly written over or that a crash tore, a value with the bytes of a whole unit is taken for
    /// one.
    pub async fn later_unit(&self) -> Result<Option<Lsn>> {
        // The replay went once round the ring, and the unit it left out reaches over the start. A later unit would have
        // written over one that was just read.
        if self.no_room.get() {
            return Ok(None);
        }
        let head = self.st.borrow().head;
        let (free, mut next) = (self.free_blocks(), 0);
        while next < free {
            let block = (head.block + next) % self.shape.blocks;
            next += 1;
            let mut buf = self.read(block, self.shape.bs).await?;
            let b = buf.as_ref();
            // what the header says of itself: only its place in the chain is not known here
            let at = Position {
                block,
                lsn: u64_at(b, 16),
                prev_crc: u32_at(b, 32),
            };
            let Some(blocks) = self.shape.check_header(self.id, b, at) else {
                continue;
            };
            let pad = u32_at(b, 36) & PAD != 0;
            if blocks > 1 && !pad {
                buf = self.read(block, blocks as usize * self.shape.bs).await?;
            }
            let Some(unit) = self.shape.check_unit(self.id, buf.as_ref(), at, blocks) else {
                continue;
            };
            // `last`: an old pad unit can start at the LSN of the head and hold nothing
            if unit.last >= head.lsn {
                return Ok(Some(at.lsn));
            }
            if !pad {
                // not into its records: a value can look like a unit
                next += blocks - 1;
            }
        }
        Ok(None)
    }

    /// Read `len` bytes from `block` on.
    async fn read(&self, block: u64, len: usize) -> Result<D::Buf> {
        let (r, buf) = self.dev.read_at(block, self.dev.alloc(len)).await;
        r.map_err(Error::Io)?;
        Ok(buf)
    }

    // ------------------------------------------------------------ append

    /// Largest record this log takes.
    #[cfg(test)]
    pub fn max_record(&self) -> usize {
        self.shape.max_record()
    }

    /// Blocks of the ring that are free.
    pub fn free_blocks(&self) -> u64 {
        let st = self.st.borrow();
        debug_assert_eq!(st.used, st.units.iter().map(|u| u.blocks).sum::<u64>());
        self.shape.blocks - st.used
    }

    /// Would [`Wal::append`] take a record of `len` bytes right now?
    pub fn check_room(&self, len: usize) -> Result<()> {
        let st = self.st.borrow();
        if let Some(e) = &st.failed {
            return Err(e.clone());
        }
        st.check_room(&self.shape, len)
    }

    /// Add a record and return its LSN. Nothing waits: the record goes to the device when [`Wal::durable`] is called.
    ///
    /// The log takes the buffer as it is and copies it once, into the device buffer of its unit.
    pub fn append(&self, record: Vec<u8>) -> Result<Lsn> {
        self.check_room(record.len())?;
        Ok(self.st.borrow_mut().append(&self.shape, record))
    }

    /// Bytes written to the device so far.
    pub fn bytes_written(&self) -> u64 {
        self.st.borrow().written * self.shape.bs as u64
    }

    /// The LSN of the latest record appended; 0 if there is none.
    pub fn last_lsn(&self) -> Lsn {
        self.st.borrow().next_lsn - 1
    }

    /// The latest LSN that is durable.
    #[cfg(test)]
    pub fn durable_lsn(&self) -> Lsn {
        self.st.borrow().durable
    }

    // ------------------------------------------------------------ write

    /// Return when the record `lsn` is on the device.
    ///
    /// One unit is written at a time. A caller that finds a write in flight waits for it; the records appended
    /// meanwhile go out together in the next unit.
    pub async fn durable(&self, lsn: Lsn) -> Result<()> {
        // a record that was never appended cannot become durable: wait for the latest one
        let lsn = lsn.min(self.last_lsn());
        loop {
            let job = {
                let mut st = self.st.borrow_mut();
                if let Some(e) = &st.failed {
                    return Err(e.clone());
                }
                if st.durable >= lsn {
                    return Ok(());
                }
                if st.writing {
                    None
                } else {
                    Some(self.next_unit(&mut st))
                }
            };
            let Some((pad, unit, buf)) = job else {
                self.changed.wait().await;
                continue;
            };
            let r = self.write_unit(pad, unit, buf).await;
            let mut st = self.st.borrow_mut();
            st.writing = false;
            match r {
                Ok(()) => st.durable = unit.last,
                Err(e) => st.failed = Some(Error::Io(e)),
            }
            drop(st);
            self.changed.notify();
        }
    }

    /// Take the oldest waiting group and build its unit: where it goes, an optional pad unit before it, its bytes.
    fn next_unit(&self, st: &mut State) -> (Option<Pad<D::Buf>>, Unit, D::Buf) {
        let (group, blocks, wraps) = st.next_group(&self.shape);
        let mut pad = None;
        if wraps {
            let mut buf = self.dev.alloc(self.shape.bs);
            let at = st.head.block;
            st.put_pad(&self.shape, self.id, buf.as_mut());
            pad = Some((at, buf));
        }
        let mut buf = self.dev.alloc(blocks as usize * self.shape.bs);
        let unit = st.put_unit(&self.shape, self.id, buf.as_mut(), &group, blocks);
        (pad, unit, buf)
    }

    async fn write_unit(&self, pad: Option<Pad<D::Buf>>, unit: Unit, buf: D::Buf) -> crate::io::Result<()> {
        if let Some(block) = self.torn.take() {
            // durable before the new unit: if a crash tears that one too, the blocks it keeps can be the ones that the
            // old unit lost, with the same bytes, and the old unit would be whole again
            self.clear(block).await?;
        }
        if let Some((at, pad)) = pad {
            self.dev.write_at(at, pad).await.0?;
            // durable before its unit: a later run can write the same pad again, and an old unit that a crash kept
            // without its pad would chain to that one
            self.dev.sync().await?;
        }
        self.dev.write_at(unit.at.block, buf).await.0?;
        self.dev.sync().await
    }

    // ------------------------------------------------------------ release

    /// Where replay must start so that it delivers every record after `lsn`: the unit that holds record `lsn + 1`,
    /// or the place of the next unit if that record is not in the ring yet.
    pub fn position_after(&self, lsn: Lsn) -> Position {
        self.st.borrow().position_after(lsn)
    }

    /// Give the units before `pos` back to the ring. `pos` comes from [`Wal::position_after`].
    pub fn release(&self, pos: Position) {
        self.st.borrow_mut().release(pos);
    }
}

#[cfg(test)]
mod tests;
