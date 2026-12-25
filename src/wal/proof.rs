//! What Verus proves about the log: the check of a unit's header, [`Shape::check_header`](super::Shape::check_header),
//! and the room rule, [`State::needed`](super::State::needed) and [`State::check_room`](super::State::check_room).
//! Only the feature `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts:
//! a plain build erases them.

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

// Trusted: `vstd` has no contract for `div_ceil`. This is what the standard library documents: the quotient, rounded up.
pub assume_specification[ usize::div_ceil ](a: usize, b: usize) -> (r: usize)
    requires
        b != 0,
    ensures
        r == (a + b - 1) / b as int,
;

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

/// `b` holds the whole first block, and `at` lies in the ring. `at` can come from the device, and nothing checks it
/// before: `read_unit` reads the block at `at.block` first, and a device refuses a block past its end.
pub(super) open spec fn check_header_pre(sh: &Shape, b: &[u8], at: Position) -> bool {
    &&& shape_ok(sh)
    &&& b.len() >= sh.bs
    &&& at.block < sh.blocks
}

/// The unit states no more bytes than fit into a unit, and does not cross the end of the ring. It is a pad unit, which
/// has no records and takes the rest of the ring, or has the blocks that its bytes need. `header_is_enough` says what
/// follows.
pub(super) open spec fn check_header_post(sh: &Shape, b: &[u8], at: Position, r: Option<u64>) -> bool {
    r matches Some(n) ==> {
        let bytes = u32_in(b, 28);
        &&& bytes <= sh.max_unit
        &&& at.block + n <= sh.blocks
        &&& (bytes == 0 && at.block + n == sh.blocks) || n == unit(sh, bytes as int)
    }
}

/// A unit that `check_header` accepts has a block, and its blocks hold the header and the bytes of records it states.
proof fn header_is_enough(sh: &Shape, b: &[u8], at: Position, n: u64)
    requires
        check_header_pre(sh, b, at),
        check_header_post(sh, b, at, Some(n)),
    ensures
        1 <= n,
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
            header_is_enough(sh, b, at, n);
        }
    }
    r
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

} // verus!
