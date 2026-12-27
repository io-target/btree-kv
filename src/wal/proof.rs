//! What Verus proves about the log: the check of a unit's header, [`Shape::check_header`](super::Shape::check_header),
//! and of a whole unit, [`Shape::check_unit`](super::Shape::check_unit); and the room rule,
//! [`State::needed`](super::State::needed) and [`State::check_room`](super::State::check_room). Only the feature
//! `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts: a plain build
//! erases them.

use super::{Error, Group, Position, Result, Shape, State, Unit};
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
    let bytes = taken(records@, 0) as int;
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

/// What the log keeps true: no group is larger than a unit, and the blocks in use and the worst case stay so far below
/// `u64::MAX` that one more unit can be counted.
pub(super) open spec fn state_ok(st: &State, sh: &Shape) -> bool {
    &&& shape_ok(sh)
    &&& forall|i: int| 0 <= i < st.groups@.len() ==> (#[trigger] st.groups@[i]).bytes <= sh.max_unit
    &&& st.used + worst(sh, st.groups@, 0) + 2 * 64 <= u64::MAX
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
