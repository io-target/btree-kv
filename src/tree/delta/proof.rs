//! What Verus proves about the decoders of a delta page: [`entries`](super::entries) and the functions it calls. No
//! content of a page makes them panic, and what they return lies inside the input. Only the feature `verify` compiles
//! this file.

use vstd::prelude::*;

use super::Entry;

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. Their fields stay visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExEntry<'a>(Entry<'a>);

/// The length stored in the 2 bytes at `at`.
pub open(super) spec fn len_at(s: Seq<u8>, at: int) -> int {
    vstd::bytes::spec_u16_from_le_bytes(seq![s[at], s[at + 1]]) as int
}

/// `n`, if `s` has so many bytes.
pub open(super) spec fn fits(s: Seq<u8>, n: int) -> Option<int> {
    if n <= s.len() { Some(n) } else { None }
}

/// The size of the change `s` begins with, or `None` if it does not begin with a whole one.
pub open(super) spec fn change_size(s: Seq<u8>) -> Option<int> {
    if s.len() >= 3 && s[0] == 2 {
        fits(s, 3 + len_at(s, 1))
    } else if s.len() >= 5 && s[0] == 1 {
        fits(s, 5 + len_at(s, 1) + len_at(s, 3))
    } else {
        None
    }
}

/// `c` is the change `s` begins with, and its slices are the bytes of `s` right after the lengths.
pub open(super) spec fn change_reads(c: (&[u8], Option<&[u8]>), s: Seq<u8>) -> bool {
    let n = len_at(s, 1);
    match c.1 {
        Some(val) => s[0] == 1 && c.0@ =~= s.subrange(5, 5 + n) && val@ =~= s.subrange(5 + n, 5 + n + len_at(s, 3)),
        None => s[0] == 2 && c.0@ =~= s.subrange(3, 3 + n),
    }
}

/// `s` is whole changes from its first byte to its last.
pub open(super) spec fn whole_changes(s: Seq<u8>) -> bool
    decreases s.len(),
{
    s.len() == 0 || (change_size(s) matches Some(n) && whole_changes(s.skip(n)))
}

/// The contract of `take`: `Some` exactly when there are `n` bytes. `before` and `after` are what `b` holds.
pub open(super) spec fn take_post(before: Seq<u8>, after: Seq<u8>, n: usize, r: Option<&[u8]>) -> bool {
    match r {
        Some(head) => n <= before.len() && head@ == before.take(n as int) && after == before.skip(n as int),
        None => n > before.len() && after == before,
    }
}

/// The contract of `take_u16`: `Some` exactly when there are 2 bytes.
pub open(super) spec fn take_u16_post(before: Seq<u8>, after: Seq<u8>, r: Option<usize>) -> bool {
    match r {
        Some(n) => before.len() >= 2 && n == len_at(before, 0) && after == before.skip(2),
        None => before.len() < 2,
    }
}

/// The contract of `next_change`: `Some` exactly when `before` begins with a whole change, and then with that one.
pub open(super) spec fn next_change_post(before: Seq<u8>, after: Seq<u8>, r: Option<(&[u8], Option<&[u8]>)>) -> bool {
    match r {
        Some(c) => change_size(before) matches Some(n) && change_reads(c, before) && after =~= before.skip(n),
        None => change_size(before) is None,
    }
}

/// `p` has room for the header of a delta page. The callers read whole pages.
pub open(super) spec fn has_header(p: &[u8]) -> bool {
    p.len() >= super::HDR
}

/// `part` is a piece of `bytes`.
pub open(super) spec fn inside(part: Seq<u8>, bytes: Seq<u8>) -> bool {
    exists|at: int|
        0 <= at <= bytes.len() - part.len() && part == #[trigger] bytes.subrange(at, at + part.len())
}

/// The changes of every entry are a piece of `p`, and whole changes from the first byte to the last.
pub open(super) spec fn entries_ok(p: Seq<u8>, out: Seq<Entry>) -> bool {
    forall|i: int| 0 <= i < out.len() ==> inside(#[trigger] out[i].changes@, p) && whole_changes(out[i].changes@)
}

/// The contract of `entries`.
pub open(super) spec fn entries_post(p: &[u8], r: Option<Vec<Entry>>) -> bool {
    r matches Some(out) ==> entries_ok(p@, out@)
}

/// What holds between two entries in `entries`: `at` is where the next one begins.
pub open(super) spec fn entries_inv(p: &[u8], used: usize, at: usize, out: Seq<Entry>) -> bool {
    super::HDR <= at <= used <= p.len() && entries_ok(p@, out)
}

/// What holds in the inner loop of `entries`: `changes` is whole changes exactly when `rest`, not yet read, is.
pub open(super) spec fn changes_inv(changes: Seq<u8>, rest: Seq<u8>) -> bool {
    whole_changes(changes) == whole_changes(rest)
}

/// The contracts on plain numbers, so that a slip in the format shows here.
proof fn examples(s: Seq<u8>) {
    assert(whole_changes(seq![]));
    assert(!whole_changes(seq![3u8, 0, 0, 0, 0]));  // no change is a 3
    if len_at(s, 1) == 1 && len_at(s, 3) == 2 {
        assert(s.len() == 4 && s[0] == 2 ==> change_size(s) == Some(4int));
        assert(s.len() == 3 && s[0] == 2 ==> change_size(s) is None);  // the key is cut off
        assert(s.len() == 20 && s[0] == 1 ==> change_size(s) == Some(8int));  // more follows
        assert(s.len() == 7 && s[0] == 1 ==> change_size(s) is None);  // one byte short
    }
}

// If `entries` loses its contract, Verus refuses this call. Without it, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn entries_keeps_its_contract(p: &[u8], named: crate::tree::page::ChildRef) -> (r: Option<Vec<Entry<'_>>>)
    requires
        has_header(p),
    ensures
        entries_post(p, r),
{
    super::entries(p, named)
}

} // verus!
