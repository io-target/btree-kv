//! What Verus proves about the log: the check of a unit's header, [`Shape::check_header`](super::Shape::check_header),
//! and of a whole unit, [`Shape::check_unit`](super::Shape::check_unit); the room rule,
//! [`State::needed`](super::State::needed) and [`State::check_room`](super::State::check_room); and that every step of
//! the bookkeeping keeps [`state_ok`]. Only the feature `verify` compiles this file, and only
//! `cargo verus verify --features verify` reads the contracts: a plain build erases them.

use super::{Error, Group, Lsn, Position, Result, Shape, State, Unit};
use crate::io::Geometry;
use vstd::prelude::*;

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. Their fields stay visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExError(Error);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExPosition(Position);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExUnit(Unit);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExGroup(Group);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExState(State);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExShape(Shape);

// ------------------------------------------------------------ blocks

/// What `Wal::with` makes: blocks of at least 512 bytes, and at most `MAX_UNIT_BLOCKS` of them in a unit.
pub(super) open spec fn shape_ok(sh: &Shape) -> bool {
    &&& sh.bs >= 512
    &&& 4 <= sh.max_unit
    &&& super::HDR + sh.max_unit <= super::MAX_UNIT_BLOCKS * sh.bs
    &&& 2 * sh.max_unit <= usize::MAX
    &&& sh.max_unit <= u32::MAX
    &&& sh.blocks + 2 * super::MAX_UNIT_BLOCKS <= u64::MAX
}

/// Blocks of a unit with `bytes` bytes of records: its header and them, rounded up to whole blocks.
pub(super) open spec fn unit(sh: &Shape, bytes: int) -> nat {
    ((super::HDR + bytes + sh.bs - 1) / sh.bs as int) as nat
}

/// The worst case for the groups from number `i` on: each has a pad unit before it that is as large as its unit.
pub(super) open spec fn worst(sh: &Shape, groups: Seq<Group>, i: int) -> nat
    decreases groups.len() - i,
{
    if 0 <= i < groups.len() {
        2 * unit(sh, groups[i].bytes as int) + worst(sh, groups, i + 1)
    } else {
        0
    }
}

/// The rest of a unit is the length field of the record, four bytes.
pub(super) open spec fn max_record_post(sh: &Shape, r: usize) -> bool {
    r == sh.max_unit - 4
}

pub(super) open spec fn unit_blocks_pre(sh: &Shape, bytes: usize) -> bool {
    shape_ok(sh) && bytes <= sh.max_unit
}

pub(super) open spec fn unit_blocks_post(sh: &Shape, bytes: usize, r: u64) -> bool {
    r == unit(sh, bytes as int)
}

// ------------------------------------------------------------ the header of a unit

/// `n` bytes at `at` lie inside `b`.
pub(super) open spec fn holds(b: &[u8], at: usize, n: int) -> bool {
    at + n <= b.len()
}

/// The little-endian number in the four bytes at `at`.
pub(super) open spec fn u32_in(b: &[u8], at: int) -> u32 {
    vstd::bytes::spec_u32_from_le_bytes(seq![b@[at], b@[at + 1], b@[at + 2], b@[at + 3]])
}

pub(super) open spec fn u32_post(b: &[u8], at: usize, r: u32) -> bool {
    r == u32_in(b, at as int)
}

/// The little-endian number in the eight bytes at `at`.
pub(super) open spec fn u64_in(b: &[u8], at: int) -> u64 {
    vstd::bytes::spec_u64_from_le_bytes(
        seq![b@[at], b@[at + 1], b@[at + 2], b@[at + 3], b@[at + 4], b@[at + 5], b@[at + 6], b@[at + 7]],
    )
}

pub(super) open spec fn u64_post(b: &[u8], at: usize, r: u64) -> bool {
    r == u64_in(b, at as int)
}

/// `after` is `before` with other bytes in the `n` bytes at `at` only. The last line says of each run of bytes after
/// them what the line before says of each byte: a checksum is taken of a run.
pub(super) open spec fn wrote(before: &[u8], after: &[u8], at: int, n: int) -> bool {
    &&& after.len() == before.len()
    &&& forall|i: int| 0 <= i < at || at + n <= i < before.len() ==> after[i] == before[i]
    &&& forall|i: int, j: int|
        at + n <= i <= j <= before.len() ==> #[trigger] after@.subrange(i, j) =~= before@.subrange(i, j)
}

/// The contract of `put_u32`: `u32_at` reads `v` there, and no other byte changed.
pub(super) open spec fn put_u32_post(before: &[u8], after: &[u8], at: usize, v: u32) -> bool {
    wrote(before, after, at as int, 4) && u32_in(after, at as int) == v
}

/// The contract of `put_u64`: `u64_at` reads `v` there, and no other byte changed.
pub(super) open spec fn put_u64_post(before: &[u8], after: &[u8], at: usize, v: u64) -> bool {
    wrote(before, after, at as int, 8) && u64_in(after, at as int) == v
}

/// Bytes that the records from number `i` on take in a unit: each has its length field before it.
pub(super) open spec fn taken(records: Seq<Vec<u8>>, i: int) -> nat
    decreases records.len() - i,
{
    if 0 <= i < records.len() {
        (4 + records[i].len() + taken(records, i + 1)) as nat
    } else {
        0
    }
}

/// What `encode` needs: room for the header and the records, and counts that fit their fields.
pub(super) open spec fn encode_pre(b: &[u8], records: &[Vec<u8>]) -> bool {
    &&& super::HDR + taken(records@, 0) <= b.len()
    &&& taken(records@, 0) <= u32::MAX
    &&& records.len() <= u32::MAX
}

/// The loop of `encode`: `at` is where record number `i` goes.
pub(super) open spec fn encoding(before: &[u8], b: &[u8], records: &[Vec<u8>], i: int, at: usize) -> bool {
    &&& encode_pre(before, records)
    &&& b.len() == before.len()
    &&& at + taken(records@, i) == super::HDR + taken(records@, 0)
}

/// The contract of `encode`: the header says what was written, and the checksum that is returned is in it and is
/// the one of the header and the records.
pub(super) open spec fn encode_post(
    id: u64,
    before: &[u8],
    b: &[u8],
    unit: &Unit,
    flags: u32,
    records: &[Vec<u8>],
    r: u32,
) -> bool {
    encoded(id, before, b, unit, flags, records@, r)
}

/// `b` holds the unit with these records, and `r` is its checksum.
pub(super) open spec fn encoded(
    id: u64,
    before: &[u8],
    b: &[u8],
    unit: &Unit,
    flags: u32,
    records: Seq<Vec<u8>>,
    r: u32,
) -> bool {
    let bytes = taken(records, 0) as int;
    &&& b.len() == before.len()
    &&& expected(b, id, unit.at)
    &&& u32_in(b, 24) == records.len()
    &&& u32_in(b, 28) == bytes
    &&& u32_in(b, 36) == flags
    &&& r == u32_in(b, 0)
    &&& r == crate::io::trusted::crc_of(0, b@.subrange(4, super::HDR + bytes))
}

/// `b` holds the whole first block, and `at` lies in the ring. `at` can come from the device, and nothing checks it
/// before: `read_unit` reads the block at `at.block` first, and a device refuses a block past its end.
pub(super) open spec fn check_header_pre(sh: &Shape, b: &[u8], at: Position) -> bool {
    &&& shape_ok(sh)
    &&& b.len() >= sh.bs
    &&& at.block < sh.blocks
}

/// The header in `b` is of the unit of log `id` that is expected at `at`.
pub(super) open spec fn expected(b: &[u8], id: u64, at: Position) -> bool {
    &&& u32_in(b, 4) == super::MAGIC
    &&& u64_in(b, 8) == id
    &&& u64_in(b, 16) == at.lsn
    &&& u32_in(b, 32) == at.prev_crc
}

/// The blocks of the unit whose header is in `b`, or `None` if that is not the header of the unit expected at `at`.
/// The unit states no more bytes than fit into a unit, and does not cross the end of the ring. It is a pad unit,
/// which has no records and takes the rest of the ring, or has the blocks that its bytes need. `header_is_enough`
/// says what follows.
pub(super) open spec fn blocks_in(sh: &Shape, id: u64, b: &[u8], at: Position) -> Option<u64> {
    let bytes = u32_in(b, 28);
    let to_end = (sh.blocks - at.block) as u64;
    if !expected(b, id, at) || bytes > sh.max_unit {
        None
    } else if u32_in(b, 36) & super::PAD != 0 {
        if bytes == 0 && u32_in(b, 24) == 0 { Some(to_end) } else { None }
    } else if unit(sh, bytes as int) <= to_end {
        Some(unit(sh, bytes as int) as u64)
    } else {
        None
    }
}

/// The contract of `check_header`.
pub(super) open spec fn check_header_post(sh: &Shape, id: u64, b: &[u8], at: Position, r: Option<u64>) -> bool {
    r == blocks_in(sh, id, b, at)
}

/// A unit that `check_header` accepts has a block, and its blocks hold the header and the bytes of records it states.
pub(super) proof fn header_is_enough(sh: &Shape, id: u64, b: &[u8], at: Position, n: u64)
    requires
        check_header_pre(sh, b, at),
        check_header_post(sh, id, b, at, Some(n)),
    ensures
        1 <= n,
        at.block + n <= sh.blocks,
        u32_in(b, 28) <= sh.max_unit,
        super::HDR + u32_in(b, 28) <= n * sh.bs,
{
    let used = super::HDR + u32_in(b, 28);
    let bs = sh.bs as int;
    assert(1 <= (used + bs - 1) / bs && used <= (used + bs - 1) / bs * bs) by (nonlinear_arith)
        requires
            0 < used,
            0 < bs,
    ;
    assert(bs <= n * bs) by (nonlinear_arith)
        requires
            1 <= n,
            0 < bs,
    ;
}

/// A unit that lies inside the ring and whose last LSN has one after it.
pub(super) open spec fn after_pre(sh: &Shape, unit: &Unit) -> bool {
    &&& unit.at.block + unit.blocks <= sh.blocks
    &&& 0 < sh.blocks
    &&& unit.last < u64::MAX
}

/// Where the unit after `unit` starts: right behind it, or at block 0 if that is the end of the ring.
pub(super) open spec fn after_post(sh: &Shape, unit: &Unit, crc: u32, r: Position) -> bool {
    &&& r.block == (unit.at.block + unit.blocks) % sh.blocks as int
    &&& r.block < sh.blocks
    &&& r.lsn == unit.last + 1
    &&& r.prev_crc == crc
}

/// `b` holds the `blocks` blocks that were read.
pub(super) open spec fn check_unit_pre(sh: &Shape, b: &[u8], at: Position, blocks: u64) -> bool {
    &&& check_header_pre(sh, b, at)
    &&& b.len() >= blocks * sh.bs
}

/// A unit that `check_unit` returns is the one that the header states: it lies inside the ring, and its last LSN
/// counts its records from `at.lsn` on and has one after it.
pub(super) open spec fn check_unit_post(
    sh: &Shape,
    id: u64,
    b: &[u8],
    at: Position,
    blocks: u64,
    r: Option<Unit>,
) -> bool {
    r matches Some(u) ==> {
        &&& blocks_in(sh, id, b, at) == Some(blocks)
        &&& u.at == at
        &&& u.blocks == blocks
        &&& u.last + 1 == at.lsn + u32_in(b, 24)
        &&& after_pre(sh, &u)
    }
}

// ------------------------------------------------------------ the room rule

/// Blocks of the units from number `i` on.
pub(super) open spec fn total(units: Seq<Unit>, i: int) -> nat
    decreases units.len() - i,
{
    if 0 <= i < units.len() {
        (units[i].blocks + total(units, i + 1)) as nat
    } else {
        0
    }
}

/// A waiting group has a record, counts the bytes its records take, and is no larger than a unit.
pub(super) open spec fn group_ok(sh: &Shape, g: Group) -> bool {
    &&& g.records@.len() > 0
    &&& g.bytes == taken(g.records@, 0)
    &&& g.bytes <= sh.max_unit
}

/// The waiting groups hold the LSNs from `from` up to `to`, without `to`, in order and with no gap.
pub(super) open spec fn lsns(groups: Seq<Group>, from: int, to: int) -> bool {
    &&& groups.len() == 0 ==> from == to
    &&& groups.len() > 0 ==> groups[0].first == from && groups.last().first + groups.last().records@.len() == to
    &&& forall|i: int|
        0 < i < groups.len() ==> (#[trigger] groups[i]).first == groups[i - 1].first + groups[i - 1].records@.len()
}

/// What the log keeps true while a group is out for writing: `blocks` blocks are set aside for it, and it has
/// `records` records. With no group out, both are 0: see `state_ok`.
pub(super) open spec fn kept(st: &State, sh: &Shape, blocks: int, records: int) -> bool {
    &&& shape_ok(sh)
    &&& st.head.block < sh.blocks
    &&& 1 <= st.head.lsn
    &&& counted(st)
    &&& st.used + blocks + worst(sh, st.groups@, 0) <= sh.blocks
    &&& forall|i: int| 0 <= i < st.groups@.len() ==> group_ok(sh, #[trigger] st.groups@[i])
    &&& lsns(st.groups@, st.head.lsn + records, st.next_lsn as int)
}

/// From `old` to `st`, `n` of the blocks set aside went into the ring, and all else is still kept.
pub(super) open spec fn takes(old: &State, st: &State, sh: &Shape, n: int) -> bool {
    forall|blocks: int, records: int| #[trigger]
        kept(old, sh, blocks, records) && n <= blocks ==> kept(st, sh, blocks - n, records)
}

/// What the log keeps true: the head is in the ring, `used` is the blocks of the units in the ring, and with the
/// worst case for the waiting groups it fits the ring. Each group is as `group_ok` says, and the groups hold the LSNs
/// from the head on.
pub(super) open spec fn state_ok(st: &State, sh: &Shape) -> bool {
    kept(st, sh, 0, 0)
}

/// A record that takes `len` bytes goes into the last group.
pub(super) open spec fn joins(st: &State, sh: &Shape, len: int) -> bool {
    st.groups@.len() > 0 && st.groups@.last().bytes + len <= sh.max_unit
}

/// The worst case for all groups once a record that takes `len` bytes has joined.
pub(super) open spec fn worst_with(st: &State, sh: &Shape, len: int) -> int {
    if joins(st, sh, len) {
        let last = st.groups@.last().bytes;
        worst(sh, st.groups@, 0) - 2 * unit(sh, last as int) + 2 * unit(sh, last + len)
    } else {
        (worst(sh, st.groups@, 0) + 2 * unit(sh, len)) as int
    }
}

/// What the functions need: the sums fit into a `u64` for every record. It follows from `state_ok`: see
/// `state_ok_is_enough`.
pub(super) open spec fn check_room_pre(st: &State, sh: &Shape) -> bool {
    &&& shape_ok(sh)
    &&& forall|i: int| 0 <= i < st.groups@.len() ==> (#[trigger] st.groups@[i]).bytes <= sh.max_unit
    &&& st.used + worst(sh, st.groups@, 0) <= u64::MAX
    &&& forall|len: int| 0 <= len <= sh.max_unit ==> st.used + #[trigger] worst_with(st, sh, len) <= u64::MAX
}

/// `len` is what the record takes, with its length field.
pub(super) open spec fn needed_pre(st: &State, sh: &Shape, len: usize) -> bool {
    &&& check_room_pre(st, sh)
    &&& len <= sh.max_unit
    &&& st.used + worst_with(st, sh, len as int) <= u64::MAX
}

pub(super) open spec fn needed_post(st: &State, sh: &Shape, len: usize, r: u64) -> bool {
    r == worst_with(st, sh, len as int)
}

/// The loop of `needed`: `need` and the groups still to come make the whole sum, and the last group counted is in it.
pub(super) open spec fn summed(st: &State, sh: &Shape, len: usize, i: int, need: u64) -> bool {
    &&& needed_pre(st, sh, len)
    &&& need + worst(sh, st.groups@, i) == worst(sh, st.groups@, 0)
    &&& 0 < i <= st.groups@.len() ==> need >= 2 * unit(sh, st.groups@[i - 1].bytes as int)
}

/// `check_room` is `Ok` exactly when the record fits into a unit and the worst case fits into the ring.
pub(super) open spec fn room(st: &State, sh: &Shape, len: int) -> bool {
    4 + len <= sh.max_unit && st.used + worst_with(st, sh, 4 + len) <= sh.blocks
}

pub(super) open spec fn check_room_post(st: &State, sh: &Shape, len: usize, r: Result<()>) -> bool {
    match r {
        Ok(_) => room(st, sh, len as int),
        Err(Error::TooLarge { len: l, max }) => l == len && max == sh.max_unit - 4 && len > max,
        Err(Error::Full) => 4 + len <= sh.max_unit && !room(st, sh, len as int),
        Err(_) => false,
    }
}

// ------------------------------------------------------------ why the worst case is enough

/// Bytes of records in each waiting unit, oldest first, once a record that takes `len` bytes has joined.
pub(super) open spec fn sizes_with(st: &State, sh: &Shape, len: int) -> Seq<int> {
    let sizes = Seq::new(st.groups@.len(), |i: int| st.groups@[i].bytes as int);
    if joins(st, sh, len) {
        sizes.update(sizes.len() - 1, sizes.last() + len)
    } else {
        sizes.push(len)
    }
}

/// Blocks that `next_unit` takes for these units, if the first one starts at block `head`: a unit that does not fit
/// before the end of the ring has a pad unit before it, and goes to block 0.
pub(super) open spec fn placed(sh: &Shape, sizes: Seq<int>, head: int) -> int
    decreases sizes.len(),
{
    if sizes.len() == 0 {
        0
    } else {
        let blocks = unit(sh, sizes[0]);
        let pad = if head + blocks > sh.blocks { sh.blocks - head } else { 0 };
        pad + blocks + placed(sh, sizes.drop_first(), (head + pad + blocks) % sh.blocks as int)
    }
}

/// Twice the blocks of each unit.
pub(super) open spec fn twice(sh: &Shape, sizes: Seq<int>) -> int
    decreases sizes.len(),
{
    if sizes.len() == 0 {
        0
    } else {
        2 * unit(sh, sizes[0]) + twice(sh, sizes.drop_first())
    }
}

/// What `needed` returns is enough, wherever in the ring the first waiting unit starts.
proof fn needed_is_enough(st: &State, sh: &Shape, len: usize, need: u64, head: int)
    requires
        needed_pre(st, sh, len),
        needed_post(st, sh, len, need),
        0 <= head < sh.blocks,
    ensures
        placed(sh, sizes_with(st, sh, len as int), head) <= need,
{
    let sizes = sizes_with(st, sh, len as int);
    placed_is_at_most_twice(sh, sizes, head);
    twice_is_worst_with(st, sh, len as int, 0);
    assert(sizes.skip(0) =~= sizes);
}

proof fn placed_is_at_most_twice(sh: &Shape, sizes: Seq<int>, head: int)
    requires
        0 <= head < sh.blocks,
    ensures
        placed(sh, sizes, head) <= twice(sh, sizes),
    decreases sizes.len(),
{
    if sizes.len() > 0 {
        let blocks = unit(sh, sizes[0]);
        let pad = if head + blocks > sh.blocks { sh.blocks - head } else { 0 };
        placed_is_at_most_twice(sh, sizes.drop_first(), (head + pad + blocks) % sh.blocks as int);
    }
}

proof fn twice_is_worst_with(st: &State, sh: &Shape, len: int, i: int)
    requires
        0 <= i <= st.groups@.len(),
        joins(st, sh, len) ==> i < st.groups@.len(),
    ensures
        twice(sh, sizes_with(st, sh, len).skip(i)) == worst(sh, st.groups@, i) + worst_with(st, sh, len) - worst(
            sh,
            st.groups@,
            0,
        ),
    decreases st.groups@.len() - i,
{
    let sizes = sizes_with(st, sh, len);
    let rest = sizes.skip(i);
    assert(i < sizes.len() && rest[0] == sizes[i]);
    assert(rest.drop_first() =~= sizes.skip(i + 1));
    if i + 1 < sizes.len() {
        twice_is_worst_with(st, sh, len, i + 1);
    } else {
        assert(twice(sh, rest.drop_first()) == 0);
        assert(worst(sh, st.groups@, i + 1) == 0);
    }
}

/// The contracts on plain numbers, so that a slip in the specs shows here: 512-byte blocks, units of up to 64.
proof fn examples(st: &State)
    requires
        st.groups@.len() == 0,
        st.used == 244,
{
    let sh = Shape { bs: 512, blocks: 256, max_unit: 32728 };
    assert(shape_ok(&sh));
    assert(unit(&sh, 472) == 1);  // the header and 472 bytes are one block
    assert(unit(&sh, 473) == 2);
    assert(unit(&sh, 32728) == 64);
    // the unit has 6 blocks, so the worst case is 12: exactly what is free
    assert(unit(&sh, 3004) == 6);
    assert(room(st, &sh, 3000));
    assert(!room(st, &Shape { blocks: 255, ..sh }, 3000));
    // two units at the end of a ring: a pad of 5 blocks, then 6 and 6
    reveal_with_fuel(placed, 3);
    assert(placed(&sh, seq![3004, 3004], 251) == 5 + 6 + 6);
}

proof fn state_ok_is_enough(st: &State, sh: &Shape)
    requires
        state_ok(st, sh),
    ensures
        check_room_pre(st, sh),
{
    assert forall|len: int| 0 <= len <= sh.max_unit implies st.used + #[trigger] worst_with(st, sh, len)
        <= u64::MAX by {
        let bytes = if joins(st, sh, len) { st.groups@.last().bytes + len } else { len };
        assert((super::HDR + bytes + sh.bs - 1) / sh.bs as int <= 64) by (nonlinear_arith)
            requires
                super::HDR + bytes <= 64 * sh.bs,
                sh.bs > 0,
        ;
    }
}

// ------------------------------------------------------------ the bookkeeping

/// The same ring: units, blocks in use and head.
pub(super) open spec fn same_ring(a: &State, b: &State) -> bool {
    a.units@ == b.units@ && a.used == b.used && a.head == b.head
}

/// The device has fewer than `u64::MAX - 128` blocks, of at most 16 MiB.
pub(super) open spec fn of_pre(geo: Geometry) -> bool {
    &&& geo.blocks + 2 * super::MAX_UNIT_BLOCKS <= u64::MAX
    &&& geo.block_size <= 0x100_0000
}

/// The bytes of a unit: at least a block, and at most 64 blocks.
pub(super) proof fn unit_bytes(blocks: u32, bs: usize)
    requires
        1 <= blocks <= super::MAX_UNIT_BLOCKS,
        512 <= bs <= 0x100_0000,
    ensures
        bs <= blocks * bs <= super::MAX_UNIT_BLOCKS * bs <= 0x4000_0000,
{
    assert(bs <= blocks * bs <= 64 * bs) by (nonlinear_arith)
        requires
            1 <= blocks <= 64,
            0 < bs,
    ;
}

pub(super) open spec fn of_post(geo: Geometry, r: Result<Shape>) -> bool {
    r matches Ok(sh) ==> shape_ok(&sh) && sh.blocks == geo.blocks && sh.bs == geo.block_size && sh.blocks >= 4
}

pub(super) open spec fn new_pre(at: Position) -> bool {
    at.lsn >= 1
}

pub(super) open spec fn new_post(at: Position, r: State) -> bool {
    &&& r.units@.len() == 0
    &&& r.groups@.len() == 0
    &&& r.used == 0
    &&& r.head == at
    &&& r.next_lsn == at.lsn
    &&& r.durable == at.lsn - 1
    &&& forall|sh: &Shape| shape_ok(sh) && at.block < sh.blocks ==> #[trigger] state_ok(&r, sh)
}

pub(super) open spec fn push_pre(st: &State, unit: Unit) -> bool {
    st.used + unit.blocks <= u64::MAX
}

/// What `push` does: the unit is in the ring, and takes its blocks from those that were set aside.
pub(super) open spec fn push_post(old: &State, st: &State, unit: Unit) -> bool {
    &&& forall|sh: &Shape| #[trigger] takes(old, st, sh, unit.blocks as int)
    &&& counted(old) ==> counted(st)
    &&& st.units@ == old.units@.push(unit)
    &&& st.used == old.used + unit.blocks
    &&& st.head == old.head
    &&& st.groups@ == old.groups@
    &&& st.next_lsn == old.next_lsn
    &&& st.durable == old.durable
    &&& st.written == old.written
}

/// The unit lies inside the ring, and `used` is no more than the ring.
pub(super) open spec fn replayed_pre(st: &State, sh: &Shape, unit: Unit) -> bool {
    st.used <= sh.blocks && after_pre(sh, &unit)
}

/// What `replayed` does: the unit is in the ring if the ring has room for it, and then the head is behind it and
/// its last record is the last one of the log. Before the first append, this keeps `state_ok`.
pub(super) open spec fn replayed_post(old: &State, st: &State, sh: &Shape, unit: Unit, crc: u32, r: bool) -> bool {
    &&& state_ok(old, sh) && old.groups@.len() == 0 ==> state_ok(st, sh)
    &&& r == (old.used + unit.blocks <= sh.blocks)
    &&& st.groups@ == old.groups@
    &&& if r {
        &&& st.units@ == old.units@.push(unit)
        &&& st.used == old.used + unit.blocks
        &&& after_post(sh, &unit, crc, st.head)
        &&& st.next_lsn == st.head.lsn
        &&& st.durable == unit.last
    } else {
        same_ring(old, st) && st.next_lsn == old.next_lsn && st.durable == old.durable
    }
}

/// `check_room` took the record, and an LSN is left for it.
pub(super) open spec fn append_pre(st: &State, sh: &Shape, record: Vec<u8>) -> bool {
    &&& state_ok(st, sh)
    &&& room(st, sh, record@.len() as int)
    &&& st.next_lsn < u64::MAX
}

/// The contract of `append`: it keeps `state_ok`.
pub(super) open spec fn append_post(old: &State, st: &State, sh: &Shape, record: Vec<u8>, r: Lsn) -> bool {
    state_ok(st, sh) && appended(old, st, sh, record, r)
}

/// What `append` does: the record gets the next LSN and goes into the last group, or into a new one behind it.
pub(super) open spec fn appended(old: &State, st: &State, sh: &Shape, record: Vec<u8>, r: Lsn) -> bool {
    let len = 4 + record@.len() as int;
    let n = old.groups@.len() as int;
    &&& r == old.next_lsn
    &&& st.next_lsn == old.next_lsn + 1
    &&& st.durable == old.durable
    &&& same_ring(old, st)
    &&& if joins(old, sh, len) {
        &&& st.groups@.len() == n
        &&& forall|i: int| 0 <= i < n - 1 ==> st.groups@[i] == old.groups@[i]
        &&& st.groups@[n - 1].first == old.groups@[n - 1].first
        &&& st.groups@[n - 1].bytes == old.groups@[n - 1].bytes + len
        &&& st.groups@[n - 1].records@ == old.groups@[n - 1].records@.push(record)
    } else {
        &&& st.groups@.len() == n + 1
        &&& forall|i: int| 0 <= i < n ==> st.groups@[i] == old.groups@[i]
        &&& st.groups@[n].first == r
        &&& st.groups@[n].bytes == len
        &&& st.groups@[n].records@ =~= seq![record]
    }
}

pub(super) open spec fn next_group_pre(st: &State, sh: &Shape) -> bool {
    state_ok(st, sh) && st.groups@.len() > 0
}

/// The contract of `next_group`: it keeps `state_ok`, with the group out and twice the blocks of its unit set aside.
pub(super) open spec fn next_group_post(old: &State, st: &State, sh: &Shape, r: (Group, u64, bool)) -> bool {
    &&& kept(st, sh, 2 * r.1, r.0.records@.len() as int)
    &&& group_ok(sh, r.0)
    &&& r.0.first == st.head.lsn
    &&& group_taken(old, st, sh, r)
}

/// What `next_group` does: the oldest group leaves the queue, and the answer says what its unit needs.
pub(super) open spec fn group_taken(old: &State, st: &State, sh: &Shape, r: (Group, u64, bool)) -> bool {
    &&& r.0 == old.groups@[0]
    &&& st.groups@ == old.groups@.subrange(1, old.groups@.len() as int)
    &&& r.1 == unit(sh, r.0.bytes as int)
    &&& r.2 == (old.head.block + r.1 > sh.blocks)
    &&& same_ring(old, st)
    &&& st.next_lsn == old.next_lsn
    &&& st.written == old.written
}

/// The head is in the ring, and `b` is a block.
pub(super) open spec fn put_pad_pre(st: &State, sh: &Shape, b: &[u8]) -> bool {
    &&& shape_ok(sh)
    &&& st.head.block < sh.blocks
    &&& 1 <= st.head.lsn
    &&& st.used + sh.blocks - st.head.block <= u64::MAX
    &&& b.len() >= sh.bs
    &&& st.written < u64::MAX
}

/// What `put_pad` does: a pad unit takes the rest of the ring, the head is at block 0, and `b` holds its header.
pub(super) open spec fn put_pad_post(old: &State, st: &State, sh: &Shape, id: u64, before: &[u8], b: &[u8]) -> bool {
    let pad = Unit { at: old.head, blocks: (sh.blocks - old.head.block) as u64, last: (old.head.lsn - 1) as u64 };
    &&& takes(old, st, sh, pad.blocks as int)
    &&& st.units@ == old.units@.push(pad)
    &&& st.used == old.used + pad.blocks
    &&& after_post(sh, &pad, st.head.prev_crc, st.head)
    &&& st.groups@ == old.groups@
    &&& st.next_lsn == old.next_lsn
    &&& st.written == old.written + 1
    &&& encoded(id, before, b, &pad, super::PAD, Seq::empty(), st.head.prev_crc)
}

/// The unit lies inside the ring, `b` has room for it, and its numbers fit their fields.
pub(super) open spec fn put_unit_pre(st: &State, sh: &Shape, b: &[u8], group: &Group, blocks: u64) -> bool {
    &&& 0 < sh.blocks
    &&& st.head.block + blocks <= sh.blocks
    &&& st.used + blocks <= u64::MAX
    &&& st.written + blocks <= u64::MAX
    &&& 0 < group.records@.len() <= u32::MAX
    &&& group.first == st.head.lsn
    &&& group.first + group.records@.len() <= u64::MAX
    &&& super::HDR + taken(group.records@, 0) <= b.len()
    &&& taken(group.records@, 0) <= u32::MAX
}

/// What `put_unit` does: the unit of the group is in the ring at the old head, the head is behind it, and `b` holds
/// the unit. If the blocks and the records of the group were the ones set aside, `state_ok` holds again.
pub(super) open spec fn put_unit_post(
    old: &State,
    st: &State,
    sh: &Shape,
    id: u64,
    before: &[u8],
    b: &[u8],
    group: &Group,
    blocks: u64,
    r: Unit,
) -> bool {
    &&& kept(old, sh, blocks as int, group.records@.len() as int) ==> state_ok(st, sh)
    &&& r == Unit { at: old.head, blocks, last: (group.first + group.records@.len() - 1) as u64 }
    &&& st.units@ == old.units@.push(r)
    &&& st.used == old.used + blocks
    &&& after_post(sh, &r, st.head.prev_crc, st.head)
    &&& st.groups@ == old.groups@
    &&& st.next_lsn == old.next_lsn
    &&& st.written == old.written + blocks
    &&& encoded(id, before, b, &r, 0, group.records@, st.head.prev_crc)
}

/// A place where a unit starts: the head, or one of the units in the ring.
pub(super) open spec fn position_after_post(st: &State, r: Position) -> bool {
    r == st.head || exists|i: int| 0 <= i < st.units@.len() && r == (#[trigger] st.units@[i]).at
}

/// `used` is the blocks of the units in the ring.
pub(super) open spec fn counted(st: &State) -> bool {
    st.used == total(st.units@, 0)
}

/// The loop of `release`: some units are gone from the front, and `used` is the blocks of the rest.
pub(super) open spec fn releasing(old: &State, st: &State) -> bool {
    let i = old.units@.len() - st.units@.len();
    &&& 0 <= i <= old.units@.len()
    &&& forall|j: int| 0 <= j < st.units@.len() ==> st.units@[j] == old.units@[i + j]
    &&& st.used == total(old.units@, i)
    &&& st.head == old.head
    &&& st.groups@ == old.groups@
    &&& st.next_lsn == old.next_lsn
}

/// Until `release` stops, each turn of its loop takes one unit.
pub(super) open spec fn released(old: &State, st: &State, i: int) -> bool {
    st.units@.len() + i == old.units@.len()
}

/// The contract of `release`: it keeps `state_ok`, and no more blocks are in use than before.
pub(super) open spec fn release_post(old: &State, st: &State) -> bool {
    &&& forall|sh: &Shape| state_ok(old, sh) ==> #[trigger] state_ok(st, sh)
    &&& st.used <= old.used
    &&& releasing(old, st)
}

// ------------------------------------------------------------ why each step keeps `state_ok`

/// `b` is `a` without its first `k` elements, as far as the blocks go.
proof fn total_of_rest(a: Seq<Unit>, b: Seq<Unit>, k: int, i: int)
    requires
        0 <= k,
        0 <= i,
        b.len() == a.len() - k,
        forall|j: int| 0 <= j < b.len() ==> (#[trigger] b[j]).blocks == a[k + j].blocks,
    ensures
        total(b, i) == total(a, k + i),
    decreases b.len() - i,
{
    if i < b.len() {
        total_of_rest(a, b, k, i + 1);
    }
}

proof fn total_of_one_more(a: Seq<Unit>, u: Unit, i: int)
    requires
        0 <= i <= a.len(),
    ensures
        total(a.push(u), i) == total(a, i) + u.blocks,
    decreases a.len() - i,
{
    if i < a.len() {
        total_of_one_more(a, u, i + 1);
    } else {
        assert(total(a.push(u), i + 1) == 0);
    }
}

/// Blocks that were set aside pay for the unit that `push` put into the ring.
pub(super) proof fn push_keeps(old: &State, st: &State, unit: Unit)
    requires
        st.units@ == old.units@.push(unit),
        st.used == old.used + unit.blocks,
        st.head == old.head,
        st.groups@ == old.groups@,
        st.next_lsn == old.next_lsn,
    ensures
        forall|sh: &Shape| #[trigger] takes(old, st, sh, unit.blocks as int),
        counted(old) ==> counted(st),
{
    total_of_one_more(old.units@, unit, 0);
}

/// `b` is `a` without its first `k` groups, as far as the bytes go.
proof fn worst_of_rest(sh: &Shape, a: Seq<Group>, b: Seq<Group>, k: int, i: int)
    requires
        0 <= k,
        0 <= i,
        b.len() == a.len() - k,
        forall|j: int| 0 <= j < b.len() ==> (#[trigger] b[j]).bytes == a[k + j].bytes,
    ensures
        worst(sh, b, i) == worst(sh, a, k + i),
    decreases b.len() - i,
{
    if i < b.len() {
        worst_of_rest(sh, a, b, k, i + 1);
    }
}

/// `b` is `a` with other bytes in the last group, or with one group more.
proof fn worst_of_new_end(sh: &Shape, a: Seq<Group>, b: Seq<Group>, i: int)
    requires
        0 <= i < b.len(),
        a.len() == b.len() || a.len() + 1 == b.len(),
        forall|j: int| 0 <= j < b.len() - 1 ==> (#[trigger] b[j]).bytes == a[j].bytes,
    ensures
        worst(sh, b, i) - 2 * unit(sh, b.last().bytes as int) == worst(sh, a, i) - (if a.len() == b.len() {
            2 * unit(sh, a.last().bytes as int)
        } else {
            0
        }),
    decreases b.len() - i,
{
    if i < b.len() - 1 {
        worst_of_new_end(sh, a, b, i + 1);
    } else {
        assert(worst(sh, b, i + 1) == 0);
        assert(worst(sh, a, i + 1) == 0);
    }
}

proof fn taken_of_one_more(a: Seq<Vec<u8>>, r: Vec<u8>, i: int)
    requires
        0 <= i <= a.len(),
    ensures
        taken(a.push(r), i) == taken(a, i) + 4 + r.len(),
    decreases a.len() - i,
{
    if i < a.len() {
        taken_of_one_more(a, r, i + 1);
    } else {
        assert(taken(a.push(r), i + 1) == 0);
    }
}

/// Each record takes four bytes or more.
proof fn taken_counts(a: Seq<Vec<u8>>, i: int)
    requires
        0 <= i <= a.len(),
    ensures
        taken(a, i) >= 4 * (a.len() - i),
    decreases a.len() - i,
{
    if i < a.len() {
        taken_counts(a, i + 1);
    }
}

/// A unit of a group has at most 64 blocks, and they hold the header and the bytes.
proof fn unit_is_small(sh: &Shape, bytes: int)
    requires
        shape_ok(sh),
        0 <= bytes <= sh.max_unit,
    ensures
        1 <= unit(sh, bytes) <= super::MAX_UNIT_BLOCKS,
        super::HDR + bytes <= unit(sh, bytes) * sh.bs,
{
    let used = super::HDR + bytes;
    let bs = sh.bs as int;
    assert(1 <= (used + bs - 1) / bs <= 64 && used <= (used + bs - 1) / bs * bs) by (nonlinear_arith)
        requires
            0 < used <= 64 * bs,
            0 < bs,
    ;
}

pub(super) proof fn append_keeps(old: &State, st: &State, sh: &Shape, record: Vec<u8>, r: Lsn)
    requires
        append_pre(old, sh, record),
        appended(old, st, sh, record, r),
    ensures
        state_ok(st, sh),
{
    let len = 4 + record@.len() as int;
    let n = old.groups@.len() as int;
    worst_of_new_end(sh, old.groups@, st.groups@, 0);
    if joins(old, sh, len) {
        taken_of_one_more(old.groups@[n - 1].records@, record, 0);
    } else {
        assert(taken(seq![record], 1) == 0);
    }
    assert forall|i: int| 0 <= i < st.groups@.len() implies group_ok(sh, #[trigger] st.groups@[i]) by {
        if i < n - 1 {
            assert(group_ok(sh, old.groups@[i]));
        }
    }
}

/// What `next_group` leaves: the group is out, with twice the blocks of its unit set aside.
pub(super) proof fn next_group_keeps(old: &State, st: &State, sh: &Shape, r: (Group, u64, bool))
    requires
        next_group_pre(old, sh),
        group_taken(old, st, sh, r),
    ensures
        next_group_post(old, st, sh, r),
{
    worst_of_rest(sh, old.groups@, st.groups@, 1, 0);
    assert(group_ok(sh, old.groups@[0]));
    assert forall|i: int| 0 <= i < st.groups@.len() implies group_ok(sh, #[trigger] st.groups@[i]) by {
        assert(group_ok(sh, old.groups@[i + 1]));
    }
}

/// What `next_group` left is what `put_unit` needs, once the unit fits before the end of the ring.
proof fn put_unit_is_ready(st: &State, sh: &Shape, b: &[u8], group: &Group, blocks: u64)
    requires
        kept(st, sh, blocks as int, group.records@.len() as int),
        group_ok(sh, *group),
        group.first == st.head.lsn,
        blocks == unit(sh, group.bytes as int),
        st.head.block + blocks <= sh.blocks,
        b.len() >= blocks * sh.bs,
        st.written + blocks <= u64::MAX,
    ensures
        put_unit_pre(st, sh, b, group, blocks),
{
    unit_is_small(sh, group.bytes as int);
    taken_counts(group.records@, 0);
}

pub(super) proof fn release_keeps(old: &State, st: &State)
    requires
        counted(old),
        releasing(old, st),
    ensures
        release_post(old, st),
{
    let i = old.units@.len() - st.units@.len();
    total_of_rest(old.units@, st.units@, i, 0);
    total_from(old.units@, 0, i);
}

/// The blocks of the units from `i` on are among those from `j` on, for `j <= i`.
proof fn total_from(a: Seq<Unit>, j: int, i: int)
    requires
        0 <= j <= i,
    ensures
        total(a, i) <= total(a, j),
    decreases i - j,
{
    if j < i {
        total_from(a, j + 1, i);
    }
}

// If a function loses its contract, Verus refuses these calls. Without them, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn check_header_keeps_its_contract(sh: &Shape, id: u64, b: &[u8], at: Position) -> (r: Option<u64>)
    requires
        check_header_pre(sh, b, at),
    ensures
        r matches Some(n) ==> {
            &&& 1 <= n
            &&& at.block + n <= sh.blocks
            &&& u32_in(b, 28) <= sh.max_unit
            &&& super::HDR + u32_in(b, 28) <= n * sh.bs
        },
{
    let r = sh.check_header(id, b, at);
    proof {
        if let Some(n) = r {
            header_is_enough(sh, id, b, at, n);
        }
    }
    r
}

/// A unit that `check_unit` returns can go into the ring by `replayed`.
#[expect(dead_code, reason = "only Verus reads it")]
fn check_unit_keeps_its_contract(sh: &Shape, id: u64, b: &[u8], at: Position, blocks: u64) -> (r: Option<Unit>)
    requires
        check_unit_pre(sh, b, at, blocks),
    ensures
        r matches Some(u) ==> after_pre(sh, &u) && u.at == at,
{
    sh.check_unit(id, b, at, blocks)
}

#[expect(dead_code, reason = "only Verus reads it")]
fn needed_keeps_its_contract(st: &State, sh: &Shape, len: usize) -> (r: u64)
    requires
        state_ok(st, sh),
        len <= sh.max_unit,
    ensures
        needed_post(st, sh, len, r),
{
    proof { state_ok_is_enough(st, sh); }
    st.needed(sh, len)
}

#[expect(dead_code, reason = "only Verus reads it")]
fn check_room_keeps_its_contract(st: &State, sh: &Shape, len: usize) -> (r: Result<()>)
    requires
        state_ok(st, sh),
    ensures
        check_room_post(st, sh, len, r),
{
    proof { state_ok_is_enough(st, sh); }
    st.check_room(sh, len)
}

/// A new log, then units from a replay: `state_ok` holds from the start. `Wal::with` and `Wal::open` make these
/// calls, with units that `check_unit` returned.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_replay_keeps_state_ok(geo: Geometry, at: Position, unit: Unit, crc: u32) -> (r: Option<(Shape, State, bool)>)
    requires
        of_pre(geo),
        new_pre(at),
        at.block < geo.blocks,
    ensures
        r matches Some((sh, st, _)) ==> state_ok(&st, &sh),
{
    let Ok(sh) = Shape::of(geo) else {
        return None;
    };
    let mut st = State::new(at);
    let mut fits = false;
    if unit.at.block < sh.blocks && unit.blocks <= sh.blocks - unit.at.block && unit.last < u64::MAX {
        fits = st.replayed(&sh, unit, crc);
    }
    Some((sh, st, fits))
}

/// A record that `check_room` takes can be appended, and `state_ok` still holds.
#[expect(dead_code, reason = "only Verus reads it")]
fn an_append_keeps_state_ok(st: &mut State, sh: &Shape, record: Vec<u8>) -> (r: Option<Lsn>)
    requires
        state_ok(old(st), sh),
        old(st).next_lsn < u64::MAX,
    ensures
        state_ok(final(st), sh),
{
    proof { state_ok_is_enough(st, sh); }
    if st.check_room(sh, record.len()).is_err() {
        return None;
    }
    Some(st.append(sh, record))
}

/// The steps of `Wal::next_unit`, in its order: a group that waits goes into the ring with at most the blocks that
/// `check_room` counted for it, a pad unit included. So the worst case is enough, and `state_ok` still holds.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_write_keeps_state_ok(st: &mut State, sh: &Shape, id: u64, pad: &mut [u8], b: &mut [u8]) -> (r: Unit)
    requires
        state_ok(old(st), sh),
        old(st).groups@.len() > 0,
        old(pad).len() == sh.bs,
        old(b).len() == super::MAX_UNIT_BLOCKS * sh.bs,
        old(st).written + 2 * super::MAX_UNIT_BLOCKS <= u64::MAX,
    ensures
        state_ok(final(st), sh),
{
    let (group, blocks, wraps) = st.next_group(sh);
    proof {
        unit_is_small(sh, group.bytes as int);
        assert(blocks * sh.bs <= 64 * sh.bs) by (nonlinear_arith)
            requires
                blocks <= 64,
                sh.bs > 0,
        ;
    }
    if wraps {
        st.put_pad(sh, id, pad);
        // block 0: the pad took the rest of the ring
        proof { vstd::arithmetic::div_mod::lemma_mod_self_0(sh.blocks as int); }
    }
    proof { put_unit_is_ready(st, sh, b, &group, blocks); }
    st.put_unit(sh, id, b, &group, blocks)
}

#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn a_release_keeps_state_ok(st: &mut State, sh: &Shape, lsn: Lsn)
    requires
        state_ok(old(st), sh),
    ensures
        state_ok(final(st), sh),
        final(st).used <= old(st).used,
{
    let pos = st.position_after(lsn);
    st.release(pos);
}

/// A pad unit that was written passes `check_header` with the rest of the ring, which is its block count.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_pad_header_passes(sh: &Shape, id: u64, b: &mut [u8], unit: &Unit) -> (r: Option<u64>)
    requires
        check_header_pre(sh, old(b), unit.at),
        unit.blocks == sh.blocks - unit.at.block,
    ensures
        r == Some(unit.blocks),
{
    super::encode(id, b, unit, super::PAD, &[]);
    assert(super::PAD & super::PAD != 0) by (bit_vector);
    sh.check_header(id, b, unit.at)
}

/// A unit of records that was written passes `check_header` with its block count: the blocks its records need,
/// if they fit a unit and the unit ends before the ring does.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_unit_header_passes(sh: &Shape, id: u64, b: &mut [u8], unit: &Unit, records: &[Vec<u8>]) -> (r: Option<u64>)
    requires
        check_header_pre(sh, old(b), unit.at),
        encode_pre(old(b), records),
        taken(records@, 0) <= sh.max_unit,
        unit.blocks == self::unit(sh, taken(records@, 0) as int),
        unit.at.block + unit.blocks <= sh.blocks,
    ensures
        r == Some(unit.blocks),
{
    super::encode(id, b, unit, 0, records);
    assert(0u32 & super::PAD == 0) by (bit_vector);
    sh.check_header(id, b, unit.at)
}

} // verus!
