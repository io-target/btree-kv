//! What Verus proves about the page: what its readers return. Only the feature `verify` compiles this file.
//!
//! The format is said of a `Seq<u8>`, not of a slice, so that a later proof can speak of a page before and after a change.
//! `open(super)`: the text of a contract that names a private constant can be read in `page` only.

use vstd::prelude::*;

verus! {

/// `n` bytes at `at` lie inside `p`.
pub open spec fn holds(p: &[u8], at: usize, n: usize) -> bool {
    at + n <= p.len()
}

/// `p` has room for the header. The callers read whole pages.
pub open spec fn has_header(p: &[u8]) -> bool {
    p.len() >= super::HDR
}

/// The contract of `bytes`.
pub open spec fn bytes_post(p: &[u8], at: usize, r: Seq<u8>) -> bool {
    r == p@.subrange(at as int, at + r.len())
}

/// The number in the 2 bytes at `at`.
pub open spec fn u16_in(p: Seq<u8>, at: int) -> int {
    vstd::bytes::spec_u16_from_le_bytes(p.subrange(at, at + 2)) as int
}

/// The contract of `u16_at`.
pub open spec fn u16_post(p: &[u8], at: usize, r: usize) -> bool {
    r == u16_in(p@, at as int)
}

/// Longest key a page of `psz` bytes takes.
pub open spec fn max_key_of(psz: int) -> int {
    psz / 8
}

/// The contract of `max_key`.
pub open spec fn max_key_post(psz: usize, r: usize) -> bool {
    r == max_key_of(psz as int)
}

pub open spec fn kind_of(p: Seq<u8>) -> u8 {
    p[super::field::KIND as int]
}

pub open spec fn is_leaf_of(p: Seq<u8>) -> bool {
    kind_of(p) == super::LEAF
}

pub open spec fn level_of(p: Seq<u8>) -> u8 {
    p[super::field::LEVEL as int]
}

pub open spec fn prefix_len_of(p: Seq<u8>) -> int {
    p[super::field::PREFIX_LEN as int] as int
}

pub open spec fn nslots_of(p: Seq<u8>) -> int {
    u16_in(p, super::field::NSLOTS as int)
}

/// Where the heap starts.
pub open spec fn heap_of(p: Seq<u8>) -> int {
    u16_in(p, super::field::HEAP as int)
}

/// Bytes of the heap that no entry uses.
pub open spec fn holes_of(p: Seq<u8>) -> int {
    u16_in(p, super::field::HOLES as int)
}

/// Where the slot array starts.
pub open spec fn slots_at_of(p: Seq<u8>) -> int {
    super::HDR + prefix_len_of(p)
}

/// Where entry `i` starts.
pub open(super) spec fn slot_of(p: Seq<u8>, i: int) -> int {
    u16_in(p, slots_at_of(p) + super::SLOT * i)
}

/// The bytes of the entry at `off`: of a leaf, two lengths, the key and the value; else one length, the key and the
/// 12 bytes of the child.
pub open spec fn entry_len_of(p: Seq<u8>, off: int) -> int {
    if is_leaf_of(p) {
        4 + u16_in(p, off) + u16_in(p, off + 2)
    } else {
        2 + u16_in(p, off) + 12
    }
}

/// Where entry `i` ends.
pub open spec fn end_of(p: Seq<u8>, i: int) -> int {
    slot_of(p, i) + entry_len_of(p, slot_of(p, i))
}

/// The key of entry `i` without the prefix of the page.
pub open spec fn suffix_of(p: Seq<u8>, i: int) -> Seq<u8> {
    let at = slot_of(p, i) + if is_leaf_of(p) { 4int } else { 2int };
    p.subrange(at, at + u16_in(p, slot_of(p, i)))
}

/// Entry `i` lies inside the heap, and its key with the prefix is not too long.
pub open spec fn entry_ok(p: Seq<u8>, i: int) -> bool {
    &&& heap_of(p) <= slot_of(p, i)
    &&& end_of(p, i) <= p.len()
    &&& prefix_len_of(p) + u16_in(p, slot_of(p, i)) <= max_key_of(p.len() as int)
}

/// What `slot` needs: slot `i` lies inside `p`.
pub open(super) spec fn slot_pre(p: &[u8], i: usize) -> bool {
    has_header(p) && slots_at_of(p@) + super::SLOT * i + 2 <= p.len()
}

/// What `entry_len` needs: the lengths of the entry at `off` lie inside `p`.
pub open spec fn entry_len_pre(p: &[u8], off: usize) -> bool {
    has_header(p) && off + 4 <= p.len()
}

/// What `suffix` needs: slot `i` lies inside `p`, and entry `i` inside the heap.
pub open spec fn suffix_pre(p: &[u8], i: usize) -> bool {
    slot_pre(p, i) && entry_ok(p@, i as int)
}

} // verus!
