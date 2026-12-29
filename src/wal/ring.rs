//! The ring of the log, without a device: its sizes, the units in it, and the bytes of a unit.

use super::{Error, Lsn, Position, Result};
use crate::io::{Geometry, crc32c};
use std::collections::VecDeque;
#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
mod proof;

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub(super) const MAGIC: u32 = 0x5557_5442; // "BTWU"
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub(super) const HDR: usize = 40;
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub(super) const PAD: u32 = 1;
/// Most blocks of one unit.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub const MAX_UNIT_BLOCKS: u32 = 64;

/// A unit that is in the ring.
#[derive(Clone, Copy, Debug)]
pub(super) struct Unit {
    pub(super) at: Position,
    pub(super) blocks: u64,
    /// LSN of its last record; `at.lsn - 1` for a pad unit.
    pub(super) last: Lsn,
}

/// Records that will go out as one unit.
#[derive(Debug)]
pub(super) struct Group {
    pub(super) first: Lsn,
    pub(super) records: Vec<Vec<u8>>,
    pub(super) bytes: usize,
}

/// The sizes of a log, fixed when it is opened.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shape {
    /// Bytes of a block.
    pub(super) bs: usize,
    /// Blocks of the ring.
    pub(super) blocks: u64,
    /// Most bytes of records in one unit.
    pub(super) max_unit: usize,
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_verify)]
impl Shape {
    /// The sizes of a log on a device of this geometry, or why it cannot hold one.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::of_pre(geo) ensures proof::of_post(geo, r)))]
    pub(super) fn of(geo: Geometry) -> Result<Shape> {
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
    pub(super) fn max_record(&self) -> usize {
        self.max_unit - 4
    }

    /// Blocks of a unit that holds `bytes` bytes of records.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::unit_blocks_pre(self, bytes) ensures proof::unit_blocks_post(self, bytes, r)))]
    pub(super) fn unit_blocks(&self, bytes: usize) -> u64 {
        (HDR + bytes).div_ceil(self.bs) as u64
    }

    /// Check the header in `b`, the first block of a unit of log `id` expected at `at`, and return how many blocks the
    /// unit covers.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::check_header_pre(self, b, at) ensures proof::check_header_post(self, id, b, at, r)))]
    pub(super) fn check_header(&self, id: u64, b: &[u8], at: Position) -> Option<u64> {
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
    pub(super) fn check_unit(&self, id: u64, b: &[u8], at: Position, blocks: u64) -> Option<Unit> {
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
        #[cfg_attr(verus_only, vstd::prelude::verus_spec(it => invariant proof::cutting(b, rest, records, it.index@)))]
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
    pub(super) fn new(at: Position) -> State {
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

    /// Add a unit that the replay found at the head. `b` holds its header. False: the ring has no room for it.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::replayed_pre(old(self), shape, unit, b) ensures proof::replayed_post(old(self), final(self), shape, unit, b, r)))]
    pub(super) fn replayed(&mut self, shape: &Shape, unit: Unit, b: &[u8]) -> bool {
        if unit.blocks > shape.blocks - self.used {
            return false;
        }
        self.head = shape.after(&unit, u32_at(b, 0));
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
    pub(super) fn check_room(&self, shape: &Shape, len: usize) -> Result<()> {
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
    pub(super) fn append(&mut self, shape: &Shape, record: Vec<u8>) -> Lsn {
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
    pub(super) fn next_group(&mut self, shape: &Shape) -> (Group, u64, bool) {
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
    pub(super) fn put_pad(&mut self, shape: &Shape, id: u64, b: &mut [u8]) {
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
    pub(super) fn put_unit(&mut self, shape: &Shape, id: u64, b: &mut [u8], group: &Group, blocks: u64) -> Unit {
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

    /// The write of `unit` has ended with `r`: its records are durable, or the log has failed.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(ensures proof::end_write_post(old(self), final(self), unit, r)))]
    pub(super) fn end_write(&mut self, unit: &Unit, r: crate::io::Result<()>) {
        self.writing = false;
        match r {
            Ok(()) => self.durable = unit.last,
            Err(e) => self.failed = Some(Error::Io(e)),
        }
    }

    /// Blocks of the ring that are free.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::state_ok(self, shape) ensures proof::free_blocks_post(self, shape, r)))]
    pub(super) fn free_blocks(&self, shape: &Shape) -> u64 {
        debug_assert_eq!(self.used, self.total_blocks());
        shape.blocks - self.used
    }

    /// Blocks of all units in the ring, added up. Only a debug build runs it, to check `used`.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::counted(self) ensures proof::total_blocks_post(self, r)))]
    fn total_blocks(&self) -> u64 {
        let mut sum = 0;
        #[cfg_attr(verus_only, vstd::prelude::verus_spec(it => invariant proof::summing(self, it.index@, sum)))]
        for u in self.units.iter() {
            sum += u.blocks;
        }
        sum
    }

    /// Bytes written to the device so far.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::bytes_written_pre(self, shape) ensures proof::bytes_written_post(self, shape, r)))]
    pub(super) fn bytes_written(&self, shape: &Shape) -> u64 {
        self.written * shape.bs as u64
    }

    /// The LSN of the latest record appended; 0 if there is none.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::last_lsn_pre(self) ensures proof::last_lsn_post(self, r)))]
    pub(super) fn last_lsn(&self) -> Lsn {
        self.next_lsn - 1
    }

    /// Where the unit that holds record `lsn + 1` starts, or the head if that record is not in the ring yet.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::position_after_post(self, lsn, r)))]
    pub(super) fn position_after(&self, lsn: Lsn) -> Position {
        #[cfg_attr(verus_only, vstd::prelude::verus_spec(it => invariant proof::passed(self, lsn, it.index@)))]
        for u in self.units.iter() {
            if u.last > lsn {
                return u.at;
            }
        }
        self.head
    }

    /// Give the units before `pos` back to the ring.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::counted(old(self)) ensures proof::release_post(old(self), final(self), pos)))]
    pub(super) fn release(&mut self, pos: Position) {
        #[cfg_attr(verus_only, vstd::prelude::verus_spec(it => invariant proof::releasing(old(self), self, pos) invariant_except_break proof::released(old(self), self, it.index@) ensures proof::stopped(self, pos)))]
        for _ in 0..self.units.len() {
            if self.units[0].at == pos {
                break;
            }
            self.used -= self.units[0].blocks;
            self.units.pop_front();
        }
        #[cfg(feature = "verify")]
        proof!(proof::release_keeps(old(self), self, pos));
    }
}

#[derive(Debug)]
pub(super) struct State {
    /// Units in the ring, oldest first.
    pub(super) units: VecDeque<Unit>,
    /// Blocks of all units in the ring: kept as a sum, because every append asks for it.
    pub(super) used: u64,
    /// Where the next unit goes, and how it chains.
    pub(super) head: Position,
    /// Records not yet written, oldest group first. Only the last group still takes records.
    pub(super) groups: VecDeque<Group>,
    pub(super) next_lsn: Lsn,
    pub(super) durable: Lsn,
    pub(super) writing: bool,
    pub(super) failed: Option<Error>,
    /// Blocks written so far.
    pub(super) written: u64,
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(b, at, 4) ensures proof::u32_post(b, at, r)))]
pub(super) fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(b, at, 8) ensures proof::u64_post(b, at, r)))]
pub(super) fn u64_at(b: &[u8], at: usize) -> u64 {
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

/// What the header in `b`, read from `block`, says of itself: only its place in the chain is not known.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(b, 0, HDR as int) ensures proof::header_at_post(b, block, r)))]
pub(super) fn header_at(b: &[u8], block: u64) -> Position {
    Position {
        block,
        lsn: u64_at(b, 16),
        prev_crc: u32_at(b, 32),
    }
}

/// Blocks behind the first that a unit of `blocks` blocks has on the device, by the header in `b`. 0 for a pad
/// unit: only its first block is written.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::behind_pre(b, blocks) ensures proof::behind_post(b, blocks, r)))]
pub(super) fn behind(b: &[u8], blocks: u64) -> u64 {
    if u32_at(b, 36) & PAD != 0 { 0 } else { blocks - 1 }
}

/// Do `a` and `b` start with the same header?
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::same_header_pre(a, b) ensures proof::same_header_post(a, b, r)))]
pub(super) fn same_header(a: &[u8], b: &[u8]) -> bool {
    a[..HDR] == b[..HDR]
}

/// Give `f` every record of `unit`, which `check_unit` took in `b`, in order, with its LSN.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::deliver_pre(b, unit, *old(f)) ensures proof::deliver_post(b, unit, *final(f))))]
pub(super) fn deliver(b: &[u8], unit: &Unit, f: &mut impl FnMut(Lsn, &[u8])) {
    #[cfg(feature = "verify")]
    proof!(proof::checked_is_enough(b, unit));
    let mut rest = &b[HDR..HDR + u32_at(b, 28) as usize];
    #[cfg_attr(verus_only, vstd::prelude::verus_spec(it => invariant proof::delivering(b, rest, unit, it.index@, it.seq().len(), *f)))]
    for lsn in unit.at.lsn..=unit.last {
        let len = u32_at(rest, 0) as usize;
        f(lsn, &rest[4..4 + len]);
        rest = &rest[4 + len..];
    }
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(b), at, 4) ensures proof::put_u32_post(old(b), final(b), at, v)))]
pub(super) fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(b), at, 8) ensures proof::put_u64_post(old(b), final(b), at, v)))]
fn put_u64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// Write the header and the records of a unit into `b` and return its checksum.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::encode_pre(old(b), records) ensures proof::encode_post(id, old(b), final(b), unit, flags, records, r)))]
pub(super) fn encode(id: u64, b: &mut [u8], unit: &Unit, flags: u32, records: &[Vec<u8>]) -> u32 {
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
