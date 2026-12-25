//! What Verus proves about the decoder of a batch: [`decode`](super::decode) and the functions it calls. Only the
//! feature `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts: a plain
//! build erases them.

use vstd::prelude::*;

use super::Op;

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. Their fields stay visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExOp<'a>(Op<'a>);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExError(crate::tree::Error);

/// The length stored in the 4 bytes at `at`.
pub open(super) spec fn len_at(s: Seq<u8>, at: int) -> int {
    vstd::bytes::spec_u32_from_le_bytes(seq![s[at], s[at + 1], s[at + 2], s[at + 3]]) as int
}

/// `n`, if `s` has so many bytes.
pub open(super) spec fn fits(s: Seq<u8>, n: int) -> Option<int> {
    if n <= s.len() { Some(n) } else { None }
}

/// The size of the operation `s` begins with, or `None` if it does not begin with a whole one.
pub open(super) spec fn op_size(s: Seq<u8>) -> Option<int> {
    if s.len() >= 5 && s[0] == 2 {
        fits(s, 5 + len_at(s, 1))
    } else if s.len() >= 9 && (s[0] == 1 || s[0] == 3) {
        fits(s, 9 + len_at(s, 1) + len_at(s, 5))
    } else {
        None
    }
}

/// `op` is the operation `s` begins with, and its slices are the bytes of `s` right after the lengths.
pub open(super) spec fn op_reads(op: Op, s: Seq<u8>) -> bool {
    let n = len_at(s, 1);
    match op {
        Op::Put { key, val } => s[0] == 1 && key@ =~= s.subrange(9, 9 + n) && val@ =~= s.subrange(
            9 + n,
            9 + n + len_at(s, 5),
        ),
        Op::Del { key } => s[0] == 2 && key@ =~= s.subrange(5, 5 + n),
        Op::DelRange { start, end } => s[0] == 3 && start@ =~= s.subrange(9, 9 + n) && end@
            =~= s.subrange(9 + n, 9 + n + len_at(s, 5)),
    }
}

/// `s` is whole operations from its first byte to its last.
pub open(super) spec fn whole_ops(s: Seq<u8>) -> bool
    decreases s.len(),
{
    s.len() == 0 || (op_size(s) matches Some(n) && whole_ops(s.skip(n)))
}

/// Where the operations of the batch `bytes` begin.
pub open(super) spec fn ops_at(bytes: Seq<u8>) -> int {
    4 + len_at(bytes, 0)
}

/// `bytes` begins with a whole payload.
pub open(super) spec fn has_payload(bytes: Seq<u8>) -> bool {
    bytes.len() >= 4 && ops_at(bytes) <= bytes.len()
}

/// The contract of `take`: `Some` exactly when there are `n` bytes. `before` and `after` are what `b` holds.
pub open(super) spec fn take_post(before: Seq<u8>, after: Seq<u8>, n: usize, r: Option<&[u8]>) -> bool {
    match r {
        Some(head) => n <= before.len() && head@ == before.take(n as int) && after == before.skip(n as int),
        None => n > before.len() && after == before,
    }
}

/// The contract of `take_len`: `Some` exactly when there are 4 bytes.
pub open(super) spec fn take_len_post(before: Seq<u8>, after: Seq<u8>, r: Option<usize>) -> bool {
    match r {
        Some(n) => before.len() >= 4 && n == len_at(before, 0) && after == before.skip(4),
        None => before.len() < 4,
    }
}

/// The contract of `next_op`: `Some` exactly when `before` begins with a whole operation, and then with that one.
pub open(super) spec fn next_op_post(before: Seq<u8>, after: Seq<u8>, r: Option<Op>) -> bool {
    match r {
        Some(op) => op_size(before) matches Some(n) && op_reads(op, before) && after =~= before.skip(n),
        None => op_size(before) is None,
    }
}

/// `payload` and `ops` are the two parts of `bytes`.
pub open(super) spec fn parts(bytes: Seq<u8>, payload: Seq<u8>, ops: Seq<u8>) -> bool {
    &&& has_payload(bytes)
    &&& payload =~= bytes.subrange(4, ops_at(bytes))
    &&& ops =~= bytes.skip(ops_at(bytes))
}

/// The contract of `decode`: `Ok` exactly when `bytes` is a payload and whole operations, and then with these parts.
pub open(super) spec fn decode_post(bytes: Seq<u8>, r: crate::tree::Result<(&[u8], super::Ops)>) -> bool {
    match r {
        Ok((payload, ops)) => parts(bytes, payload@, ops.0@) && whole_ops(ops.0@),
        Err(_) => !(has_payload(bytes) && whole_ops(bytes.skip(ops_at(bytes)))),
    }
}

/// What holds in the loop of `decode`: `ops` is whole operations exactly when `rest`, not yet read, is.
pub open(super) spec fn decode_inv(bytes: Seq<u8>, payload: Seq<u8>, ops: super::Ops, rest: Seq<u8>) -> bool {
    parts(bytes, payload, ops.0@) && whole_ops(ops.0@) == whole_ops(rest)
}

/// The contracts on plain numbers, so that a slip in the format shows here.
proof fn examples(s: Seq<u8>) {
    assert(!has_payload(seq![0u8, 0, 0]));  // no room for the length
    assert(whole_ops(seq![]));
    assert(!whole_ops(seq![4u8, 0, 0, 0, 0, 0, 0, 0, 0]));  // no operation is a 4
    if len_at(s, 1) == 1 && len_at(s, 5) == 2 {
        assert(s.len() == 6 && s[0] == 2 ==> op_size(s) == Some(6int));
        assert(s.len() == 5 && s[0] == 2 ==> op_size(s) is None);  // the key is cut off
        assert(s.len() == 20 && s[0] == 1 ==> op_size(s) == Some(12int));  // more follows
        assert(s.len() == 11 && s[0] == 3 ==> op_size(s) is None);  // one byte short
    }
}

/// `part` is a piece of `bytes`.
pub open(super) spec fn inside(part: Seq<u8>, bytes: Seq<u8>) -> bool {
    exists|at: int|
        0 <= at <= bytes.len() - part.len() && part == #[trigger] bytes.subrange(at, at + part.len())
}

/// Every slice of `op` is a piece of `bytes`.
pub open(super) spec fn op_inside(op: Op, bytes: Seq<u8>) -> bool {
    match op {
        Op::Put { key, val } => inside(key@, bytes) && inside(val@, bytes),
        Op::Del { key } => inside(key@, bytes),
        Op::DelRange { start, end } => inside(start@, bytes) && inside(end@, bytes),
    }
}

/// An operation read from the end of `bytes` that begins at `at` lies inside `bytes`.
proof fn op_of_a_tail_is_inside(op: Op, bytes: Seq<u8>, at: int)
    requires
        0 <= at <= bytes.len(),
        op_size(bytes.skip(at)) is Some,
        op_reads(op, bytes.skip(at)),
    ensures
        op_inside(op, bytes),
{
    let s = bytes.skip(at);
    let n = len_at(s, 1);
    let first = if s[0] == 2 { 5int } else { 9int };
    assert(s.subrange(first, first + n) =~= bytes.subrange(at + first, at + first + n));
    if s[0] != 2 {
        let m = len_at(s, 5);
        assert(s.subrange(9 + n, 9 + n + m) =~= bytes.subrange(at + 9 + n, at + 9 + n + m));
    }
}

/// What a caller of `decode` relies on: the payload and every key and value lie inside `bytes`, and `next_op` never
/// gives `None` before the bytes end, which [`Ops`](super::Ops) asserts.
// If a function here loses its contract, Verus refuses its caller, and this is the caller of `decode`.
#[expect(dead_code, reason = "only Verus reads it")]
fn walk_after_decode(bytes: &[u8]) {
    if let Ok((_payload, ops)) = super::decode(bytes) {
        assert(inside(_payload@, bytes@));
        let mut b = ops.0;
        while !b.is_empty()
            invariant
                whole_ops(b@),
                b.len() <= bytes.len(),
                b@ == bytes@.skip(bytes.len() - b.len()),
            decreases b.len(),
        {
            let ghost at = bytes.len() - b.len();
            // Verus accepts `unwrap` only on what it has proved to be `Some`
            let _op = super::next_op(&mut b).unwrap();
            proof {
                op_of_a_tail_is_inside(_op, bytes@, at);
            }
            assert(op_inside(_op, bytes@));
            assert(b@ =~= bytes@.skip(bytes.len() - b.len()));
        }
    }
}

} // verus!
