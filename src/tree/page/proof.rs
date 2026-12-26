//! What Verus proves about the page: [`validate`](super::validate) returns for any bytes, and what it accepts is a
//! page as `valid_page` says; on such a page each read accessor returns what the format says, and `search` finds the
//! place of a key; `clear` gives an empty page. Only the feature `verify` compiles this file.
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

/// The contract of `le16`: a number that fits is read back from the two bytes.
pub open spec fn le16_post(v: usize, r: Seq<u8>) -> bool {
    r.len() == 2 && (v <= u16::MAX ==> vstd::bytes::spec_u16_from_le_bytes(r) == v)
}

/// The contract of `put_u16`: the two bytes at `at` hold `v`, if it fits, and no other byte changes. The last line is
/// said of every `j` that is `at`, because a caller reads the number at a sum that the solver does not see as `at`.
pub open spec fn put_u16_post(old: Seq<u8>, new: Seq<u8>, at: usize, v: usize) -> bool {
    &&& new.len() == old.len()
    &&& forall|i: int| 0 <= i < old.len() && !(at <= i < at + 2) ==> new[i] == old[i]
    &&& forall|j: int|
        0 <= j && j + 2 <= new.len() && (j + 2 <= at || at + 2 <= j)
            ==> #[trigger] u16_in(new, j) == u16_in(old, j)
    &&& v <= u16::MAX ==> forall|j: int| j == at ==> #[trigger] u16_in(new, j) == v
}

/// The hint in `put_u16`: a number that lies in bytes which did not change is the same number.
pub proof fn others_stay(old: Seq<u8>, new: Seq<u8>, at: usize)
    requires
        new.len() == old.len(),
        forall|i: int| 0 <= i < old.len() && !(at <= i < at + 2) ==> new[i] == old[i],
    ensures
        forall|j: int|
            0 <= j && j + 2 <= new.len() && (j + 2 <= at || at + 2 <= j)
                ==> #[trigger] u16_in(new, j) == u16_in(old, j),
{
    assert forall|j: int| 0 <= j && j + 2 <= new.len() && (j + 2 <= at || at + 2 <= j) implies #[trigger] u16_in(new, j)
        == u16_in(old, j) by {
        assert(new.subrange(j, j + 2) =~= old.subrange(j, j + 2));
    }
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

/// The bytes every key of the page starts with.
pub open spec fn prefix_of(p: Seq<u8>) -> Seq<u8> {
    p.subrange(super::HDR as int, slots_at_of(p))
}

/// What `prefix` needs: the prefix lies inside `p`.
pub open spec fn prefix_pre(p: &[u8]) -> bool {
    has_header(p) && slots_at_of(p@) <= p.len()
}

/// Free bytes between the slots and the heap.
pub open(super) spec fn gap_of(p: Seq<u8>) -> int {
    heap_of(p) - (slots_at_of(p) + super::SLOT * nslots_of(p))
}

/// What `gap` and `free_space` need: the slot array ends at or below the heap.
pub open(super) spec fn gap_pre(p: &[u8]) -> bool {
    has_header(p) && gap_of(p@) >= 0
}

/// Bytes a new entry may take, its slot included.
pub open(super) spec fn free_space_of(p: Seq<u8>) -> int {
    gap_of(p) + holes_of(p)
}

/// Bytes in use by the prefix, the entries and their slots.
pub open(super) spec fn space_in_use_of(p: Seq<u8>) -> int {
    p.len() - super::HDR - free_space_of(p)
}

/// The key of entry `i`.
pub open spec fn key_of(p: Seq<u8>, i: int) -> Seq<u8> {
    prefix_of(p) + suffix_of(p, i)
}

/// What `key` and `key_into` need: what `suffix` needs, and the prefix lies inside `p`.
pub open spec fn key_pre(p: &[u8], i: usize) -> bool {
    suffix_pre(p, i) && prefix_pre(p)
}

/// What `joined` needs: the two lengths can be added.
pub open spec fn joined_pre(a: &[u8], b: &[u8]) -> bool {
    a.len() + b.len() <= usize::MAX
}

/// The contract of `key` and `key_into`.
pub open spec fn key_post(p: &[u8], i: usize, r: Seq<u8>) -> bool {
    r =~= key_of(p@, i as int)
}

/// The value of entry `i` of a leaf.
pub open spec fn value_of(p: Seq<u8>, i: int) -> Seq<u8> {
    let at = slot_of(p, i) + 4 + u16_in(p, slot_of(p, i));
    p.subrange(at, at + u16_in(p, slot_of(p, i) + 2))
}

/// What `value` needs: what `suffix` needs, of a leaf.
pub open spec fn value_pre(p: &[u8], i: usize) -> bool {
    suffix_pre(p, i) && is_leaf_of(p@)
}

/// Where the child reference of entry `i` of an interior page starts.
pub open spec fn child_at_of(p: Seq<u8>, i: int) -> int {
    slot_of(p, i) + 2 + u16_in(p, slot_of(p, i))
}

/// The child reference in the first 12 bytes of `b`.
pub open spec fn child_in(b: Seq<u8>) -> super::ChildRef {
    super::ChildRef {
        addr: vstd::bytes::spec_u64_from_le_bytes(b.subrange(0, 8)),
        crc: vstd::bytes::spec_u32_from_le_bytes(b.subrange(8, 12)),
    }
}

/// The child reference of entry `i` of an interior page.
pub open spec fn child_of(p: Seq<u8>, i: int) -> super::ChildRef {
    child_in(p.subrange(child_at_of(p, i), p.len() as int))
}

/// What `child` needs: what `suffix` needs, of an interior page.
pub open spec fn child_pre(p: &[u8], i: usize) -> bool {
    suffix_pre(p, i) && !is_leaf_of(p@)
}

/// The first 8 bytes of `k`, with zeros after a shorter one.
pub open spec fn padded(k: Seq<u8>) -> Seq<u8> {
    Seq::new(8, |i: int| if i < k.len() { k[i] } else { 0u8 })
}

/// The first 8 bytes of a key as a number; a shorter key is filled with zeros.
pub open spec fn head_of(k: Seq<u8>) -> u64 {
    crate::tree::trusted::be64(padded(k))
}

/// The contract of `shared`: `a` and `b` are the same in their first `n` bytes, and not in the next one.
pub open spec fn shared_post(a: Seq<u8>, b: Seq<u8>, n: usize) -> bool {
    &&& n <= a.len() && n <= b.len()
    &&& a.take(n as int) == b.take(n as int)
    &&& n < a.len() && n < b.len() ==> a[n as int] != b[n as int]
}

/// What holds in the loop of `shared`.
pub open spec fn shared_inv(a: Seq<u8>, b: Seq<u8>, n: usize) -> bool {
    n <= a.len() && n <= b.len() && a.take(n as int) =~= b.take(n as int)
}

/// The header is right and the entries are as `valid_page` says: what a search needs. An interior page may be empty
/// here, as one is before its first entry.
pub open spec fn sorted_page(p: Seq<u8>) -> bool {
    header_ok(p) && entries_ok(p, nslots_of(p))
}

/// `k` starts with the bytes of `pre`.
pub open spec fn begins(k: Seq<u8>, pre: Seq<u8>) -> bool {
    pre.len() <= k.len() && forall|i: int| 0 <= i < pre.len() ==> pre[i] == k[i]
}

/// `i` is the place of `k` among the keys of the page: every key before it is below `k`, every key after it is above.
/// `found`: the key at `i` is `k`; else that one is above `k` too.
pub open spec fn place(p: Seq<u8>, k: Seq<u8>, i: int, found: bool) -> bool {
    &&& 0 <= i <= nslots_of(p)
    &&& found ==> i < nslots_of(p) && key_of(p, i) == k
    &&& forall|j: int| 0 <= j < i ==> below(#[trigger] key_of(p, j), k)
    &&& forall|j: int|
        i + (if found { 1int } else { 0int }) <= j < nslots_of(p) ==> below(k, #[trigger] key_of(p, j))
}

/// The contract of `search`.
pub open spec fn search_post(p: &[u8], k: &[u8], r: Result<usize, usize>) -> bool {
    match r {
        Ok(i) => place(p@, k@, i as int, true),
        Err(i) => place(p@, k@, i as int, false),
    }
}

/// The contract of `route`: the last entry whose key is not above `k`, or entry 0.
pub open spec fn route_post(p: &[u8], k: &[u8], r: usize) -> bool {
    &&& r < nslots_of(p@) || r == 0
    &&& forall|j: int| 0 <= j < r ==> below(#[trigger] key_of(p@, j), k@)
    &&& r > 0 ==> key_of(p@, r as int) == k@ || below(key_of(p@, r as int), k@)
    &&& forall|j: int| r < j < nslots_of(p@) ==> below(k@, #[trigger] key_of(p@, j))
}

/// What a search leaves out: from entry `first` on, every key (without the prefix of the page) starts with the first
/// `cut` bytes of `k`. Said of the second and the last key only; `left_out` says it of all between.
pub open spec fn cut_of(p: Seq<u8>, k: Seq<u8>, first: int, cut: int) -> bool {
    ||| first == 0 && cut == 0
    ||| {
        &&& first == 1 && nslots_of(p) >= 3
        &&& entry_ok(p, 1) && 0 < cut <= suffix_of(p, 1).len() && cut <= suffix_of(p, nslots_of(p) - 1).len()
        &&& suffix_of(p, 1).take(cut) == suffix_of(p, nslots_of(p) - 1).take(cut)
        &&& begins(k, suffix_of(p, 1).take(cut))
    }
}

/// The contract of `shared_start`.
pub open spec fn shared_start_post(p: &[u8], k: &[u8], r: (usize, usize)) -> bool {
    cut_of(p@, k@, r.0 as int, r.1 as int)
}

/// What holds in the loop of `search`, where `k` is the key without the prefix of the page: the keys of `first..lo`
/// are below `k`, those from `hi` on are above, and so is that of entry 0 if it was left out and `lo` has moved.
#[verifier::opaque]
pub open spec fn sorted_around(p: Seq<u8>, k: Seq<u8>, first: usize, lo: usize, hi: usize) -> bool {
    &&& first <= 1 && first <= lo <= hi <= nslots_of(p)
    &&& forall|j: int| first <= j < lo ==> below(#[trigger] suffix_of(p, j), k)
    &&& forall|j: int| hi <= j < nslots_of(p) ==> below(k, #[trigger] suffix_of(p, j))
    &&& first == 1 && lo > 1 ==> below(suffix_of(p, 0), k)
}

/// Two slices that are the same in their first `j` bytes order as what comes after those does.
proof fn order_skips(a: Seq<u8>, b: Seq<u8>, j: int)
    requires
        0 <= j <= a.len(),
        j <= b.len(),
        forall|i: int| 0 <= i < j ==> a[i] == b[i],
    ensures
        order(a, b) == order(a.skip(j), b.skip(j)),
    decreases j,
{
    reveal(crate::tree::trusted::bytes_order);
    if j > 0 {
        order_skips(a.skip(1), b.skip(1), j - 1);
        assert(a.skip(1).skip(j - 1) =~= a.skip(j) && b.skip(1).skip(j - 1) =~= b.skip(j));
    } else {
        assert(a.skip(0) =~= a && b.skip(0) =~= b);
    }
}

/// Only the same bytes order as equal.
proof fn order_equal(a: Seq<u8>, b: Seq<u8>)
    ensures
        order(a, b) == core::cmp::Ordering::Equal <==> a == b,
    decreases a.len(),
{
    reveal(crate::tree::trusted::bytes_order);
    if a.len() > 0 && b.len() > 0 {
        order_equal(a.skip(1), b.skip(1));
        if a.skip(1) == b.skip(1) && a[0] == b[0] {
            assert forall|i: int| 0 <= i < a.len() implies a[i] == b[i] by {
                if i > 0 {
                    assert(a[i] == a.skip(1)[i - 1] && b[i] == b.skip(1)[i - 1]);
                }
            }
        }
    }
    assert(a.len() == b.len() && (forall|i: int| 0 <= i < a.len() ==> a[i] == b[i]) ==> a =~= b);
}

/// `a` is above `b` where `b` is below `a`.
proof fn order_flips(a: Seq<u8>, b: Seq<u8>)
    ensures
        order(a, b) == core::cmp::Ordering::Greater <==> below(b, a),
    decreases a.len(),
{
    reveal(crate::tree::trusted::bytes_order);
    if a.len() > 0 && b.len() > 0 && a[0] == b[0] {
        order_flips(a.skip(1), b.skip(1));
    }
}

/// Below is transitive.
proof fn below_chains(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
    requires
        below(a, b),
        below(b, c),
    ensures
        below(a, c),
    decreases a.len(),
{
    reveal(crate::tree::trusted::bytes_order);
    if a.len() > 0 && b.len() > 0 && c.len() > 0 && a[0] == b[0] && b[0] == c[0] {
        below_chains(a.skip(1), b.skip(1), c.skip(1));
    }
}

/// The keys of a sorted page rise: an earlier one is below a later one.
proof fn keys_rise(p: Seq<u8>, i: int, j: int)
    requires
        entries_ok(p, nslots_of(p)),
        0 <= i < j < nslots_of(p),
    ensures
        below(suffix_of(p, i), suffix_of(p, j)),
    decreases j - i,
{
    assert(rises(p, j));
    if i < j - 1 {
        keys_rise(p, i, j - 1);
        below_chains(suffix_of(p, i), suffix_of(p, j - 1), suffix_of(p, j));
    }
}

/// What `a` and `c` start with in common, every `b` between them starts with too.
proof fn between(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>, cut: int)
    requires
        a == b || below(a, b),
        b == c || below(b, c),
        0 <= cut <= a.len(),
        cut <= c.len(),
        forall|i: int| 0 <= i < cut ==> a[i] == c[i],
    ensures
        cut <= b.len(),
        forall|i: int| 0 <= i < cut ==> a[i] == b[i],
    decreases cut,
{
    reveal(crate::tree::trusted::bytes_order);
    if cut > 0 {
        between(a.skip(1), b.skip(1), c.skip(1), cut - 1);
        assert forall|i: int| 0 <= i < cut implies a[i] == b[i] by {
            if i > 0 {
                assert(a[i] == a.skip(1)[i - 1] && b[i] == b.skip(1)[i - 1]);
            }
        }
    }
}

/// A key `k` that does not start with `pre` is on the same side of every key that does as it is of `pre`.
proof fn outside(k: Seq<u8>, pre: Seq<u8>, s: Seq<u8>)
    requires
        !begins(k, pre),
    ensures
        order(k, pre + s) == order(k, pre),
        order(k, pre) != core::cmp::Ordering::Equal,
    decreases k.len(),
{
    reveal(crate::tree::trusted::bytes_order);
    if k.len() > 0 && pre.len() > 0 {
        assert((pre + s)[0] == pre[0]);
        if k[0] == pre[0] {
            assert((pre + s).skip(1) =~= pre.skip(1) + s);
            if begins(k.skip(1), pre.skip(1)) {
                assert forall|i: int| 0 <= i < pre.len() implies pre[i] == k[i] by {
                    if i > 0 {
                        assert(pre[i] == pre.skip(1)[i - 1] && k[i] == k.skip(1)[i - 1]);
                    }
                }
            }
            outside(k.skip(1), pre.skip(1), s);
        }
    }
}

/// The first place where the bytes of two numbers differ. The smaller number has the smaller byte there.
proof fn be64_orders(a: Seq<u8>, b: Seq<u8>) -> (j: int)
    requires
        a.len() == 8,
        b.len() == 8,
        crate::tree::trusted::be64(a) < crate::tree::trusted::be64(b),
    ensures
        0 <= j < 8,
        a[j] < b[j],
        forall|i: int| 0 <= i < j ==> a[i] == b[i],
{
    reveal(crate::tree::trusted::be64);
    let (a0, a1, a2, a3, a4, a5, a6, a7) = (a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
    let (b0, b1, b2, b3, b4, b5, b6, b7) = (b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]);
    assert(a0 < b0 || a0 == b0 && (a1 < b1 || a1 == b1 && (a2 < b2 || a2 == b2 && (a3 < b3 || a3 == b3 && (a4 < b4 || a4
        == b4 && (a5 < b5 || a5 == b5 && (a6 < b6 || a6 == b6 && a7 < b7))))))) by (bit_vector)
        requires
            (a0 as u64) << 56 | (a1 as u64) << 48 | (a2 as u64) << 40 | (a3 as u64) << 32 | (a4 as u64) << 24
                | (a5 as u64) << 16 | (a6 as u64) << 8 | (a7 as u64) < (b0 as u64) << 56 | (b1 as u64) << 48
                | (b2 as u64) << 40 | (b3 as u64) << 32 | (b4 as u64) << 24 | (b5 as u64) << 16 | (b6 as u64) << 8
                | (b7 as u64),
    ;
    if a0 < b0 {
        0
    } else if a1 < b1 {
        1
    } else if a2 < b2 {
        2
    } else if a3 < b3 {
        3
    } else if a4 < b4 {
        4
    } else if a5 < b5 {
        5
    } else if a6 < b6 {
        6
    } else {
        7
    }
}

/// A key with the smaller number is below.
proof fn head_below(a: Seq<u8>, b: Seq<u8>)
    requires
        head_of(a) < head_of(b),
    ensures
        below(a, b),
{
    reveal(crate::tree::trusted::bytes_order);
    let j = be64_orders(padded(a), padded(b));
    // up to the first byte that differs, or to the end of `a`, they are the same
    let m = if j < a.len() { j } else { a.len() as int };
    assert forall|i: int| 0 <= i < m implies a[i] == b[i] by {
        assert(padded(a)[i] == padded(b)[i]);
    }
    order_skips(a, b, m);
}

/// Keys whose numbers differ order as the numbers do.
proof fn head_orders(a: Seq<u8>, b: Seq<u8>)
    ensures
        head_of(a) < head_of(b) ==> below(a, b),
        head_of(a) > head_of(b) ==> order(a, b) == core::cmp::Ordering::Greater,
{
    if head_of(a) < head_of(b) {
        head_below(a, b);
    }
    if head_of(a) > head_of(b) {
        head_below(b, a);
        order_flips(a, b);
    }
}

/// The number of 8 bytes, with all but its first `len` bytes set to zero, is the number of those `len` bytes.
proof fn masked(w: Seq<u8>, len: usize)
    requires
        w.len() == 8,
        len < 8,
    ensures
        crate::tree::trusted::be64(w) & !(u64::MAX >> ((8 * len) as usize)) == head_of(w.take(len as int)),
{
    reveal(crate::tree::trusted::be64);
    let (w0, w1, w2, w3, w4, w5, w6, w7) = (w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]);
    let t = padded(w.take(len as int));
    let (t0, t1, t2, t3, t4, t5, t6, t7) = (t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7]);
    assert(((w0 as u64) << 56 | (w1 as u64) << 48 | (w2 as u64) << 40 | (w3 as u64) << 32 | (w4 as u64) << 24
        | (w5 as u64) << 16 | (w6 as u64) << 8 | (w7 as u64)) & !(u64::MAX >> ((8 * len) as usize)) == (t0 as u64) << 56
        | (t1 as u64) << 48 | (t2 as u64) << 40 | (t3 as u64) << 32 | (t4 as u64) << 24 | (t5 as u64) << 16
        | (t6 as u64) << 8 | (t7 as u64)) by (bit_vector)
        requires
            len < 8,
            t0 == if len > 0 { w0 } else { 0u8 },
            t1 == if len > 1 { w1 } else { 0u8 },
            t2 == if len > 2 { w2 } else { 0u8 },
            t3 == if len > 3 { w3 } else { 0u8 },
            t4 == if len > 4 { w4 } else { 0u8 },
            t5 == if len > 5 { w5 } else { 0u8 },
            t6 == if len > 6 { w6 } else { 0u8 },
            t7 == 0u8,
    ;
}

/// `place`, of a page without its prefix and of a key without it.
#[verifier::opaque]
pub open spec fn place_cut(p: Seq<u8>, k: Seq<u8>, i: int, found: bool) -> bool {
    &&& 0 <= i <= nslots_of(p)
    &&& found ==> i < nslots_of(p) && suffix_of(p, i) == k
    &&& forall|j: int| 0 <= j < i ==> below(#[trigger] suffix_of(p, j), k)
    &&& forall|j: int|
        i + (if found { 1int } else { 0int }) <= j < nslots_of(p) ==> below(k, #[trigger] suffix_of(p, j))
}

/// What `search` returns after its loop, where `rest` is `k` without the prefix of the page. If the first key was
/// left out and no key but it can be below `k`, the order of `k` and the first key decides.
pub open spec fn search_ended(p: Seq<u8>, k: Seq<u8>, rest: Seq<u8>, first: usize, lo: usize) -> bool {
    if first == 1 && lo == 1 {
        match order(rest, suffix_of(p, 0)) {
            core::cmp::Ordering::Equal => place(p, k, 0, true),
            core::cmp::Ordering::Less => place(p, k, 0, false),
            core::cmp::Ordering::Greater => place(p, k, 1, false),
        }
    } else {
        place(p, k, lo as int, false)
    }
}

/// What `search` knows from its first line on. A key that does not start with the prefix of the page is below all
/// its keys or above all of them. For one that does, with `rest` for what comes after the prefix: the loop may
/// start, with the first key left out or not; the place of `rest` among the keys without the prefix is the place of
/// the key; and when `lo` has met `hi`, the search has ended.
pub open spec fn search_begun(p: Seq<u8>, k: Seq<u8>) -> bool {
    let (pre, n) = (prefix_of(p), nslots_of(p));
    let rest = k.skip(pre.len() as int);
    &&& !begins(k, pre) ==> place(p, k, if order(k, pre) == core::cmp::Ordering::Less { 0 } else { n }, false)
    &&& begins(k, pre) ==> {
        &&& sorted_around(p, rest, 0, 0, n as usize)
        &&& n >= 3 ==> sorted_around(p, rest, 1, 1, n as usize)
        &&& forall|i: int| #[trigger] place_cut(p, rest, i, true) ==> place(p, k, i, true)
        &&& forall|first: usize, lo: usize, hi: usize| #[trigger]
            sorted_around(p, rest, first, lo, hi) && lo >= hi ==> search_ended(p, k, rest, first, lo)
    }
}

/// The place of `rest` among the keys without the prefix is the place of the key that is the prefix and `rest`.
proof fn place_with_prefix(p: Seq<u8>, k: Seq<u8>, i: int, found: bool)
    requires
        begins(k, prefix_of(p)),
        place_cut(p, k.skip(prefix_of(p).len() as int), i, found),
    ensures
        place(p, k, i, found),
{
    reveal(place_cut);
    let pre = prefix_of(p);
    let rest = k.skip(pre.len() as int);
    assert(k =~= pre + rest);
    assert forall|j: int| 0 <= j < nslots_of(p) implies order(k, #[trigger] key_of(p, j)) == order(
        rest,
        suffix_of(p, j),
    ) && order(key_of(p, j), k) == order(suffix_of(p, j), rest) by {
        assert(key_of(p, j).skip(pre.len() as int) =~= suffix_of(p, j));
        order_skips(k, key_of(p, j), pre.len() as int);
        order_skips(key_of(p, j), k, pre.len() as int);
    }
}

/// When `lo` has met `hi`, the search has ended.
proof fn search_ends(p: Seq<u8>, k: Seq<u8>, first: usize, lo: usize, hi: usize)
    requires
        begins(k, prefix_of(p)),
        sorted_around(p, k.skip(prefix_of(p).len() as int), first, lo, hi),
        lo >= hi,
    ensures
        search_ended(p, k, k.skip(prefix_of(p).len() as int), first, lo),
{
    reveal(place_cut);
    reveal(sorted_around);
    let rest = k.skip(prefix_of(p).len() as int);
    if first == 1 && lo == 1 {
        order_equal(rest, suffix_of(p, 0));
        order_flips(rest, suffix_of(p, 0));
        match order(rest, suffix_of(p, 0)) {
            core::cmp::Ordering::Equal => place_with_prefix(p, k, 0, true),
            core::cmp::Ordering::Less => place_with_prefix(p, k, 0, false),
            core::cmp::Ordering::Greater => place_with_prefix(p, k, 1, false),
        }
    } else {
        place_with_prefix(p, k, lo as int, false);
    }
}

/// The hint at the top of `search`.
pub proof fn search_begins(p: Seq<u8>, k: Seq<u8>)
    requires
        sorted_page(p),
    ensures
        search_begun(p, k),
{
    let (pre, n) = (prefix_of(p), nslots_of(p));
    let rest = k.skip(pre.len() as int);
    if !begins(k, pre) {
        assert forall|j: int| 0 <= j < n implies order(k, #[trigger] key_of(p, j)) == order(k, pre) by {
            outside(k, pre, suffix_of(p, j));
        }
        assert forall|j: int| 0 <= j < n && order(k, pre) != core::cmp::Ordering::Less implies below(
            #[trigger] key_of(p, j),
            k,
        ) by {
            outside(k, pre, suffix_of(p, j));
            order_flips(k, key_of(p, j));
        }
    } else {
        assert(sorted_around(p, rest, 0, 0, n as usize) && (n >= 3 ==> sorted_around(p, rest, 1, 1, n as usize))) by {
            reveal(sorted_around);
        }
        assert forall|i: int| #[trigger] place_cut(p, rest, i, true) implies place(p, k, i, true) by {
            place_with_prefix(p, k, i, true);
        }
        assert forall|first: usize, lo: usize, hi: usize| #[trigger]
            sorted_around(p, rest, first, lo, hi) && lo >= hi implies search_ended(p, k, rest, first, lo) by {
            search_ends(p, k, first, lo, hi);
        }
    }
}

/// What one step of `search` knows about entry `mid`, where `k` is the key without the prefix of the page: where
/// its key is, that the number it reads there is the `head` of that key without the first `cut` bytes, and that the
/// order of the two keys without those bytes moves `lo` or `hi` rightly, or finds the key.
pub open spec fn search_stepped(
    p: Seq<u8>,
    k: Seq<u8>,
    first: usize,
    cut: usize,
    lo: usize,
    hi: usize,
    mid: usize,
) -> bool {
    let off = slot_of(p, mid as int);
    let at = off + cut + if is_leaf_of(p) { 4int } else { 2int };
    let len = u16_in(p, off) - cut;
    let (have, want) = (p.subrange(at, at + len), k.skip(cut as int));
    let word = crate::tree::trusted::be64(p.subrange(at, at + 8).subrange(0, 8));
    let order = order(have, want);
    &&& mid < nslots_of(p) && entry_ok(p, mid as int) && len >= 0
    &&& at + 8 <= p.len() && len >= 8 ==> word == head_of(have)
    &&& at + 8 <= p.len() && len < 8 ==> word & !(u64::MAX >> ((8 * len) as usize)) == head_of(have)
    &&& head_of(have) < head_of(want) ==> order == core::cmp::Ordering::Less
    &&& head_of(have) > head_of(want) ==> order == core::cmp::Ordering::Greater
    &&& order == core::cmp::Ordering::Less ==> sorted_around(p, k, first, (mid + 1) as usize, hi)
    &&& order == core::cmp::Ordering::Greater ==> sorted_around(p, k, first, lo, mid)
    &&& order == core::cmp::Ordering::Equal ==> place_cut(p, k, mid as int, true)
}

/// Every key from `first` on starts with the first `cut` bytes of `k`, so it orders with `k` as the two do without
/// those bytes.
proof fn left_out(p: Seq<u8>, k: Seq<u8>, first: int, cut: int, j: int)
    requires
        sorted_page(p),
        cut_of(p, k, first, cut),
        first <= j < nslots_of(p),
    ensures
        cut <= suffix_of(p, j).len(),
        order(suffix_of(p, j), k) == order(suffix_of(p, j).skip(cut), k.skip(cut)),
{
    let n = nslots_of(p);
    let (second, key, last) = (suffix_of(p, 1), suffix_of(p, j), suffix_of(p, n - 1));
    if first == 1 {
        if 1 < j {
            keys_rise(p, 1, j);
        }
        if j < n - 1 {
            keys_rise(p, j, n - 1);
        }
        assert forall|i: int| 0 <= i < cut implies second[i] == last[i] by {
            assert(second.take(cut)[i] == last.take(cut)[i]);
        }
        between(second, key, last, cut);
        assert forall|i: int| 0 <= i < cut implies key[i] == k[i] by {
            assert(second.take(cut)[i] == k[i]);
        }
    }
    order_skips(key, k, cut);
}

/// The number in the 8 bytes at `at`, with what lies after the first `len` of them set to zero, is the `head` of
/// the `len` bytes at `at`.
proof fn word_is_head(p: Seq<u8>, at: int, len: int)
    requires
        0 <= at,
        at + 8 <= p.len(),
        0 <= len,
        at + len <= p.len(),
    ensures
        ({
            let word = crate::tree::trusted::be64(p.subrange(at, at + 8));
            &&& len >= 8 ==> word == head_of(p.subrange(at, at + len))
            &&& len < 8 ==> word & !(u64::MAX >> ((8 * len) as usize)) == head_of(p.subrange(at, at + len))
        }),
{
    if len < 8 {
        masked(p.subrange(at, at + 8), len as usize);
        assert(p.subrange(at, at + 8).take(len) =~= p.subrange(at, at + len));
    } else {
        assert(padded(p.subrange(at, at + len)) =~= p.subrange(at, at + 8));
    }
}

/// The key of entry `mid` is below `k`, above it, or is `k`: `lo` moves up, `hi` moves down, or the key is found.
proof fn narrows(p: Seq<u8>, k: Seq<u8>, first: usize, lo: usize, hi: usize, mid: usize)
    requires
        entries_ok(p, nslots_of(p)),
        sorted_around(p, k, first, lo, hi),
        lo <= mid < hi,
    ensures
        match order(suffix_of(p, mid as int), k) {
            core::cmp::Ordering::Less => sorted_around(p, k, first, (mid + 1) as usize, hi),
            core::cmp::Ordering::Greater => sorted_around(p, k, first, lo, mid),
            core::cmp::Ordering::Equal => place_cut(p, k, mid as int, true),
        },
{
    reveal(sorted_around);
    reveal(place_cut);
    let key = suffix_of(p, mid as int);
    order_flips(key, k);
    order_equal(key, k);
    assert forall|j: int| 0 <= j < mid implies below(#[trigger] suffix_of(p, j), key) by {
        keys_rise(p, j, mid as int);
    }
    assert forall|j: int| mid < j < nslots_of(p) implies below(key, #[trigger] suffix_of(p, j)) by {
        keys_rise(p, mid as int, j);
    }
    if below(key, k) {
        assert forall|j: int| 0 <= j < mid implies below(#[trigger] suffix_of(p, j), k) by {
            below_chains(suffix_of(p, j), key, k);
        }
    }
    if below(k, key) {
        assert forall|j: int| mid < j < nslots_of(p) implies below(k, #[trigger] suffix_of(p, j)) by {
            below_chains(k, key, suffix_of(p, j));
        }
    }
}

/// The hint in the loop of `search`.
pub proof fn search_steps(p: Seq<u8>, k: Seq<u8>, first: usize, cut: usize, lo: usize, hi: usize, mid: usize)
    requires
        sorted_page(p),
        cut_of(p, k, first as int, cut as int),
        sorted_around(p, k, first, lo, hi),
        lo <= mid < hi,
    ensures
        search_stepped(p, k, first, cut, lo, hi, mid),
{
    let off = slot_of(p, mid as int);
    let at = off + cut + if is_leaf_of(p) { 4int } else { 2int };
    let len = u16_in(p, off) - cut;
    assert(first <= mid < nslots_of(p)) by {
        reveal(sorted_around);
    }
    assert(entry_ok(p, mid as int));
    left_out(p, k, first as int, cut as int, mid as int);
    assert(p.subrange(at, at + len) =~= suffix_of(p, mid as int).skip(cut as int));
    head_orders(p.subrange(at, at + len), k.skip(cut as int));
    if at + 8 <= p.len() {
        word_is_head(p, at, len);
        assert(p.subrange(at, at + 8).subrange(0, 8) =~= p.subrange(at, at + 8));
    }
    narrows(p, k, first, lo, hi, mid);
}

/// Bit `at` of `bits` is set.
pub open spec fn is_set(bits: Seq<u64>, at: int) -> bool {
    bits[at / 64] >> ((at % 64) as u64) & 1 == 1
}

/// `new` is `old` with the bits `from..to` set, and none of them was set in `old`.
pub open spec fn took(old: Seq<u64>, new: Seq<u64>, from: int, to: int) -> bool {
    &&& new.len() == old.len()
    &&& forall|b: int| from <= b < to ==> !#[trigger] is_set(old, b)
    &&& forall|b: int| 0 <= b < old.len() * 64 ==> #[trigger] is_set(new, b) == (is_set(old, b) || from <= b < to)
}

/// What `take` needs: the bits `from..to` are bits of `bits`.
pub open spec fn take_pre(bits: Seq<u64>, from: usize, to: usize) -> bool {
    from <= to <= bits.len() * 64
}

/// The contract of `take`. On `false` it says nothing about the bits.
pub open spec fn take_post(old: Seq<u64>, new: Seq<u64>, from: usize, to: usize, r: bool) -> bool {
    new.len() == old.len() && (r ==> took(old, new, from as int, to as int))
}

/// What holds in the loop of `take`: the bits `from..at` are taken.
pub open spec fn take_inv(old: Seq<u64>, bits: Seq<u64>, from: usize, to: usize, at: usize) -> bool {
    from <= at <= to <= bits.len() * 64 && took(old, bits, from as int, at as int)
}

/// The mask that `take` makes for `n` bits from `bit` on has exactly these bits. So if `w` has none of them, they are
/// not set in `w`, and `w | mask` is `w` with them set.
proof fn mask_bits(w: u64, bit: u64, n: u64, j: u64)
    requires
        j < 64,
        1 <= n,
        bit + n <= 64,
    ensures
        ({
            let mask = (u64::MAX >> ((64 - n) as u64)) << bit;
            &&& w & mask == 0 && bit <= j < bit + n ==> w >> j & 1 != 1
            &&& (w | mask) >> j & 1 == 1 <==> w >> j & 1 == 1 || bit <= j < bit + n
        }),
{
    let mask = (u64::MAX >> ((64 - n) as u64)) << bit;
    assert(j < 64 && 1 <= n && bit + n <= 64 ==> (mask >> j & 1 == 1 <==> bit <= j < bit + n)) by (bit_vector)
        requires
            mask == (u64::MAX >> ((64 - n) as u64)) << bit,
    ;
    assert(mask >> j & 1 == 1 && w & mask == 0 ==> w >> j & 1 != 1) by (bit_vector);
    assert((w | mask) >> j & 1 == 1 <==> w >> j & 1 == 1 || mask >> j & 1 == 1) by (bit_vector);
}

/// One turn of the loop of `take`: if no bit of the mask is set in its word, setting them takes the bits up to the
/// end of the word, or up to `to`.
pub(super) proof fn taking_a_word(old: Seq<u64>, bits: Seq<u64>, from: usize, to: usize, at: usize)
    requires
        take_inv(old, bits, from, to, at),
        at < to,
    ensures
        ({
            let (word, bit) = (at / 64, at % 64);
            let n = if 64 - bit <= to - at { 64 - bit } else { to - at };
            let mask = (u64::MAX >> ((64 - n) as usize)) << bit;
            bits[word as int] & mask == 0 ==> take_inv(
                old,
                bits.update(word as int, bits[word as int] | mask),
                from,
                to,
                (at + n) as usize,
            )
        }),
{
    let (word, bit) = (at / 64, at % 64);
    let n = if 64 - bit <= to - at { 64 - bit } else { to - at };
    let mask = (u64::MAX >> ((64 - n) as usize)) << bit;
    let w = bits[word as int];
    let new = bits.update(word as int, w | mask);
    if w & mask == 0 {
        assert forall|b: int| from <= b < at + n implies !#[trigger] is_set(old, b) by {
            if b >= at {
                mask_bits(w, bit as u64, n as u64, (b % 64) as u64);
                assert(is_set(bits, b) == is_set(old, b));
            }
        }
        assert forall|b: int| 0 <= b < old.len() * 64 implies #[trigger] is_set(new, b) == (is_set(old, b) || from <= b < at
            + n) by {
            assert(is_set(bits, b) == (is_set(old, b) || from <= b < at));
            if b / 64 == word {
                mask_bits(w, bit as u64, n as u64, (b % 64) as u64);
            }
        }
    }
}

// A call of `take` on plain numbers, over the end of a word. If its contract says less, Verus refuses this.
#[expect(dead_code, reason = "only Verus reads it")]
fn take_keeps_its_contract(bits: &mut [u64]) {
    if bits.len() > 1 && super::take(bits, 60, 70) {
        assert(is_set(bits@, 64));
        assert(!is_set(old(bits)@, 64));
        assert(is_set(bits@, 70) == is_set(old(bits)@, 70));
    }
}

/// The header of a page: its size, its kind, and where its parts are.
pub open(super) spec fn header_ok(p: Seq<u8>) -> bool {
    &&& super::MIN_PAGE <= p.len() <= super::MAX_PAGE
    &&& kind_of(p) == super::LEAF && level_of(p) == 0 || kind_of(p) == super::INTERIOR && level_of(p) >= 1
    &&& prefix_len_of(p) > 0 ==> is_leaf_of(p)
    &&& slots_at_of(p) + super::SLOT * nslots_of(p) <= heap_of(p) <= p.len()
    &&& holes_of(p) <= p.len() - heap_of(p)
}

/// Entries `i` and `j` share no byte.
pub open spec fn apart(p: Seq<u8>, i: int, j: int) -> bool {
    end_of(p, i) <= slot_of(p, j) || end_of(p, j) <= slot_of(p, i)
}

/// The order `std` gives two byte slices.
pub open spec fn order(a: Seq<u8>, b: Seq<u8>) -> core::cmp::Ordering {
    crate::tree::trusted::bytes_order(a, b)
}

/// `a` is below `b`, as `std` orders byte slices.
pub open spec fn below(a: Seq<u8>, b: Seq<u8>) -> bool {
    crate::tree::trusted::bytes_order(a, b) == core::cmp::Ordering::Less
}

/// The key of entry `i` is above the key of the entry before it.
pub open spec fn rises(p: Seq<u8>, i: int) -> bool {
    below(suffix_of(p, i - 1), suffix_of(p, i))
}

/// The first `n` entries lie inside the heap, share no byte, and their keys rise strictly.
pub open spec fn entries_ok(p: Seq<u8>, n: int) -> bool {
    &&& forall|i: int| 0 <= i < n ==> #[trigger] entry_ok(p, i)
    &&& forall|i: int, j: int| 0 <= i < j < n ==> #[trigger] apart(p, i, j)
    &&& forall|i: int| 0 < i < n ==> #[trigger] rises(p, i)
}

/// The bytes of the first `n` entries.
pub open spec fn used_of(p: Seq<u8>, n: int) -> int
    decreases n,
{
    if n <= 0 {
        0
    } else {
        used_of(p, n - 1) + entry_len_of(p, slot_of(p, n - 1))
    }
}

/// A page as `valid_page` says, but for one point: an interior page may be without an entry.
pub open spec fn whole_page(p: Seq<u8>) -> bool {
    &&& sorted_page(p)
    &&& used_of(p, nslots_of(p)) + holes_of(p) == p.len() - heap_of(p)
}

/// What a page is: the slot array lies below the heap, each entry lies inside the heap, entries share no byte, keys
/// rise strictly, and the entries and the holes fill the heap. An interior page has an entry: one that is new, or
/// whose last entry was removed, is not valid.
pub open spec fn valid_page(p: Seq<u8>) -> bool {
    whole_page(p) && (is_leaf_of(p) || nslots_of(p) > 0)
}

/// The bytes of entry `i` after its key: the value of a leaf, the child of an interior page.
pub open spec fn rest_of(p: Seq<u8>, i: int) -> Seq<u8> {
    let at = slot_of(p, i) + (if is_leaf_of(p) { 4int } else { 2int }) + u16_in(p, slot_of(p, i));
    p.subrange(at, end_of(p, i))
}

/// The first `n` entries as a map: from each key to what its entry holds after it.
pub open spec fn view_to(p: Seq<u8>, n: int) -> Map<Seq<u8>, Seq<u8>>
    decreases n,
{
    if n <= 0 {
        Map::empty()
    } else {
        view_to(p, n - 1).insert(key_of(p, n - 1), rest_of(p, n - 1))
    }
}

/// The page as a map from key to value, or to the 12 bytes of the child.
pub open spec fn view_of(p: Seq<u8>) -> Map<Seq<u8>, Seq<u8>> {
    view_to(p, nslots_of(p))
}

/// `new` has the entries of `old`, each at the same index: the same key, and the same bytes after it.
pub open spec fn same_entries(old: Seq<u8>, new: Seq<u8>) -> bool {
    &&& nslots_of(new) == nslots_of(old)
    &&& forall|i: int|
        #![trigger key_of(new, i)]
        #![trigger rest_of(new, i)]
        0 <= i < nslots_of(old) ==> key_of(new, i) == key_of(old, i) && rest_of(new, i) == rest_of(old, i)
}

/// The same entries give the same map.
proof fn same_view(old: Seq<u8>, new: Seq<u8>, n: int)
    requires
        forall|i: int|
            #![trigger key_of(new, i)]
            #![trigger rest_of(new, i)]
            0 <= i < n ==> key_of(new, i) == key_of(old, i) && rest_of(new, i) == rest_of(old, i),
    ensures
        view_to(new, n) == view_to(old, n),
    decreases n,
{
    if n > 0 {
        same_view(old, new, n - 1);
        assert(key_of(new, n - 1) == key_of(old, n - 1) && rest_of(new, n - 1) == rest_of(old, n - 1));
    }
}

/// The map of a page on plain entries: a key leads to the bytes after it, and a key that no entry has is not there.
proof fn view_examples(p: Seq<u8>)
    requires
        nslots_of(p) == 2,
        key_of(p, 0) != key_of(p, 1),
    ensures
        view_of(p).dom() =~= set![key_of(p, 0), key_of(p, 1)],
        view_of(p)[key_of(p, 0)] == rest_of(p, 0),
        view_of(p)[key_of(p, 1)] == rest_of(p, 1),
{
    reveal_with_fuel(view_to, 3);
}

/// What the map holds is what the read accessors return: `value` in a leaf, `child` in an interior page.
proof fn rest_is_value_or_child(p: Seq<u8>, i: int)
    requires
        entry_ok(p, i),
    ensures
        is_leaf_of(p) ==> rest_of(p, i) == value_of(p, i),
        !is_leaf_of(p) ==> child_in(rest_of(p, i)) == child_of(p, i),
{
    if !is_leaf_of(p) {
        let (rest, tail) = (rest_of(p, i), p.subrange(child_at_of(p, i), p.len() as int));
        assert(rest.subrange(0, 8) =~= tail.subrange(0, 8) && rest.subrange(8, 12) =~= tail.subrange(8, 12));
    }
}

/// No byte of the header changed but those of the prefix length, the number of entries, the heap start and the holes.
pub open(super) spec fn rest_of_header_stays(old: Seq<u8>, new: Seq<u8>) -> bool {
    forall|x: int|
        0 <= x < super::HDR && x != super::field::PREFIX_LEN && !(super::field::NSLOTS <= x < super::field::HOLES + 2)
            ==> #[trigger] new[x] == old[x]
}

/// The contract of `clear`.
pub open(super) spec fn clear_post(old: Seq<u8>, new: Seq<u8>) -> bool {
    &&& whole_page(new)
    &&& nslots_of(new) == 0 && prefix_len_of(new) == 0 && heap_of(new) == new.len() && holes_of(new) == 0
    &&& new.len() == old.len() && kind_of(new) == kind_of(old) && level_of(new) == level_of(old)
    &&& rest_of_header_stays(old, new)
    &&& view_of(new) == Map::<Seq<u8>, Seq<u8>>::empty()
    &&& is_leaf_of(old) ==> valid_page(new)
}

// The contract as a caller uses it. `remove` and `split` clear a page: a leaf is then valid and has no entry. If
// `clear` loses its contract, or says less, Verus refuses this.
#[expect(dead_code, reason = "only Verus reads it")]
fn writers_keep_their_contracts(p: &mut [u8])
    requires
        valid_page(old(p)@),
{
    super::clear(p);
    assert(nslots_of(p@) == 0 && prefix_len_of(p@) == 0 && holes_of(p@) == 0 && heap_of(p@) == p@.len());
    assert(view_of(p@) == Map::<Seq<u8>, Seq<u8>>::empty());
    assert(is_leaf_of(old(p)@) ==> valid_page(p@));
    assert(sorted_page(p@));
    assert(p@.len() == old(p)@.len() && kind_of(p@) == kind_of(old(p)@) && level_of(p@) == level_of(old(p)@));
    assert(rest_of_header_stays(old(p)@, p@));
}

/// The contract of `validate`.
pub open spec fn validate_post(p: &[u8], r: Result<(), &'static str>) -> bool {
    r is Ok ==> valid_page(p@)
}

/// Byte `b` is one of entry `i`.
pub open spec fn in_entry(p: Seq<u8>, i: int, b: int) -> bool {
    slot_of(p, i) <= b < end_of(p, i)
}

/// The bit of every byte of the first `n` entries is set.
pub open spec fn marked(p: Seq<u8>, taken: Seq<u64>, n: int) -> bool {
    forall|i: int, b: int| 0 <= i < n && #[trigger] in_entry(p, i, b) ==> is_set(taken, b)
}

/// What holds between two entries in `validate`: the header is right, the locals are its fields, and the first `i`
/// entries are right, marked in `taken` and counted in `entries`. The last line keeps the count from overflowing.
pub open spec fn validate_inv(
    p: &[u8],
    n: usize,
    lo: usize,
    leaf: bool,
    min: usize,
    taken: Seq<u64>,
    entries: usize,
    i: usize,
) -> bool {
    &&& header_ok(p@)
    &&& n == nslots_of(p@) && lo == heap_of(p@) && leaf == is_leaf_of(p@) && min == if leaf { 4int } else { 14int }
    &&& leaf || n > 0
    &&& taken.len() == super::MAX_PAGE / 64
    &&& i <= n
    &&& entries_ok(p@, i as int)
    &&& marked(p@, taken, i as int)
    &&& entries == used_of(p@, i as int) <= i * super::MAX_PAGE
}

/// Before `take` in `validate`: if the bits of entry `i` are taken, it shares no byte with an entry before it, since
/// the bits of those are set; and its bits are set now too.
pub(super) proof fn taking_an_entry(p: Seq<u8>, taken: Seq<u64>, i: usize)
    requires
        marked(p, taken, i as int),
        forall|k: int| 0 <= k < i ==> #[trigger] entry_ok(p, k),
        0 <= slot_of(p, i as int),
        end_of(p, i as int) <= p.len() <= taken.len() * 64,
    ensures
        forall|new: Seq<u64>| #[trigger]
            took(taken, new, slot_of(p, i as int), end_of(p, i as int)) ==> marked(p, new, i + 1) && forall|k: int|
                0 <= k < i ==> #[trigger] apart(p, k, i as int),
{
    let (off, end) = (slot_of(p, i as int), end_of(p, i as int));
    assert forall|new: Seq<u64>| #[trigger] took(taken, new, off, end) implies marked(p, new, i + 1) && forall|k: int|
        0 <= k < i ==> #[trigger] apart(p, k, i as int) by {
        assert forall|k: int| 0 <= k < i implies #[trigger] apart(p, k, i as int) by {
            // if they shared a byte, they would share the one where the later of the two starts
            let b = if slot_of(p, k) >= off { slot_of(p, k) } else { off };
            if !apart(p, k, i as int) {
                assert(in_entry(p, k, b));
                assert(is_set(taken, b));
            }
        }
        assert forall|k: int, b: int| 0 <= k < i + 1 && #[trigger] in_entry(p, k, b) implies is_set(new, b) by {
            assert(k < i ==> entry_ok(p, k));
        }
    }
}

/// The order on plain bytes, so that a slip in its text shows here.
proof fn examples() {
    reveal_with_fuel(crate::tree::trusted::bytes_order, 4);
    assert(below(seq![], seq![0u8]));  // a beginning is below the whole
    assert(below(seq![1u8, 2], seq![1u8, 2, 0]));
    assert(below(seq![1u8, 2, 9], seq![1u8, 3]));  // the first byte that differs decides
    assert(below(seq![1u8, 255], seq![2u8]));
    assert(!below(seq![1u8, 2], seq![1u8, 2]) && !below(seq![], seq![]));
    assert(!below(seq![1u8, 2, 0], seq![1u8, 2]) && !below(seq![2u8], seq![1u8, 255]));
}

/// `head` on plain bytes: the first byte is the highest, and a short key is filled with zeros.
proof fn head_examples() {
    reveal(crate::tree::trusted::be64);
    assert(padded(seq![1u8, 2])[0] == 1 && padded(seq![1u8, 2])[1] == 2 && padded(seq![1u8, 2])[2] == 0);
    assert(head_of(seq![1u8, 2]) == 0x0102_0000_0000_0000) by (compute);
    assert(head_of(seq![]) == 0) by (compute);
    assert(head_of(seq![1u8, 2, 3, 4, 5, 6, 7, 8, 9]) == 0x0102_0304_0506_0708) by (compute);
}

// If `validate` loses its contract, or `valid_page` says less, Verus refuses this. Without it, Verus would pass and
// verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn validate_keeps_its_contract(p: &[u8], addr: u64) {
    if super::validate(p, addr).is_ok() {
        let n = super::nslots(p);
        assert(valid_page(p@));
        assert(super::MIN_PAGE <= p.len() <= super::MAX_PAGE);
        assert(is_leaf_of(p@) && level_of(p@) == 0 || kind_of(p@) == super::INTERIOR && level_of(p@) >= 1 && n > 0);
        assert(prefix_len_of(p@) > 0 ==> is_leaf_of(p@));
        assert(holes_of(p@) <= p.len() - heap_of(p@));
        assert(slots_at_of(p@) + super::SLOT * n <= heap_of(p@));
        assert(used_of(p@, n as int) + holes_of(p@) == p.len() - heap_of(p@));
        if n > 1 {
            assert(entry_ok(p@, 1) && apart(p@, 0, 1) && rises(p@, 1));
            assert(heap_of(p@) <= slot_of(p@, 1) && end_of(p@, 1) <= p.len());
            assert(prefix_len_of(p@) + u16_in(p@, slot_of(p@, 1)) <= max_key_of(p.len() as int));
            assert(end_of(p@, 0) <= slot_of(p@, 1) || end_of(p@, 1) <= slot_of(p@, 0));
            assert(below(suffix_of(p@, 0), suffix_of(p@, 1)));
        }
    }
}

// The contracts as a caller uses them: on a valid page each of them may be called for every entry,
// and `search` and `route` for any key. If one of them loses its contract, or asks for more than `valid_page` gives,
// Verus refuses this.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn readers_keep_their_contracts(p: &[u8], k: &[u8], i: usize, out: &mut Vec<u8>)
    requires
        valid_page(p@),
        i < nslots_of(p@),
{
    let n = super::nslots(p);
    let (pre, free, used) = (super::prefix(p), super::free_space(p), super::used(p));
    assert(pre@.len() == prefix_len_of(p@) && free + used == p.len() - super::HDR);
    let key = super::key(p, i);
    super::key_into(p, i, out);
    assert(key@ == out@ && key@.len() == pre@.len() + suffix_of(p@, i as int).len());
    if super::is_leaf(p) {
        let v = super::value(p, i);
        assert(v@ == value_of(p@, i as int));
    } else {
        let c = super::child(p, i);
        assert(c == child_of(p@, i as int));
        // an interior page has an entry, so `route` names one
        let r = super::route(p, k);
        assert(r < n && (r > 0 ==> key_of(p@, r as int) == k@ || below(key_of(p@, r as int), k@)));
        assert(r + 1 < n ==> below(k@, key_of(p@, r + 1)));
        let _ = super::child(p, r);
    }
    match super::search(p, k) {
        Ok(at) => {
            assert(at < n && key_of(p@, at as int) == k@);
            assert(at > 0 ==> below(key_of(p@, at - 1), k@));
            assert(at + 1 < n ==> below(k@, key_of(p@, at + 1)));
        },
        Err(at) => {
            assert(at <= n);
            assert(at > 0 ==> below(key_of(p@, at - 1), k@));
            assert(at < n ==> below(k@, key_of(p@, at as int)));
        },
    }
}

} // verus!
