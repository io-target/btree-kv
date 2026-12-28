//! What Verus proves about a batch: every function of the module has its contract here. Only the feature `verify`
//! compiles this file, and only `cargo verus verify --features verify` reads the contracts: a plain build erases them.

use vstd::prelude::*;

use super::{Batch, Op};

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
pub open(super) spec fn decode_inv(bytes: Seq<u8>, payload: Seq<u8>, ops: Seq<u8>, rest: Seq<u8>) -> bool {
    parts(bytes, payload, ops) && whole_ops(ops) == whole_ops(rest)
}

/// The lengths of `a` and `b` fit their fields.
pub open(super) spec fn fit(a: &[u8], b: &[u8]) -> bool {
    a.len() <= u32::MAX && b.len() <= u32::MAX
}

/// The contract of `put`, `del` and `del_range`: the batch is as before, with one whole operation more at its end,
/// and that one reads as `op`. `after` is the batch that is returned. What the caller does with it is what happens
/// to the batch the call was made on: `ends` and `ends_as` are the two when the caller is done.
pub open(super) spec fn added(before: &Batch, after: &Batch, ends: Batch, ends_as: Batch, op: Op) -> bool {
    let n = before.buf@.len() as int;
    let new = after.buf@.skip(n);
    &&& ends == ends_as
    &&& after.ops_at == before.ops_at
    &&& after.max == before.max
    &&& n <= after.buf@.len()
    &&& after.buf@.take(n) =~= before.buf@
    &&& op_size(new) == Some(new.len() as int)
    &&& op_reads(op, new)
}

/// The length of the payload fits its field, and a buffer for it can be asked for.
pub open(super) spec fn payload_fits(payload: &[u8]) -> bool {
    payload.len() <= u32::MAX && payload.len() + 68 <= usize::MAX
}

/// The contract of `with_payload`: a batch with this payload and no operation.
pub open(super) spec fn new_post(payload: &[u8], r: Batch) -> bool {
    &&& parts(r.buf@, payload@, Seq::empty())
    &&& r.ops_at == ops_at(r.buf@)
    &&& r.max == super::MAX_BATCH
}

/// The contract of `clear`: the same payload, and no operation. What the operations were does not count.
pub open(super) spec fn clear_post(before: &Batch, after: &Batch) -> bool {
    payload_whole(before) ==> {
        &&& checked(after)
        &&& after.ops_at == before.ops_at
        &&& after.max == before.max
        &&& after.buf@ =~= before.buf@.take(before.ops_at as int)
        &&& ops_of(after) == Seq::<Said>::empty()
    }
}

/// The contract of `is_empty`. A batch with a length that was cut has no list of operations to speak of.
pub open(super) spec fn is_empty_post(b: &Batch, r: bool) -> bool {
    checked(b) ==> r == (ops_of(b) == Seq::<Said>::empty())
}

/// The contract of `into_bytes`.
pub open(super) spec fn into_bytes_post(b: Batch, r: Vec<u8>) -> bool {
    r@ == b.buf@
}

/// What `ops` asks: a batch within its limit is a checked one. In a larger one a length may be cut.
pub open(super) spec fn ops_pre(b: &Batch) -> bool {
    b.buf@.len() <= b.max ==> checked(b)
}

/// The contract of `ops`: all operations of the batch, or `BatchTooLarge` exactly when it is over its limit.
pub open(super) spec fn ops_post(b: &Batch, r: crate::tree::Result<super::Ops>) -> bool {
    match r {
        Ok(ops) => b.buf@.len() <= b.max && ops.0@ =~= b.buf@.skip(b.ops_at as int),
        Err(e) => b.buf@.len() > b.max && e == crate::tree::Error::BatchTooLarge,
    }
}

impl<'a> super::Ops<'a> {
    /// The bytes are whole operations. Verus checks it wherever an `Ops` is made or changed.
    #[verifier::type_invariant]
    pub open(super) spec fn whole(self) -> bool {
        whole_ops(self.0@)
    }
}

/// The contract of `Ops::next`: the first of the operations, and it leaves the others. `None` only at the end.
pub open(super) spec fn next_post(before: &super::Ops, after: &super::Ops, r: Option<Op>) -> bool {
    match r {
        Some(op) => listed(before.0@) == seq![said(op)] + listed(after.0@),
        None => before.0@.len() == 0 && after.0@.len() == 0,
    }
}

/// The operations in `s`, as `next` gives them.
pub open(super) spec fn ops_in<'a>(s: Seq<u8>) -> Seq<Op<'a>>
    decreases s.len(),
{
    match op_size(s) {
        Some(n) if s.len() > 0 => seq![choose|op: Op<'a>| op_reads(op, s)] + ops_in(s.skip(n)),
        _ => Seq::empty(),
    }
}

/// Only one operation reads as `s`: two slices with the same bytes are equal to Verus.
pub proof fn one_op_reads<'a>(s: Seq<u8>)
    ensures
        forall|a: Op<'a>, b: Op<'a>| #[trigger] op_reads(a, s) && #[trigger] op_reads(b, s) ==> a == b,
{
    assert forall|a: Op<'a>, b: Op<'a>| #[trigger] op_reads(a, s) && #[trigger] op_reads(b, s) implies a == b by {
        match (a, b) {
            (Op::Put { key, val }, Op::Put { key: k, val: v }) => assert(key =~= k && val =~= v),
            (Op::Del { key }, Op::Del { key: k }) => assert(key =~= k),
            (Op::DelRange { start, end }, Op::DelRange { start: k, end: e }) => assert(start =~= k && end =~= e),
            _ => {},
        }
    }
}

/// What the iterator says of itself to `vstd`, whose contract of `Iterator::next` then holds for `Ops::next` too.
// A plain build of `vstd` has no such trait.
#[cfg(verus_only)]
impl<'a> vstd::std_specs::iter::IteratorSpecImpl for super::Ops<'a> {
    open(super) spec fn obeys_prophetic_iter_laws(&self) -> bool {
        true
    }

    open(super) spec fn remaining(&self) -> Seq<Op<'a>> {
        ops_in(self.0@)
    }

    open(super) spec fn produces(&self) -> Seq<bool> {
        Seq::new(ops_in(self.0@).len(), |i| true)
    }

    open(super) spec fn decrease(&self) -> Option<nat> {
        Some(self.0@.len())
    }

    open(super) spec fn peek(&self, index: int) -> Option<Op<'a>> {
        None
    }
}

/// The contract of `as_bytes`.
pub open(super) spec fn bytes_post(b: &Batch, r: &[u8]) -> bool {
    r@ == b.buf@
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

// ------------------------------------------------------------ what was put comes back

/// An operation as values: what [`Op`] holds, without the bytes it lies in.
#[expect(dead_code, reason = "only Verus reads it")]
pub enum Said {
    Put { key: Seq<u8>, val: Seq<u8> },
    Del { key: Seq<u8> },
    DelRange { start: Seq<u8>, end: Seq<u8> },
}

pub open spec fn said(op: Op) -> Said {
    match op {
        Op::Put { key, val } => Said::Put { key: key@, val: val@ },
        Op::Del { key } => Said::Del { key: key@ },
        Op::DelRange { start, end } => Said::DelRange { start: start@, end: end@ },
    }
}

/// The operation `s` begins with.
pub open(super) spec fn first(s: Seq<u8>) -> Said {
    let n = len_at(s, 1);
    let (a, b) = (s.subrange(9, 9 + n), s.subrange(9 + n, 9 + n + len_at(s, 5)));
    if s[0] == 2 {
        Said::Del { key: s.subrange(5, 5 + n) }
    } else if s[0] == 1 {
        Said::Put { key: a, val: b }
    } else {
        Said::DelRange { start: a, end: b }
    }
}

/// The operations in `s`, in order.
pub open(super) spec fn listed(s: Seq<u8>) -> Seq<Said>
    decreases s.len(),
{
    match op_size(s) {
        Some(n) if s.len() > 0 => seq![first(s)] + listed(s.skip(n)),
        _ => Seq::empty(),
    }
}

/// The batch begins with a whole payload, and `ops_at` is where that ends.
pub open(super) spec fn payload_whole(b: &Batch) -> bool {
    has_payload(b.buf@) && b.ops_at == ops_at(b.buf@)
}

/// The batch is what `decode` takes: a payload, then whole operations from `ops_at` on.
pub open(super) spec fn checked(b: &Batch) -> bool {
    payload_whole(b) && whole_ops(b.buf@.skip(b.ops_at as int))
}

/// The operations of a batch, in order.
pub open(super) spec fn ops_of(b: &Batch) -> Seq<Said> {
    listed(b.buf@.skip(b.ops_at as int))
}

/// More bytes after a whole operation leave it as it is.
proof fn first_stays(s: Seq<u8>, t: Seq<u8>)
    requires
        op_size(s) is Some,
    ensures
        op_size(s + t) == op_size(s),
        first(s + t) == first(s),
{
    let u = s + t;
    let n = len_at(s, 1);
    assert(len_at(u, 1) == n);
    if s[0] == 2 {
        assert(u.subrange(5, 5 + n) =~= s.subrange(5, 5 + n));
    } else {
        let m = len_at(s, 5);
        assert(len_at(u, 5) == m);
        assert(u.subrange(9, 9 + n) =~= s.subrange(9, 9 + n));
        assert(u.subrange(9 + n, 9 + n + m) =~= s.subrange(9 + n, 9 + n + m));
    }
}

/// One whole operation `t` after whole operations `s` is the last of the operations then.
proof fn one_more(s: Seq<u8>, t: Seq<u8>)
    requires
        whole_ops(s),
        op_size(t) == Some(t.len() as int),
    ensures
        whole_ops(s + t),
        listed(s + t) == listed(s).push(first(t)),
    decreases s.len(),
{
    if s.len() == 0 {
        reveal_with_fuel(listed, 2);
        reveal_with_fuel(whole_ops, 2);
        assert(s + t =~= t);
        assert(t.skip(t.len() as int).len() == 0);
        assert(listed(t) =~= seq![first(t)]);
    } else {
        let n = op_size(s).unwrap();
        first_stays(s, t);
        one_more(s.skip(n), t);
        assert((s + t).skip(n) =~= s.skip(n) + t);
        assert(listed(s + t) =~= listed(s).push(first(t)));
    }
}

/// An operation that reads as `op` is `op`.
proof fn read_is_first(op: Op, s: Seq<u8>)
    requires
        op_size(s) is Some,
        op_reads(op, s),
    ensures
        said(op) == first(s),
{
}

/// What `put`, `del` and `del_range` promise is enough: a checked batch stays one, keeps its payload, and has `op`
/// as its last operation, after the ones it had.
proof fn added_is_last(before: &Batch, after: &Batch, op: Op)
    requires
        checked(before),
        added(before, after, *after, *after, op),
    ensures
        checked(after),
        after.buf@.take(after.ops_at as int) == before.buf@.take(before.ops_at as int),
        ops_of(after) == ops_of(before).push(said(op)),
{
    let at = before.ops_at as int;
    let (s, t) = (before.buf@.skip(at), after.buf@.skip(before.buf@.len() as int));
    read_is_first(op, t);
    one_more(s, t);
    assert(after.buf@ =~= before.buf@ + t);
    assert(after.buf@.skip(at) =~= s + t);
    assert(after.buf@.take(at) =~= before.buf@.take(at));
    assert(len_at(after.buf@, 0) == len_at(before.buf@, 0));
}

/// The iterator gives all operations in the order of `listed`, and then `None`.
#[expect(clippy::while_let_on_iterator, reason = "the invariant speaks of what `ops` has left")]
fn next_gives_all_in_order(ops: super::Ops) -> (r: Ghost<Seq<Said>>)
    ensures
        r@ == listed(ops.0@),
{
    let mut ops = ops;
    let ghost all = listed(ops.0@);
    let ghost mut got = Seq::<Said>::empty();
    while let Some(_op) = ops.next()
        invariant
            got + listed(ops.0@) =~= all,
        ensures
            got =~= all,
        decreases ops.0.len(),
    {
        proof {
            got = got.push(said(_op));
        }
    }
    Ghost(got)
}

/// A new batch is a checked one, with its payload and no operation.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_new_batch_is_checked(payload: &[u8]) -> (b: Batch)
    requires
        payload_fits(payload),
    ensures
        checked(&b),
        b.buf@.subrange(4, b.ops_at as int) == payload@,
        ops_of(&b) == Seq::<Said>::empty(),
{
    let b = Batch::with_payload(payload);
    assert(b.buf@.skip(b.ops_at as int).len() == 0);
    b
}

/// A cleared batch can be used again: it is a checked one with its payload, is empty, and `ops` gives no operation.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_cleared_batch_is_empty(b: &mut Batch)
    requires
        payload_whole(old(b)),
        old(b).ops_at <= old(b).max,
    ensures
        checked(final(b)),
{
    let ghost payload = b.buf@.take(b.ops_at as int);
    b.clear();
    let _empty = b.is_empty();
    assert(_empty);
    match b.ops() {
        Ok(_ops) => {
            let _got = next_gives_all_in_order(_ops);
            assert(_got@ == Seq::<Said>::empty());
        },
        Err(_) => {
            assert(false);
        },
    }
    assert(b.buf@ == payload);
}

/// The round trip of a batch: after `put`, `del` and `del_range`, `decode` takes the bytes and gives the payload, and
/// the iterator gives the operations the batch had, then these three in this order.
#[expect(dead_code, reason = "only Verus reads it")]
fn put_del_del_range_come_back(b: &mut Batch, key: &[u8], val: &[u8], gone: &[u8], start: &[u8], end: &[u8])
    requires
        checked(old(b)),
        fit(key, val),
        fit(gone, start),
        fit(end, end),
{
    let ghost had = *b;
    b.put(key, val);
    let ghost with_put = *b;
    proof {
        added_is_last(&had, &with_put, Op::Put { key, val });
    }
    b.del(gone);
    let ghost with_del = *b;
    proof {
        added_is_last(&with_put, &with_del, Op::Del { key: gone });
    }
    b.del_range(start, end);
    proof {
        added_is_last(&with_del, b, Op::DelRange { start, end });
    }
    match super::decode(b.as_bytes()) {
        Ok((_payload, _ops)) => {
            assert(_payload@ == had.buf@.subrange(4, had.ops_at as int));
            let _got = next_gives_all_in_order(_ops);
            assert(_got@ == ops_of(&had).push(Said::Put { key: key@, val: val@ }).push(
                Said::Del { key: gone@ },
            ).push(Said::DelRange { start: start@, end: end@ }));
        },
        Err(_) => {
            assert(false);
        },
    }
}

} // verus!
