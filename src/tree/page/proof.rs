//! What Verus proves about the page: [`validate`](super::validate) returns for any bytes, and what it accepts is a
//! page as `valid_page` says, with its address and its checksum, and `arrives` accepts only the one its parent names; on
//! a valid page each read accessor returns what the format says, and `search` finds the place of a key; `rebuild` keeps
//! a page and its entries, and `clear` gives an empty page; `insert_leaf` and `insert_child` add one entry, or leave
//! the page as it is; `set_value` changes one value and `remove` takes one entry out; `split` shares the entries of a
//! page between two and loses none. Only the feature `verify` compiles this file.
//!
//! The format is said of a `Seq<u8>`, not of a slice, so that a later proof can speak of a page before and after a change.
//! `open(super)`: the text of a contract that names a private constant can be read in `page` only.
//! `leaf_changes` says those contracts of the writers of a leaf for a proof outside `page`, in the words of the map.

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

/// What `max_entry` needs, so that its result does not go below zero.
pub open spec fn max_entry_pre(psz: usize) -> bool {
    psz >= super::MIN_PAGE
}

/// The contract of `max_entry`.
pub open spec fn max_entry_post(psz: usize, r: usize) -> bool {
    r == psz / 4 - 32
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

/// The checksum the header holds.
pub open spec fn crc_in(p: Seq<u8>) -> u32 {
    vstd::bytes::spec_u32_from_le_bytes(p.subrange(super::field::CRC as int, super::field::CRC + 4))
}

/// The number the page was sealed with.
pub open spec fn lsn_of(p: Seq<u8>) -> u64 {
    vstd::bytes::spec_u64_from_le_bytes(p.subrange(super::field::LSN as int, super::field::LSN + 8))
}

/// The address the page was written to.
pub open spec fn addr_of(p: Seq<u8>) -> u64 {
    vstd::bytes::spec_u64_from_le_bytes(p.subrange(super::field::ADDR as int, super::field::ADDR + 8))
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

/// Where the value of entry `i` of a leaf starts.
pub open spec fn value_at_of(p: Seq<u8>, i: int) -> int {
    slot_of(p, i) + 4 + u16_in(p, slot_of(p, i))
}

/// The value of entry `i` of a leaf.
pub open spec fn value_of(p: Seq<u8>, i: int) -> Seq<u8> {
    let at = value_at_of(p, i);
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

/// Bytes of the old prefix that `rebuild` puts back into every entry.
pub open spec fn back_of(p: Seq<u8>, q: int) -> Seq<u8> {
    prefix_of(p).skip(if q < prefix_len_of(p) { q } else { prefix_len_of(p) })
}

/// Bytes of every key that `rebuild` moves into the prefix.
pub open spec fn cut_for(p: Seq<u8>, q: int) -> int {
    if q > prefix_len_of(p) { q - prefix_len_of(p) } else { 0 }
}

/// The bytes of entry `i` when the prefix has `q` bytes.
pub open spec fn len_for(p: Seq<u8>, q: int, i: int) -> int {
    entry_len_of(p, slot_of(p, i)) + prefix_len_of(p) - q
}

/// The bytes of the first `n` entries when the prefix has `q` bytes.
pub open spec fn packed_of(p: Seq<u8>, n: int, q: int) -> int
    decreases n,
{
    if n <= 0 {
        0
    } else {
        packed_of(p, n - 1, q) + len_for(p, q, n - 1)
    }
}

/// What `rebuild` needs: a prefix that the page may get, and room for the slots and the entries as they are then.
pub open(super) spec fn rebuild_pre(p: Seq<u8>, q: usize) -> bool {
    let n = nslots_of(p);
    &&& may_be_prefix(p, q)
    &&& super::HDR + q + super::SLOT * n + packed_of(p, n, q as int) <= p.len()
}

/// `p` is a whole page that may get a prefix of `q` bytes: a leaf can have one, and every key starts with it.
pub open(super) spec fn may_be_prefix(p: Seq<u8>, q: usize) -> bool {
    let (n, old) = (nslots_of(p), prefix_len_of(p));
    &&& whole_page(p)
    &&& q <= super::MAX_PREFIX
    &&& q > 0 ==> is_leaf_of(p)
    &&& q > old ==> n > 0 && forall|i: int|
        0 <= i < n ==> #[trigger] begins(suffix_of(p, i), suffix_of(p, 0).take(q - old))
    &&& q > old ==> q - old <= suffix_of(p, 0).len()
}

/// The contract of `rebuild`.
pub open(super) spec fn rebuild_post(old: Seq<u8>, new: Seq<u8>, q: usize) -> bool {
    &&& whole_page(new)
    &&& new.len() == old.len() && kind_of(new) == kind_of(old) && level_of(new) == level_of(old)
    &&& rest_of_header_stays(old, new)
    &&& prefix_len_of(new) == q && holes_of(new) == 0
    &&& prefix_of(new) == prefix_for(old, q as int)
    &&& used_of(new, nslots_of(new)) == packed_of(old, nslots_of(old), q as int)
    &&& same_entries(old, new)
    &&& view_of(new) == view_of(old)
    &&& valid_page(old) ==> valid_page(new)
}

/// `e` is entry `i` of `p` as `rebuild` writes it for a prefix of `q` bytes.
#[verifier::opaque]
pub open spec fn moved(p: Seq<u8>, q: int, i: int, e: Seq<u8>) -> bool {
    let off = slot_of(p, i);
    let hdr = if is_leaf_of(p) { 4int } else { 2int };
    let (back, cut) = (back_of(p, q), cut_for(p, q));
    &&& e.len() == len_for(p, q, i)
    &&& u16_in(e, 0) == u16_in(p, off) + prefix_len_of(p) - q
    &&& e.subrange(2, hdr) == p.subrange(off + 2, off + hdr)
    &&& e.subrange(hdr, hdr + back.len()) == back
    &&& e.subrange(hdr + back.len(), e.len() as int) == p.subrange(off + hdr + cut, end_of(p, i))
}

/// What holds in the first loop of `rebuild`: `heap` holds the first `i` entries one after the other, as they are
/// with a prefix of `q` bytes. `n`, `hdr`, `back` and `cut` are what the function names so.
pub open(super) spec fn packing(
    p: Seq<u8>,
    q: usize,
    n: usize,
    hdr: usize,
    back: Seq<u8>,
    cut: usize,
    heap: Seq<u8>,
    i: usize,
) -> bool {
    &&& rebuild_pre(p, q)
    &&& n == nslots_of(p) && hdr == if is_leaf_of(p) { 4int } else { 2int }
    &&& back =~= back_of(p, q as int) && cut == cut_for(p, q as int)
    &&& i <= n
    &&& heap.len() == packed_of(p, i as int, q as int) <= p.len()
    &&& forall|j: int|
        0 <= j < i ==> moved(
            p,
            q as int,
            j,
            heap.subrange(#[trigger] packed_of(p, j, q as int), packed_of(p, j + 1, q as int)),
        )
}

/// What one turn of the first loop of `rebuild` knows: entry `i` lies in the page, the bytes that leave its key are
/// there, and with the entry written to the end of `heap`, the loop may go on.
pub open(super) spec fn packed(
    p: Seq<u8>,
    q: usize,
    n: usize,
    hdr: usize,
    back: Seq<u8>,
    cut: usize,
    heap: Seq<u8>,
    i: usize,
) -> bool {
    let off = slot_of(p, i as int);
    let klen = u16_in(p, off);
    &&& entry_ok(p, i as int)
    &&& cut <= klen
    &&& klen + back.len() - cut <= u16::MAX
    &&& forall|v: usize, two: Seq<u8>, new: Seq<u8>, i2: usize|
        {
            &&& #[trigger] le16_post(v, two) && v == klen + back.len() - cut
            &&& new =~= heap + two + p.subrange(off + 2, off + hdr) + back + p.subrange(
                off + hdr + cut,
                off + entry_len_of(p, off),
            )
            &&& i2 == i + 1
        } ==> #[trigger] packing(p, q, n, hdr, back, cut, new, i2)
}

/// Entry `j` is in the page, and its key has the bytes that `rebuild` moves into the prefix.
proof fn key_has_cut(p: Seq<u8>, q: usize, j: int)
    requires
        may_be_prefix(p, q),
        0 <= j < nslots_of(p),
    ensures
        entry_ok(p, j),
        0 <= slot_of(p, j),
        0 <= cut_for(p, q as int) <= u16_in(p, slot_of(p, j)),
        len_for(p, q as int, j) >= if is_leaf_of(p) { 4int } else { 14int },
        back_of(p, q as int).len() - cut_for(p, q as int) == prefix_len_of(p) - q,
        prefix_of(p).len() == prefix_len_of(p),
{
    assert(entry_ok(p, j));
    assert(q > prefix_len_of(p) ==> begins(suffix_of(p, j), suffix_of(p, 0).take(q - prefix_len_of(p))));
}

/// An entry has bytes with any prefix that `rebuild` may give, so more entries take more.
proof fn packed_grows(p: Seq<u8>, q: usize, i: int, n: int)
    requires
        may_be_prefix(p, q),
        0 <= i <= n <= nslots_of(p),
    ensures
        0 <= packed_of(p, i, q as int) <= packed_of(p, n, q as int),
    decreases n,
{
    if i < n {
        packed_grows(p, q, i, n - 1);
        key_has_cut(p, q, n - 1);
    } else if n > 0 {
        packed_grows(p, q, n - 1, n - 1);
        key_has_cut(p, q, n - 1);
    }
}

/// The four parts that `rebuild` writes for entry `i` are that entry, moved.
proof fn moves(p: Seq<u8>, q: int, i: int, two: Seq<u8>)
    requires
        entry_ok(p, i),
        0 <= slot_of(p, i),
        cut_for(p, q) <= u16_in(p, slot_of(p, i)),
        0 <= q,
        two.len() == 2,
        u16_in(two, 0) == u16_in(p, slot_of(p, i)) + prefix_len_of(p) - q,
        prefix_of(p).len() == prefix_len_of(p),
    ensures
        ({
            let off = slot_of(p, i);
            let hdr = if is_leaf_of(p) { 4int } else { 2int };
            let e = two + p.subrange(off + 2, off + hdr) + back_of(p, q) + p.subrange(
                off + hdr + cut_for(p, q),
                off + entry_len_of(p, off),
            );
            moved(p, q, i, e) && e.len() == len_for(p, q, i)
        }),
{
    reveal(moved);
    let off = slot_of(p, i);
    let hdr = if is_leaf_of(p) { 4int } else { 2int };
    let (back, cut) = (back_of(p, q), cut_for(p, q));
    let (a, b) = (p.subrange(off + 2, off + hdr), p.subrange(off + hdr + cut, off + entry_len_of(p, off)));
    let e = two + a + back + b;
    assert(e.subrange(0, 2) =~= two.subrange(0, 2));
    assert(e.subrange(2, hdr) =~= a);
    assert(e.subrange(hdr, hdr + back.len()) =~= back);
    assert(e.subrange(hdr + back.len(), e.len() as int) =~= b);
}

/// The hint in the first loop of `rebuild`.
pub proof fn packs(p: Seq<u8>, q: usize, n: usize, hdr: usize, back: Seq<u8>, cut: usize, heap: Seq<u8>, i: usize)
    requires
        packing(p, q, n, hdr, back, cut, heap, i),
        i < n,
    ensures
        packed(p, q, n, hdr, back, cut, heap, i),
{
    let qi = q as int;
    let off = slot_of(p, i as int);
    let klen = u16_in(p, off);
    key_has_cut(p, q, i as int);
    packed_grows(p, q, i + 1, n as int);
    let (a, b) = (p.subrange(off + 2, off + hdr), p.subrange(off + hdr + cut, off + entry_len_of(p, off)));
    assert forall|v: usize, two: Seq<u8>, new: Seq<u8>, i2: usize|
        {
            &&& #[trigger] le16_post(v, two) && v == klen + back.len() - cut
            &&& new == heap + two + a + back + b
            &&& i2 == i + 1
        } implies #[trigger] packing(p, q, n, hdr, back, cut, new, i2) by {
        let e = two + a + back + b;
        assert(two.subrange(0, 2) =~= two);
        moves(p, qi, i as int, two);
        assert(new =~= heap + e);
        assert forall|j: int| 0 <= j < i + 1 implies moved(
            p,
            qi,
            j,
            new.subrange(#[trigger] packed_of(p, j, qi), packed_of(p, j + 1, qi)),
        ) by {
            packed_grows(p, q, j, j + 1);
            packed_grows(p, q, j + 1, i as int + 1);
            if j < i {
                packed_grows(p, q, j + 1, i as int);
                assert(new.subrange(packed_of(p, j, qi), packed_of(p, j + 1, qi)) =~= heap.subrange(
                    packed_of(p, j, qi),
                    packed_of(p, j + 1, qi),
                ));
            } else {
                assert(new.subrange(packed_of(p, j, qi), packed_of(p, j + 1, qi)) =~= e);
            }
        }
    }
}

/// The prefix that `rebuild` writes.
pub open spec fn prefix_for(p: Seq<u8>, q: int) -> Seq<u8> {
    if q <= prefix_len_of(p) {
        prefix_of(p).take(q)
    } else {
        prefix_of(p) + suffix_of(p, 0).take(q - prefix_len_of(p))
    }
}

/// What holds in the second loop of `rebuild`: the header, the new prefix and the entries are in `new`, and the first
/// `i` slots; entry `i` starts at `at`.
pub open(super) spec fn placing(
    old: Seq<u8>,
    new: Seq<u8>,
    q: usize,
    n: usize,
    hdr: usize,
    back: Seq<u8>,
    cut: usize,
    heap: Seq<u8>,
    at: usize,
    i: usize,
) -> bool {
    let top = new.len() - heap.len();
    &&& packing(old, q, n, hdr, back, cut, heap, n)
    &&& new.len() == old.len() <= super::MAX_PAGE
    &&& super::HDR + q + super::SLOT * n <= top
    &&& forall|x: int| super::field::NSLOTS <= x < super::field::HEAP ==> #[trigger] new[x] == old[x]
    &&& rest_of_header_stays(old, new)
    &&& prefix_len_of(new) == q
    &&& forall|x: int|
        super::HDR <= x < super::HDR + q ==> #[trigger] new[x] == prefix_for(old, q as int)[x - super::HDR]
    &&& forall|x: int| top <= x < new.len() ==> #[trigger] new[x] == heap[x - top]
    &&& heap_of(new) == top && holes_of(new) == 0
    &&& i <= n && at == top + packed_of(old, i as int, q as int)
    &&& forall|j: int| 0 <= j < i ==> slot_of(new, j) == top + #[trigger] packed_of(old, j, q as int)
}

/// The entry `e`, which lies at `s` in `new`, is entry `j` of `old`: as long as counted, with the key that lost or
/// got bytes at its start, and with the same bytes after the key.
#[verifier::spinoff_prover]  // near the limit of the solver: an edit elsewhere in the file made it fail
proof fn lands(old: Seq<u8>, new: Seq<u8>, q: int, j: int, e: Seq<u8>, s: int)
    requires
        moved(old, q, j, e),
        entry_ok(old, j),
        0 <= slot_of(old, j),
        0 <= cut_for(old, q) <= u16_in(old, slot_of(old, j)),
        0 <= q,
        prefix_of(old).len() == prefix_len_of(old),
        0 <= s,
        s + e.len() <= new.len(),
        new.subrange(s, s + e.len()) == e,
        is_leaf_of(new) == is_leaf_of(old),
    ensures
        entry_len_of(new, s) == len_for(old, q, j),
        u16_in(new, s) == u16_in(old, slot_of(old, j)) + prefix_len_of(old) - q,
        slot_of(new, j) == s ==> suffix_of(new, j) == back_of(old, q) + suffix_of(old, j).skip(cut_for(old, q)),
        slot_of(new, j) == s ==> rest_of(new, j) == rest_of(old, j),
{
    reveal(moved);
    let off = slot_of(old, j);
    let hdr = if is_leaf_of(old) { 4int } else { 2int };
    let (back, cut) = (back_of(old, q), cut_for(old, q));
    let klen = u16_in(old, off);
    assert(new.subrange(s, s + 2) =~= e.subrange(0, 2));
    if is_leaf_of(old) {
        assert(new.subrange(s + 2, s + 4) =~= e.subrange(2, 4));
        assert(old.subrange(off + 2, off + 4) =~= old.subrange(off + 2, off + hdr));
    }
    if slot_of(new, j) == s {
        let tail = old.subrange(off + hdr + cut, end_of(old, j));
        assert(e.subrange(hdr + back.len(), e.len() as int) == tail);
        assert(suffix_of(new, j) =~= e.subrange(hdr, hdr + back.len()) + tail.take(klen - cut));
        assert(tail.take(klen - cut) =~= suffix_of(old, j).skip(cut));
        assert(rest_of(new, j) =~= tail.skip(klen - cut));
        assert(tail.skip(klen - cut) =~= rest_of(old, j));
    }
}

/// Entry `j` lies in `new` where the entries before it end, and it is entry `j` of `old`, moved.
proof fn placed_at(
    old: Seq<u8>,
    new: Seq<u8>,
    q: usize,
    n: usize,
    hdr: usize,
    back: Seq<u8>,
    cut: usize,
    heap: Seq<u8>,
    at: usize,
    i: usize,
    j: int,
)
    requires
        placing(old, new, q, n, hdr, back, cut, heap, at, i),
        0 <= j < n,
    ensures
        ({
            let s = new.len() - heap.len() + packed_of(old, j, q as int);
            let e = heap.subrange(packed_of(old, j, q as int), packed_of(old, j + 1, q as int));
            &&& moved(old, q as int, j, e) && e.len() == len_for(old, q as int, j)
            &&& super::HDR + q + super::SLOT * n <= s && s + e.len() <= new.len()
            &&& new.subrange(s, s + e.len()) == e
            &&& is_leaf_of(new) == is_leaf_of(old)
        }),
{
    let qi = q as int;
    packed_grows(old, q, j, j + 1);
    packed_grows(old, q, j + 1, n as int);
    key_has_cut(old, q, j);
    let s = new.len() - heap.len() + packed_of(old, j, qi);
    let e = heap.subrange(packed_of(old, j, qi), packed_of(old, j + 1, qi));
    assert(new.subrange(s, s + e.len()) =~= e);
}

/// What one turn of the second loop of `rebuild` knows: the entry at `at` is entry `i`, and it lies in the page.
pub open(super) spec fn placed(old: Seq<u8>, new: Seq<u8>, q: usize, n: usize, at: usize, i: usize) -> bool {
    &&& entry_len_of(new, at as int) == len_for(old, q as int, i as int) >= 4
    &&& super::HDR + q + super::SLOT * n <= at && at + len_for(old, q as int, i as int) <= new.len()
    &&& packed_of(old, i + 1, q as int) == packed_of(old, i as int, q as int) + len_for(old, q as int, i as int)
}

/// The hint in the second loop of `rebuild`.
pub proof fn places(
    old: Seq<u8>,
    new: Seq<u8>,
    q: usize,
    n: usize,
    hdr: usize,
    back: Seq<u8>,
    cut: usize,
    heap: Seq<u8>,
    at: usize,
    i: usize,
)
    requires
        placing(old, new, q, n, hdr, back, cut, heap, at, i),
        i < n,
    ensures
        placed(old, new, q, n, at, i),
{
    let qi = q as int;
    placed_at(old, new, q, n, hdr, back, cut, heap, at, i, i as int);
    key_has_cut(old, q, i as int);
    lands(old, new, qi, i as int, heap.subrange(packed_of(old, i as int, qi), packed_of(old, i + 1, qi)), at as int);
}

/// The new prefix and the new rest of a key are the old key.
proof fn same_key(pre: Seq<u8>, first: Seq<u8>, suf: Seq<u8>, q: int)
    requires
        0 <= q,
        q > pre.len() ==> q - pre.len() <= first.len() && begins(suf, first.take(q - pre.len())),
    ensures
        ({
            let cut = if q > pre.len() { q - pre.len() } else { 0 };
            let new_pre = if q <= pre.len() { pre.take(q) } else { pre + first.take(q - pre.len()) };
            new_pre + (pre.skip(if q < pre.len() { q } else { pre.len() as int }) + suf.skip(cut)) == pre + suf
        }),
{
    let cut = if q > pre.len() { q - pre.len() } else { 0 };
    let new_pre = if q <= pre.len() { pre.take(q) } else { pre + first.take(q - pre.len()) };
    let back = pre.skip(if q < pre.len() { q } else { pre.len() as int });
    if q > pre.len() {
        assert(suf.take(cut) =~= first.take(cut));
    }
    assert(new_pre + (back + suf.skip(cut)) =~= pre + suf);
}

/// The entries that `rebuild` wrote take the bytes that were counted for them.
proof fn used_is_packed(old: Seq<u8>, new: Seq<u8>, q: int, n: int)
    requires
        forall|j: int| 0 <= j < n ==> entry_len_of(new, #[trigger] slot_of(new, j)) == len_for(old, q, j),
    ensures
        used_of(new, n) == packed_of(old, n, q),
    decreases n,
{
    if n > 0 {
        used_is_packed(old, new, q, n - 1);
        assert(entry_len_of(new, slot_of(new, n - 1)) == len_for(old, q, n - 1));
    }
}

/// Two keys still order the same when each lost the same `cut` bytes at its start and got `back` there.
proof fn still_rises(a: Seq<u8>, b: Seq<u8>, back: Seq<u8>, cut: int)
    requires
        below(a, b),
        0 <= cut <= a.len(),
        cut <= b.len(),
        forall|i: int| 0 <= i < cut ==> a[i] == b[i],
    ensures
        below(back + a.skip(cut), back + b.skip(cut)),
{
    order_skips(a, b, cut);
    let (x, y) = (back + a.skip(cut), back + b.skip(cut));
    order_skips(x, y, back.len() as int);
    assert(x.skip(back.len() as int) =~= a.skip(cut) && y.skip(back.len() as int) =~= b.skip(cut));
}

/// What `rebuilt` knows of entry `j` of the new page.
spec fn entry_same(old: Seq<u8>, new: Seq<u8>, q: int, j: int) -> bool {
    &&& slot_of(new, j) == new.len() - packed_of(old, nslots_of(old), q) + packed_of(old, j, q)
    &&& entry_len_of(new, slot_of(new, j)) == len_for(old, q, j)
    &&& u16_in(new, slot_of(new, j)) == u16_in(old, slot_of(old, j)) + prefix_len_of(old) - q
    &&& suffix_of(new, j) == back_of(old, q) + suffix_of(old, j).skip(cut_for(old, q))
    &&& rest_of(new, j) == rest_of(old, j)
    &&& key_of(new, j) == key_of(old, j)
}

/// The hint at the end of `rebuild`.
pub proof fn rebuilt(
    old: Seq<u8>,
    new: Seq<u8>,
    q: usize,
    n: usize,
    hdr: usize,
    back: Seq<u8>,
    cut: usize,
    heap: Seq<u8>,
    at: usize,
)
    requires
        placing(old, new, q, n, hdr, back, cut, heap, at, n),
    ensures
        rebuild_post(old, new, q),
{
    let qi = q as int;
    assert(new.subrange(10, 12) =~= old.subrange(10, 12));
    assert(nslots_of(new) == n && kind_of(new) == kind_of(old) && level_of(new) == level_of(old));
    assert(prefix_of(new) =~= prefix_for(old, qi));
    assert forall|j: int| 0 <= j < n implies #[trigger] entry_same(old, new, qi, j) by {
        key_has_cut(old, q, j);
        placed_at(old, new, q, n, hdr, back, cut, heap, at, n, j);
        let s = new.len() - heap.len() + packed_of(old, j, qi);
        lands(old, new, qi, j, heap.subrange(packed_of(old, j, qi), packed_of(old, j + 1, qi)), s);
        same_key(prefix_of(old), suffix_of(old, 0), suffix_of(old, j), qi);
    }
    assert forall|j: int| 0 <= j < n implies #[trigger] entry_ok(new, j) by {
        assert(entry_same(old, new, qi, j));
        key_has_cut(old, q, j);
        packed_grows(old, q, j, j + 1);
        packed_grows(old, q, j + 1, n as int);
    }
    assert forall|i: int, j: int| 0 <= i < j < n implies #[trigger] apart(new, i, j) by {
        assert(entry_same(old, new, qi, i) && entry_same(old, new, qi, j));
        packed_grows(old, q, i + 1, j);
    }
    assert forall|j: int| 0 < j < n implies #[trigger] rises(new, j) by {
        assert(entry_same(old, new, qi, j - 1) && entry_same(old, new, qi, j));
        key_has_cut(old, q, j - 1);
        key_has_cut(old, q, j);
        assert(rises(old, j));
        let (a, b) = (suffix_of(old, j - 1), suffix_of(old, j));
        if cut > 0 {
            let c = suffix_of(old, 0).take(cut as int);
            assert(begins(a, c) && begins(b, c));
        }
        still_rises(a, b, back, cut as int);
    }
    assert forall|j: int| 0 <= j < n implies entry_len_of(new, #[trigger] slot_of(new, j)) == len_for(old, qi, j) by {
        assert(entry_same(old, new, qi, j));
    }
    used_is_packed(old, new, qi, n as int);
    assert forall|j: int| 0 <= j < n implies key_of(new, j) == key_of(old, j) && rest_of(new, j) == rest_of(old, j) by {
        assert(entry_same(old, new, qi, j));
    }
    same_view(old, new, n as int);
}

/// With the prefix it has, a page packs to the bytes its entries take now.
pub proof fn packed_as_is(p: Seq<u8>, n: int)
    ensures
        packed_of(p, n, prefix_len_of(p)) == used_of(p, n),
    decreases n,
{
    if n > 0 {
        packed_as_is(p, n - 1);
    }
}

// The contracts as a caller uses them. `open_entry` moves the entries of a page together: that keeps the page valid,
// each entry in its place and the map. `remove` and `tidy` clear a page: a leaf is then valid and has no entry. If
// one of the two loses its contract, or says less, Verus refuses this or `rebuild_takes_any_prefix`.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn writers_keep_their_contracts(p: &mut [u8], i: usize)
    requires
        valid_page(old(p)@),
        i < nslots_of(old(p)@),
{
    let q = super::prefix_len(p);
    proof {
        packed_as_is(p@, nslots_of(p@));
    }
    super::rebuild(p, q);
    assert(valid_page(p@) && p@.len() == old(p)@.len());
    assert(holes_of(p@) == 0 && prefix_len_of(p@) == prefix_len_of(old(p)@));
    assert(nslots_of(p@) == nslots_of(old(p)@) && kind_of(p@) == kind_of(old(p)@) && level_of(p@) == level_of(old(p)@));
    assert(key_of(p@, i as int) == key_of(old(p)@, i as int) && rest_of(p@, i as int) == rest_of(old(p)@, i as int));
    assert(view_of(p@) == view_of(old(p)@));
    assert(gap_of(p@) == free_space_of(old(p)@));
    super::clear(p);
    assert(nslots_of(p@) == 0 && prefix_len_of(p@) == 0 && holes_of(p@) == 0 && heap_of(p@) == p@.len());
    assert(view_of(p@) == Map::<Seq<u8>, Seq<u8>>::empty());
    assert(is_leaf_of(old(p)@) ==> valid_page(p@));
    assert(sorted_page(p@));
    assert(p@.len() == old(p)@.len() && kind_of(p@) == kind_of(old(p)@) && level_of(p@) == level_of(old(p)@));
    assert(rest_of_header_stays(old(p)@, p@));
}

// `insert_leaf` and `tidy` give `rebuild` another prefix than the page has: all of its contract holds for any `q`.
#[expect(dead_code, reason = "only Verus reads it")]
fn rebuild_takes_any_prefix(p: &mut [u8], q: usize)
    requires
        rebuild_pre(old(p)@, q),
    ensures
        whole_page(final(p)@),
        valid_page(old(p)@) ==> valid_page(final(p)@),
        final(p)@.len() == old(p)@.len(),
        kind_of(final(p)@) == kind_of(old(p)@) && level_of(final(p)@) == level_of(old(p)@),
        rest_of_header_stays(old(p)@, final(p)@),
        prefix_len_of(final(p)@) == q && holes_of(final(p)@) == 0,
        prefix_of(final(p)@) == prefix_for(old(p)@, q as int),
        used_of(final(p)@, nslots_of(final(p)@)) == packed_of(old(p)@, nslots_of(old(p)@), q as int),
        same_entries(old(p)@, final(p)@),
        view_of(final(p)@) == view_of(old(p)@),
{
    super::rebuild(p, q);
}

/// Bytes in use if the page had no prefix: it goes once into every key.
pub open(super) spec fn full_used_of(p: Seq<u8>) -> int {
    space_in_use_of(p) - prefix_len_of(p) + nslots_of(p) * prefix_len_of(p)
}

/// The hint in `full_used`: the prefix is a part of what is in use, and the product is small.
pub proof fn full_used_fits(p: Seq<u8>)
    requires
        header_ok(p),
    ensures
        space_in_use_of(p) >= prefix_len_of(p),
        0 <= nslots_of(p) * prefix_len_of(p) <= super::MAX_PAGE / 2 * 255,
{
    let (n, q) = (nslots_of(p), prefix_len_of(p));
    assert(0 <= n * q <= super::MAX_PAGE / 2 * 255) by (nonlinear_arith)
        requires
            0 <= n <= super::MAX_PAGE / 2,
            0 <= q <= 255,
    ;
}

/// The contract of `used_with`: the bytes of the prefix, of the slots, and of the entries as `rebuild` packs them.
pub open(super) spec fn used_with_post(p: Seq<u8>, q: usize, r: usize) -> bool {
    r <= super::MAX_PAGE * 257 && r == q + super::SLOT * nslots_of(p) + packed_of(p, nslots_of(p), q as int)
}

/// With a prefix of `q` bytes the first `n` entries take what they take now, and each of them the bytes that the prefix
/// loses.
proof fn packed_sum(p: Seq<u8>, n: int, q: int)
    requires
        n >= 0,
    ensures
        packed_of(p, n, q) == used_of(p, n) + n * (prefix_len_of(p) - q),
    decreases n,
{
    let d = prefix_len_of(p) - q;
    if n > 0 {
        packed_sum(p, n - 1, q);
        assert(n * d == (n - 1) * d + d) by (nonlinear_arith);
    } else {
        assert(n * d == 0) by (nonlinear_arith)
            requires
                n == 0,
        ;
    }
}

/// The hint in `used_with`: the sums do not overflow, and they give the bytes that `rebuild` packs.
pub proof fn used_with_fits(p: Seq<u8>, q: usize)
    requires
        may_be_prefix(p, q),
    ensures
        full_used_of(p) + q - nslots_of(p) * q == q + 2 * nslots_of(p) + packed_of(p, nslots_of(p), q as int),
        0 <= nslots_of(p) * q <= super::MAX_PAGE / 2 * 255,
        packed_of(p, nslots_of(p), q as int) >= 0,
        full_used_of(p) <= super::MAX_PAGE * 256,
        2 * nslots_of(p) + packed_of(p, nslots_of(p), q as int) <= super::MAX_PAGE * 256,
{
    let (n, old) = (nslots_of(p), prefix_len_of(p));
    packed_sum(p, n, q as int);
    packed_grows(p, q, 0, n);
    assert(0 <= n * q <= super::MAX_PAGE / 2 * 255 && 0 <= n * old <= super::MAX_PAGE / 2 * 255) by (nonlinear_arith)
        requires
            0 <= n <= super::MAX_PAGE / 2,
            0 <= q <= 255,
            0 <= old <= 255,
    ;
    assert(n * (old - q) == n * old - n * q) by (nonlinear_arith);
}

/// The contract of `best_prefix`: a prefix that the page may get, and that `extra` starts with. Without `extra`, and
/// with two entries or more, it is no shorter than the one the page has. Not that it is the longest.
pub open(super) spec fn best_prefix_post(p: Seq<u8>, extra: Option<&[u8]>, q: usize) -> bool {
    &&& may_be_prefix(p, q)
    &&& match extra {
        Some(k) => begins(k@, prefix_for(p, q as int)),
        None => nslots_of(p) >= 2 ==> q >= prefix_len_of(p),
    }
}

/// The hint in `best_prefix`, where `shared` counts the bytes that two keys share. What the first and the last key
/// share, every key shares. And `k` starts with a new prefix if it starts with the old one and its rest shares the
/// other bytes with the first key, or if it shares the new prefix with the old one.
pub proof fn prefix_found(p: Seq<u8>)
    requires
        whole_page(p),
    ensures
        prefix_of(p).len() == prefix_len_of(p),
        nslots_of(p) > 0 ==> suffix_of(p, 0).len() <= p.len(),
        forall|cut: usize, c: int, i: int|
            #![trigger
                shared_post(suffix_of(p, 0), suffix_of(p, nslots_of(p) - 1), cut),
                begins(suffix_of(p, i), suffix_of(p, 0).take(c)),
            ]
            shared_post(suffix_of(p, 0), suffix_of(p, nslots_of(p) - 1), cut) && 0 <= c <= cut && 0 <= i < nslots_of(p)
                ==> begins(suffix_of(p, i), suffix_of(p, 0).take(c)),
        forall|k: Seq<u8>, rest: Seq<u8>, cut: usize, q: int|
            #![trigger shared_post(suffix_of(p, 0), rest, cut), begins(k, prefix_for(p, q))]
            nslots_of(p) > 0 && begins(k, prefix_of(p)) && rest == k.skip(prefix_len_of(p)) && shared_post(
                suffix_of(p, 0),
                rest,
                cut,
            ) && 0 <= q <= prefix_len_of(p) + cut ==> begins(k, prefix_for(p, q)),
        forall|k: Seq<u8>, cut: usize, q: int|
            #![trigger shared_post(prefix_of(p), k, cut), begins(k, prefix_for(p, q))]
            shared_post(prefix_of(p), k, cut) && 0 <= q <= cut ==> begins(k, prefix_for(p, q)),
{
    let (n, old, pre) = (nslots_of(p), prefix_len_of(p), prefix_of(p));
    let (s0, last) = (suffix_of(p, 0), suffix_of(p, n - 1));
    if n > 0 {
        assert(entry_ok(p, 0));
    }
    assert forall|cut: usize, c: int, i: int|
        shared_post(s0, last, cut) && 0 <= c <= cut && 0 <= i < n implies begins(suffix_of(p, i), s0.take(c)) by {
        assert forall|x: int| 0 <= x < c implies s0[x] == last[x] by {
            assert(s0.take(cut as int)[x] == last.take(cut as int)[x]);
        }
        if 0 < i {
            keys_rise(p, 0, i);
        }
        if i < n - 1 {
            keys_rise(p, i, n - 1);
        }
        between(s0, suffix_of(p, i), last, c);
    }
    assert forall|k: Seq<u8>, rest: Seq<u8>, cut: usize, q: int|
        n > 0 && begins(k, pre) && rest == k.skip(old) && shared_post(s0, rest, cut) && 0 <= q <= old
            + cut implies begins(k, prefix_for(p, q)) by {
        assert forall|x: int| 0 <= x < q implies prefix_for(p, q)[x] == #[trigger] k[x] by {
            if x >= old {
                assert(s0.take(cut as int)[x - old] == rest.take(cut as int)[x - old]);
            }
        }
    }
    assert forall|k: Seq<u8>, cut: usize, q: int| #[trigger]
        shared_post(pre, k, cut) && 0 <= q <= cut implies #[trigger] begins(k, prefix_for(p, q)) by {
        assert forall|x: int| 0 <= x < q implies prefix_for(p, q)[x] == #[trigger] k[x] by {
            assert(pre.take(cut as int)[x] == k.take(cut as int)[x]);
        }
    }
}

// `insert_leaf` counts with `used_with` what the page takes with the best prefix, and then rebuilds it. If one of the
// contracts says less, Verus refuses this.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn a_prefix_is_counted_then_written(p: &mut [u8], k: &[u8])
    requires
        valid_page(old(p)@),
{
    let full = super::full_used(p);
    assert(full == space_in_use_of(p@) - prefix_len_of(p@) + nslots_of(p@) * prefix_len_of(p@));
    let q = super::best_prefix(p, Some(k));
    if super::used_with(p, q) <= p.len() - super::HDR {
        super::rebuild(p, q);
        assert(valid_page(p@) && view_of(p@) == view_of(old(p)@));
        assert(prefix_len_of(p@) == q && begins(k@, prefix_of(p@)));
        assert(space_in_use_of(p@) == q + super::SLOT * nslots_of(p@) + used_of(p@, nslots_of(p@)));
    }
}

/// What `open_entry` needs: a whole page, an index up to the number of entries, and a length that can be added to.
pub open(super) spec fn open_entry_pre(p: Seq<u8>, i: usize, len: usize) -> bool {
    whole_page(p) && i <= nslots_of(p) && len + super::SLOT <= usize::MAX
}

/// Entry `j` of `old` is in `new`: at index `j` below `i`, at `j + 1` from `i` on, and not below `floor`.
pub open spec fn kept(old: Seq<u8>, new: Seq<u8>, i: int, j: int, floor: int) -> bool {
    let j2 = if j < i { j } else { j + 1 };
    &&& floor <= slot_of(new, j2)
    &&& entry_ok(new, j2)
    &&& key_of(new, j2) == key_of(old, j) && rest_of(new, j2) == rest_of(old, j)
}

/// `new` is `old` with room of `len` bytes at `off` for a new entry `i`. Its slot is there, its bytes are not written
/// yet: the page is not whole before they are.
pub open(super) spec fn opened(old: Seq<u8>, new: Seq<u8>, i: int, len: int, off: int) -> bool {
    let n = nslots_of(old);
    &&& header_ok(new) && new.len() == old.len()
    &&& kind_of(new) == kind_of(old) && level_of(new) == level_of(old) && rest_of_header_stays(old, new)
    &&& prefix_len_of(new) == prefix_len_of(old) && prefix_of(new) == prefix_of(old)
    &&& nslots_of(new) == n + 1
    &&& heap_of(new) == off && slot_of(new, i) == off && off + len <= new.len()
    &&& holes_of(new) + used_of(old, n) + len == new.len() - off
    &&& forall|j: int| 0 <= j < n ==> #[trigger] kept(old, new, i, j, off + len)
    &&& forall|a: int, b: int| 0 <= a < b <= n && a != i && b != i ==> #[trigger] apart(new, a, b)
}

/// The contract of `open_entry`: `None` exactly if the room is not there, and then nothing changed.
pub open(super) spec fn open_entry_post(old: Seq<u8>, new: Seq<u8>, i: usize, len: usize, r: Option<usize>) -> bool {
    match r {
        None => new == old && free_space_of(old) < len + super::SLOT,
        Some(off) => free_space_of(old) >= len + super::SLOT && opened(old, new, i as int, len as int, off as int),
    }
}

/// What the last lines of `open_entry` do to the bytes of `mid`: the slots from `i` on move up by one, slot `i` and the
/// heap start are `off`, and the number of entries is one more.
pub open(super) spec fn shifted(mid: Seq<u8>, new: Seq<u8>, i: int, off: int) -> bool {
    let (n, at) = (nslots_of(mid), slots_at_of(mid));
    let (here, end) = (at + super::SLOT * i, at + super::SLOT * n);
    &&& new.len() == mid.len()
    &&& forall|x: int| 0 <= x < here && !(super::field::NSLOTS <= x < super::field::HEAP + 2) ==> new[x] == mid[x]
    &&& forall|x: int| here + super::SLOT <= x < end + super::SLOT ==> new[x] == mid[x - super::SLOT]
    &&& forall|x: int| end + super::SLOT <= x < mid.len() ==> new[x] == mid[x]
    &&& u16_in(new, here) == off && nslots_of(new) == n + 1 && heap_of(new) == off
}

/// An entry whose bytes did not change, and whose slot holds the same offset, is the same entry.
proof fn entry_stays(a: Seq<u8>, b: Seq<u8>, ja: int, jb: int, lo: int)
    requires
        a.len() == b.len(),
        is_leaf_of(a) == is_leaf_of(b),
        prefix_of(a) == prefix_of(b),
        slot_of(b, jb) == slot_of(a, ja),
        0 <= lo <= slot_of(a, ja),
        end_of(a, ja) <= a.len(),
        forall|x: int| lo <= x < a.len() ==> a[x] == b[x],
    ensures
        u16_in(b, slot_of(b, jb)) == u16_in(a, slot_of(a, ja)),
        end_of(b, jb) == end_of(a, ja),
        suffix_of(b, jb) == suffix_of(a, ja),
        rest_of(b, jb) == rest_of(a, ja),
        key_of(b, jb) == key_of(a, ja),
{
    let s = slot_of(a, ja);
    assert(b.subrange(s, s + 2) =~= a.subrange(s, s + 2));
    if is_leaf_of(a) {
        assert(b.subrange(s + 2, s + 4) =~= a.subrange(s + 2, s + 4));
    }
    assert(suffix_of(b, jb) =~= suffix_of(a, ja));
    assert(rest_of(b, jb) =~= rest_of(a, ja));
}

/// The hint in `open_entry`, where `mid` is the page after it was rebuilt, or as it was: the room is in the gap, and
/// the last lines make it the room of the new entry.
pub proof fn opens(old: Seq<u8>, mid: Seq<u8>, i: usize, len: usize)
    requires
        open_entry_pre(old, i, len),
        free_space_of(old) >= len + 2,
        mid == old && gap_of(old) >= len + 2 || rebuild_post(old, mid, prefix_len_of(old) as usize),
    ensures
        header_ok(mid),
        nslots_of(mid) == nslots_of(old) && prefix_len_of(mid) == prefix_len_of(old),
        gap_of(mid) >= len + 2,
        nslots_of(mid) < u16::MAX,
        forall|new: Seq<u8>, off: int|
            shifted(mid, new, i as int, off) && off == heap_of(mid) - len ==> #[trigger] opened(
                old,
                new,
                i as int,
                len as int,
                off,
            ),
{
    let n = nslots_of(old);
    packed_as_is(old, n);
    if mid != old {
        packed_as_is(mid, n);
        assert(prefix_of(mid) =~= prefix_of(old));
    }
    assert(whole_page(mid) && used_of(mid, n) == used_of(old, n));
    let at = slots_at_of(mid);
    assert forall|new: Seq<u8>, off: int|
        shifted(mid, new, i as int, off) && off == heap_of(mid) - len implies #[trigger] opened(
        old,
        new,
        i as int,
        len as int,
        off,
    ) by {
        assert(new.subrange(14, 16) =~= mid.subrange(14, 16));
        assert(prefix_of(new) =~= prefix_of(mid));
        assert forall|j: int| 0 <= j < n implies slot_of(new, if j < i { j } else { j + 1 })
            == #[trigger] slot_of(mid, j) by {
            let j2 = if j < i { j } else { j + 1 };
            assert(new.subrange(at + 2 * j2, at + 2 * j2 + 2) =~= mid.subrange(at + 2 * j, at + 2 * j + 2));
        }
        assert forall|j: int| 0 <= j < n implies #[trigger] kept(old, new, i as int, j, off + len) by {
            let j2 = if j < i { j } else { j + 1 };
            assert(entry_ok(mid, j));
            assert(slot_of(new, j2) == slot_of(mid, j));
            entry_stays(mid, new, j, j2, heap_of(mid));
            assert(key_of(mid, j) == key_of(old, j) && rest_of(mid, j) == rest_of(old, j));
        }
        assert forall|a: int, b: int| 0 <= a < b <= n && a != i && b != i implies #[trigger] apart(new, a, b) by {
            let (ja, jb) = (if a < i { a } else { a - 1 }, if b < i { b } else { b - 1 });
            assert(apart(mid, ja, jb) && entry_ok(mid, ja) && entry_ok(mid, jb));
            assert(slot_of(new, a) == slot_of(mid, ja) && slot_of(new, b) == slot_of(mid, jb));
            entry_stays(mid, new, ja, a, heap_of(mid));
            entry_stays(mid, new, jb, b, heap_of(mid));
        }
    }
}

// `open_entry` as an insert uses it. If its contract says less, Verus refuses this.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn open_entry_keeps_its_contract(p: &mut [u8], i: usize, len: usize)
    requires
        valid_page(old(p)@),
        i <= nslots_of(old(p)@),
        len <= super::MAX_PAGE,
{
    let n = super::nslots(p);
    if let Some(off) = super::open_entry(p, i, len) {
        assert(header_ok(p@) && nslots_of(p@) == nslots_of(old(p)@) + 1);
        assert(slot_of(p@, i as int) == off && heap_of(p@) == off && off + len <= p.len());
        assert(rest_of_header_stays(old(p)@, p@) && prefix_of(p@) == prefix_of(old(p)@));
        if i > 0 {
            assert(kept(old(p)@, p@, i as int, 0, off + len));
            assert(key_of(p@, 0) == key_of(old(p)@, 0) && off + len <= slot_of(p@, 0));
        }
        if i < n {
            assert(kept(old(p)@, p@, i as int, i as int, off + len));
            assert(rest_of(p@, i + 1) == rest_of(old(p)@, i as int));
        }
    } else {
        assert(p@ == old(p)@ && free_space_of(p@) < len + super::SLOT);
    }
}

/// The contract of `put`: `part` lies at `at` and ends at `end`, and no other byte changes. The last line follows from
/// the one before: a caller reads numbers and keys as ranges.
pub open spec fn put_post(old: Seq<u8>, new: Seq<u8>, at: usize, part: Seq<u8>, end: usize) -> bool {
    &&& end == at + part.len()
    &&& new.len() == old.len()
    &&& new.subrange(at as int, end as int) =~= part
    &&& forall|x: int| 0 <= x < old.len() && !(at <= x < end) ==> new[x] == old[x]
    &&& forall|a: int, b: int|
        0 <= a <= b <= new.len() && (b <= at || end <= a) ==> #[trigger] new.subrange(a, b) == old.subrange(a, b)
}

/// The hint in `put`: the bytes before `at` and from `end` on are the old ones, and so is every range of them.
pub proof fn ranges_stay(old: Seq<u8>, new: Seq<u8>, at: usize, part: Seq<u8>, end: usize)
    requires
        end == at + part.len(),
        end <= old.len(),
        new == old.subrange(0, at as int) + part + old.subrange(end as int, old.len() as int),
    ensures
        put_post(old, new, at, part, end),
{
    assert forall|a: int, b: int| 0 <= a <= b <= new.len() && (b <= at || end <= a) implies #[trigger] new.subrange(
        a,
        b,
    ) == old.subrange(a, b) by {
        assert(new.subrange(a, b) =~= old.subrange(a, b));
    }
}

/// What `put_leaf` needs: the entry lies in `p`.
pub open spec fn put_leaf_pre(p: &[u8], off: usize, k: &[u8], v: &[u8]) -> bool {
    off + 4 + k.len() + v.len() <= p.len()
}

/// The contract of `put_leaf`: the key `k`, without the prefix, the value `v` and their lengths, if they fit, lie at
/// `off` as an entry, and no other byte changes.
pub open spec fn leaf_entry_at(old: Seq<u8>, new: Seq<u8>, off: usize, k: Seq<u8>, v: Seq<u8>) -> bool {
    let end = off + 4 + k.len() + v.len();
    &&& new.len() == old.len()
    &&& forall|x: int| 0 <= x < old.len() && !(off <= x < end) ==> new[x] == old[x]
    &&& k.len() <= u16::MAX ==> u16_in(new, off as int) == k.len()
    &&& v.len() <= u16::MAX ==> u16_in(new, off + 2) == v.len()
    &&& new.subrange(off + 4, off + 4 + k.len()) =~= k
    &&& new.subrange(off + 4 + k.len(), end) =~= v
}

/// What `put_child` needs: the entry lies in `p`.
pub open spec fn put_child_pre(p: &[u8], off: usize, k: &[u8]) -> bool {
    off + 2 + k.len() + 12 <= p.len()
}

/// The contract of `put_child`: the key `k`, its length, if it fits, and the child `c` lie at `off` as an entry, and
/// no other byte changes.
pub open spec fn child_entry_at(old: Seq<u8>, new: Seq<u8>, off: usize, k: Seq<u8>, c: super::ChildRef) -> bool {
    let end = off + 2 + k.len() + 12;
    &&& new.len() == old.len()
    &&& forall|x: int| 0 <= x < old.len() && !(off <= x < end) ==> new[x] == old[x]
    &&& k.len() <= u16::MAX ==> u16_in(new, off as int) == k.len()
    &&& new.subrange(off + 2, off + 2 + k.len()) =~= k
    &&& child_in(new.subrange(off + 2 + k.len(), new.len() as int)) == c
}

/// The hint in `put_child`: the child that `child_in` reads is the one in the two arrays. They are also written as
/// the contracts of `to_le_bytes` have them.
pub proof fn child_put(p: Seq<u8>, at: int, addr: Seq<u8>, crc: Seq<u8>)
    requires
        0 <= at,
        at + 12 <= p.len(),
        addr.len() == 8,
        crc.len() == 4,
        p.subrange(at, at + 8) == addr,
        p.subrange(at + 8, at + 12) == crc,
    ensures
        child_in(p.subrange(at, p.len() as int)).addr == vstd::bytes::spec_u64_from_le_bytes(addr),
        child_in(p.subrange(at, p.len() as int)).crc == vstd::bytes::spec_u32_from_le_bytes(crc),
        addr == seq![addr[0], addr[1], addr[2], addr[3], addr[4], addr[5], addr[6], addr[7]],
        crc == seq![crc[0], crc[1], crc[2], crc[3]],
{
    let tail = p.subrange(at, p.len() as int);
    assert(tail.subrange(0, 8) =~= p.subrange(at, at + 8) && tail.subrange(8, 12) =~= p.subrange(at + 8, at + 12));
    assert(addr =~= seq![addr[0], addr[1], addr[2], addr[3], addr[4], addr[5], addr[6], addr[7]]);
    assert(crc =~= seq![crc[0], crc[1], crc[2], crc[3]]);
}

/// `new` is `old` with one entry more, at index `i`: the key `k`, and `rest` after it. The other entries keep their
/// order, their keys and what follows the keys.
pub open spec fn added(old: Seq<u8>, new: Seq<u8>, i: int, k: Seq<u8>, rest: Seq<u8>) -> bool {
    let n = nslots_of(old);
    &&& new.len() == old.len() && kind_of(new) == kind_of(old) && level_of(new) == level_of(old)
    &&& rest_of_header_stays(old, new)
    &&& nslots_of(new) == n + 1
    &&& key_of(new, i) == k && rest_of(new, i) == rest
    &&& forall|j: int|
        #![trigger key_of(new, j)]
        #![trigger rest_of(new, j)]
        0 <= j < i ==> key_of(new, j) == key_of(old, j) && rest_of(new, j) == rest_of(old, j)
    &&& forall|j: int|
        #![trigger key_of(old, j)]
        #![trigger rest_of(old, j)]
        i <= j < n ==> key_of(new, j + 1) == key_of(old, j) && rest_of(new, j + 1) == rest_of(old, j)
    &&& view_of(new) == view_of(old).insert(k, rest)
}

/// The bytes of an entry are its lengths, its key without the prefix, and what comes after the key.
proof fn len_of_entry(p: Seq<u8>, j: int)
    requires
        entry_ok(p, j),
        prefix_of(p).len() == prefix_len_of(p),
    ensures
        entry_len_of(p, slot_of(p, j)) == (if is_leaf_of(p) { 4int } else { 2int }) + key_of(p, j).len()
            - prefix_len_of(p) + rest_of(p, j).len(),
{
}

/// The keys of a sorted page rise, as whole keys too.
proof fn whole_keys_rise(p: Seq<u8>, a: int, b: int)
    requires
        entries_ok(p, nslots_of(p)),
        0 <= a < b < nslots_of(p),
        prefix_of(p).len() == prefix_len_of(p),
    ensures
        below(key_of(p, a), key_of(p, b)),
{
    keys_rise(p, a, b);
    let q = prefix_len_of(p);
    order_skips(key_of(p, a), key_of(p, b), q);
    assert(key_of(p, a).skip(q) =~= suffix_of(p, a) && key_of(p, b).skip(q) =~= suffix_of(p, b));
}

/// The entries of `new` up to `m`, where `new` has the entries of `old` and one more at `i`, take what those of `old`
/// take and the bytes of that one.
proof fn used_with_one_more(old: Seq<u8>, new: Seq<u8>, i: int, m: int)
    requires
        0 <= i <= m,
        forall|j: int|
            0 <= j < i ==> entry_len_of(new, slot_of(new, j)) == entry_len_of(old, #[trigger] slot_of(old, j)),
        forall|j: int|
            i <= j < m ==> entry_len_of(new, slot_of(new, j + 1)) == entry_len_of(old, #[trigger] slot_of(old, j)),
    ensures
        used_of(new, i) == used_of(old, i),
        used_of(new, m + 1) == used_of(old, m) + entry_len_of(new, slot_of(new, i)),
    decreases m,
{
    if m > i {
        used_with_one_more(old, new, i, m - 1);
        assert(entry_len_of(new, slot_of(new, m)) == entry_len_of(old, slot_of(old, m - 1)));
    } else {
        assert forall|j: int| 0 <= j < i implies entry_len_of(new, #[trigger] slot_of(new, j)) == len_for(
            old,
            prefix_len_of(old),
            j,
        ) by {
            assert(entry_len_of(new, slot_of(new, j)) == entry_len_of(old, slot_of(old, j)));
        }
        used_is_packed(old, new, prefix_len_of(old), i);
        packed_as_is(old, i);
    }
}

/// The map of `new`, which has the entries of `old` and one more at `i`, is the map of `old` with that one.
#[verifier::spinoff_prover]  // near the limit of the solver: an edit elsewhere in the file made it fail
proof fn view_with_one_more(old: Seq<u8>, new: Seq<u8>, i: int, m: int)
    requires
        0 <= i <= m,
        forall|j: int|
            #![trigger key_of(new, j)]
            #![trigger rest_of(new, j)]
            0 <= j < i ==> key_of(new, j) == key_of(old, j) && rest_of(new, j) == rest_of(old, j),
        forall|j: int|
            #![trigger key_of(old, j)]
            i <= j < m ==> key_of(new, j + 1) == key_of(old, j) && rest_of(new, j + 1) == rest_of(old, j)
                && key_of(old, j) != key_of(new, i),
    ensures
        view_to(new, m + 1) == view_to(old, m).insert(key_of(new, i), rest_of(new, i)),
    decreases m,
{
    if m > i {
        view_with_one_more(old, new, i, m - 1);
        assert(key_of(new, m) == key_of(old, m - 1) && rest_of(new, m) == rest_of(old, m - 1) && key_of(old, m - 1)
            != key_of(new, i));
        assert(view_to(new, m + 1) =~= view_to(old, m).insert(key_of(new, i), rest_of(new, i)));
    } else {
        same_view(old, new, i);
    }
}

/// `base` is `old`, or what `rebuild` made of it: the same page, maybe with another prefix.
pub open spec fn rebuilt_from(old: Seq<u8>, base: Seq<u8>) -> bool {
    &&& whole_page(base) && base.len() == old.len() && kind_of(base) == kind_of(old) && level_of(base) == level_of(old)
    &&& rest_of_header_stays(old, base)
    &&& same_entries(old, base) && view_of(base) == view_of(old)
}

/// Entry `j` of `old` is in `new`, after the entry that was written at `i`, and as long as it was in `base`.
spec fn stayed(old: Seq<u8>, base: Seq<u8>, new: Seq<u8>, i: int, j: int, floor: int) -> bool {
    let j2 = if j < i { j } else { j + 1 };
    &&& entry_ok(new, j2) && floor <= slot_of(new, j2)
    &&& key_of(new, j2) == key_of(old, j) && rest_of(new, j2) == rest_of(old, j)
    &&& entry_len_of(new, slot_of(new, j2)) == entry_len_of(base, slot_of(base, j))
}

/// `new` is `mid` with the entry of the key `k` in the room that `open_entry` made in `base`: `len` bytes at `off`.
/// `old` is the page before `insert_leaf` or `insert_child`.
spec fn written(
    old: Seq<u8>,
    base: Seq<u8>,
    mid: Seq<u8>,
    new: Seq<u8>,
    i: int,
    len: int,
    off: int,
    k: Seq<u8>,
) -> bool {
    let (q, key) = (prefix_len_of(base), off + if is_leaf_of(old) { 4int } else { 2int });
    &&& whole_page(old) && place(old, k, i, false) && k.len() <= max_key_of(old.len() as int)
    &&& rebuilt_from(old, base) && begins(k, prefix_of(base))
    &&& opened(base, mid, i, len, off)
    &&& new.len() == mid.len()
    &&& forall|x: int| 0 <= x < mid.len() && !(off <= x < off + len) ==> new[x] == mid[x]
    &&& entry_len_of(new, off) == len
    &&& u16_in(new, off) == k.len() - q
    &&& new.subrange(key, key + k.len() - q) == k.skip(q)
}

/// What the page is after an entry was written into the room that `open_entry` made: the header, the new entry, and
/// each entry that was there.
proof fn written_at(old: Seq<u8>, base: Seq<u8>, mid: Seq<u8>, new: Seq<u8>, i: int, len: int, off: int, k: Seq<u8>)
    requires
        written(old, base, mid, new, i, len, off, k),
    ensures
        header_ok(new) && new.len() == old.len() && kind_of(new) == kind_of(old) && level_of(new) == level_of(old),
        rest_of_header_stays(old, new),
        nslots_of(new) == nslots_of(old) + 1 && heap_of(new) == off && holes_of(new) == holes_of(mid),
        prefix_len_of(new) == prefix_len_of(base) == prefix_of(new).len(),
        slot_of(new, i) == off && end_of(new, i) == off + len && entry_ok(new, i) && key_of(new, i) == k,
        forall|j: int| 0 <= j < nslots_of(old) ==> #[trigger] stayed(old, base, new, i, j, off + len),
        forall|a: int, b: int| 0 <= a < b <= nslots_of(old) && a != i && b != i ==> #[trigger] apart(new, a, b),
{
    let n = nslots_of(old);
    let q = prefix_len_of(base);
    let at = slots_at_of(mid);
    assert(new.subrange(10, 12) =~= mid.subrange(10, 12));
    assert(new.subrange(12, 14) =~= mid.subrange(12, 14));
    assert(new.subrange(14, 16) =~= mid.subrange(14, 16));
    assert(prefix_of(new) =~= prefix_of(mid));
    assert(prefix_of(base).len() == q);
    assert forall|j: int| 0 <= j <= n implies #[trigger] slot_of(new, j) == slot_of(mid, j) by {
        assert(new.subrange(at + 2 * j, at + 2 * j + 2) =~= mid.subrange(at + 2 * j, at + 2 * j + 2));
    }
    assert(suffix_of(new, i) =~= k.skip(q));
    assert(key_of(new, i) =~= k);
    assert forall|j: int| 0 <= j < n implies #[trigger] stayed(old, base, new, i, j, off + len) && end_of(
        new,
        if j < i { j } else { j + 1 },
    ) == end_of(mid, if j < i { j } else { j + 1 }) by {
        let j2 = if j < i { j } else { j + 1 };
        assert(kept(base, mid, i, j, off + len));
        assert(slot_of(new, j2) == slot_of(mid, j2));
        entry_stays(mid, new, j2, j2, off + len);
        assert(key_of(base, j) == key_of(old, j) && rest_of(base, j) == rest_of(old, j));
        assert(entry_ok(base, j));
        len_of_entry(base, j);
        len_of_entry(new, j2);
    }
    assert forall|a: int, b: int| 0 <= a < b <= n && a != i && b != i implies #[trigger] apart(new, a, b) by {
        let (ja, jb) = (if a < i { a } else { a - 1 }, if b < i { b } else { b - 1 });
        assert(stayed(old, base, new, i, ja, off + len) && stayed(old, base, new, i, jb, off + len));
        assert(apart(mid, a, b));
    }
}

/// An entry written into the room that `open_entry` made is in the page, and the page is whole.
proof fn written_in(old: Seq<u8>, base: Seq<u8>, mid: Seq<u8>, new: Seq<u8>, i: int, len: int, off: int, k: Seq<u8>)
    requires
        written(old, base, mid, new, i, len, off, k),
    ensures
        whole_page(new),
        slot_of(new, i) == off,
        added(old, new, i, k, rest_of(new, i)),
{
    let n = nslots_of(old);
    let q = prefix_len_of(base);
    written_at(old, base, mid, new, i, len, off, k);
    assert forall|j: int| 0 <= j < n + 1 implies #[trigger] entry_ok(new, j) by {
        if j != i {
            assert(stayed(old, base, new, i, if j < i { j } else { j - 1 }, off + len));
        }
    }
    assert forall|a: int, b: int| 0 <= a < b < n + 1 implies #[trigger] apart(new, a, b) by {
        if a != i {
            assert(stayed(old, base, new, i, if a < i { a } else { a - 1 }, off + len));
        }
        if b != i {
            assert(stayed(old, base, new, i, if b < i { b } else { b - 1 }, off + len));
        }
    }
    assert(prefix_of(old).len() == prefix_len_of(old));
    assert forall|j: int| 0 < j < n + 1 implies #[trigger] rises(new, j) by {
        let (ka, kb) = (key_of(new, j - 1), key_of(new, j));
        if j == i {
            assert(below(key_of(old, i - 1), k));
            assert(stayed(old, base, new, i, i - 1, off + len));
        } else if j - 1 == i {
            assert(below(k, key_of(old, i)));
            assert(stayed(old, base, new, i, i, off + len));
        } else {
            let j0 = if j < i { j } else { j - 1 };
            whole_keys_rise(old, j0 - 1, j0);
            assert(stayed(old, base, new, i, j0 - 1, off + len) && stayed(old, base, new, i, j0, off + len));
        }
        order_skips(ka, kb, q);
        assert(ka.skip(q) =~= suffix_of(new, j - 1) && kb.skip(q) =~= suffix_of(new, j));
    }
    assert forall|j: int| 0 <= j < i implies entry_len_of(new, slot_of(new, j)) == entry_len_of(
        base,
        #[trigger] slot_of(base, j),
    ) by {
        assert(stayed(old, base, new, i, j, off + len));
    }
    assert forall|j: int| i <= j < n implies entry_len_of(new, slot_of(new, j + 1)) == entry_len_of(
        base,
        #[trigger] slot_of(base, j),
    ) by {
        assert(stayed(old, base, new, i, j, off + len));
    }
    used_with_one_more(base, new, i, n);
    assert forall|j: int|
        #![trigger key_of(new, j)]
        #![trigger rest_of(new, j)]
        0 <= j < i implies key_of(new, j) == key_of(old, j) && rest_of(new, j) == rest_of(old, j) by {
        assert(stayed(old, base, new, i, j, off + len));
    }
    assert forall|j: int|
        #![trigger key_of(old, j)]
        #![trigger rest_of(old, j)]
        i <= j < n implies key_of(new, j + 1) == key_of(old, j) && rest_of(new, j + 1) == rest_of(old, j)
            && key_of(old, j) != key_of(new, i) by {
        assert(stayed(old, base, new, i, j, off + len));
        assert(below(k, key_of(old, j)));
        order_equal(k, key_of(old, j));
    }
    view_with_one_more(old, new, i, n);
}

/// What `insert_child` needs: an interior page, which may be without an entry, as a new root is; a key that a page of
/// this size takes; and `i` as the place of `k`, which is not in the page: what `search` gives as `Err(i)`.
pub open spec fn insert_child_pre(p: Seq<u8>, i: usize, k: Seq<u8>) -> bool {
    &&& whole_page(p) && !is_leaf_of(p)
    &&& k.len() <= max_key_of(p.len() as int)
    &&& place(p, k, i as int, false)
}

/// The contract of `insert_child`: `true` exactly if the entry and its slot fit.
pub open(super) spec fn insert_child_post(
    old: Seq<u8>,
    new: Seq<u8>,
    i: usize,
    k: Seq<u8>,
    c: super::ChildRef,
    r: bool,
) -> bool {
    &&& r == (free_space_of(old) >= 2 + k.len() + 12 + super::SLOT)
    &&& !r ==> new == old
    &&& r ==> valid_page(new) && added(old, new, i as int, k, rest_of(new, i as int)) && child_of(new, i as int) == c
}

/// The hint in `insert_child`: the entry that `put_child` writes into the room is the entry that was asked for.
pub proof fn child_goes_in(old: Seq<u8>, mid: Seq<u8>, i: usize, off: usize, k: Seq<u8>, c: super::ChildRef)
    requires
        insert_child_pre(old, i, k),
        opened(old, mid, i as int, (14 + k.len()) as int, off as int),
    ensures
        off + 14 + k.len() <= mid.len(),
        forall|new: Seq<u8>|
            #[trigger] child_entry_at(mid, new, off, k, c) ==> valid_page(new) && added(
                old,
                new,
                i as int,
                k,
                rest_of(new, i as int),
            ) && child_of(new, i as int) == c,
{
    assert(prefix_of(old) =~= Seq::<u8>::empty());
    assert(k.skip(0) =~= k);
    assert forall|new: Seq<u8>| #[trigger] child_entry_at(mid, new, off, k, c) implies valid_page(new) && added(
        old,
        new,
        i as int,
        k,
        rest_of(new, i as int),
    ) && child_of(new, i as int) == c by {
        written_in(old, old, mid, new, i as int, (14 + k.len()) as int, off as int, k);
    }
}

// `insert_child` as `add_child` uses it on a new root: an interior page without an entry has room for the empty
// key and then for any other. If its contract says less, Verus refuses this.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn a_new_root_takes_two_children(p: &mut [u8], low: &[u8], sep: &[u8], a: super::ChildRef, b: super::ChildRef)
    requires
        whole_page(old(p)@),
        !is_leaf_of(old(p)@),
        nslots_of(old(p)@) == 0,
        low.len() == 0,
        0 < sep.len() <= max_key_of(old(p)@.len() as int),
{
    proof {
        reveal(crate::tree::trusted::bytes_order);
    }
    let first = super::insert_child(p, 0, low, a);
    assert(first);
    assert(valid_page(p@) && key_of(p@, 0) == low@ && child_of(p@, 0) == a);
    assert(rest_of_header_stays(old(p)@, p@));
    proof {
        // what the first entry takes, and the child it holds
        assert(entry_ok(p@, 0) && prefix_of(p@).len() == 0 && key_of(p@, 0).len() == 0);
        assert(used_of(p@, 1) == 14) by {
            reveal_with_fuel(used_of, 2);
        }
        rest_is_value_or_child(p@, 0);
    }
    let second = super::insert_child(p, 1, sep, b);
    assert(second);
    assert(valid_page(p@) && nslots_of(p@) == 2);
    assert(key_of(p@, 0) == low@ && key_of(p@, 1) == sep@);
    proof {
        assert(entry_ok(p@, 0));
        rest_is_value_or_child(p@, 0);
    }
    let (c, d) = (super::child(p, 0), super::child(p, 1));
    assert(c == a && d == b);
}

// A parent that is full is split as it is: `insert_child` refused the entry and changed nothing.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_full_parent_stays_as_it_is(p: &mut [u8], i: usize, k: &[u8], c: super::ChildRef)
    requires
        insert_child_pre(old(p)@, i, k@),
{
    if !super::insert_child(p, i, k, c) {
        assert(p@ == old(p)@ && free_space_of(p@) < 2 + k.len() + 12 + super::SLOT);
    }
}

/// What `insert_leaf` needs: a valid leaf; the key and its place as `insert_child_pre` asks; and a value whose length
/// fits its two bytes.
pub open spec fn insert_leaf_pre(p: Seq<u8>, i: usize, k: Seq<u8>, v: Seq<u8>) -> bool {
    &&& valid_page(p) && is_leaf_of(p)
    &&& k.len() <= max_key_of(p.len() as int)
    &&& v.len() <= u16::MAX
    &&& place(p, k, i as int, false)
}

/// The contract of `insert_leaf`. The last line: what fits with the prefix the page has is not refused.
pub open(super) spec fn insert_leaf_post(
    old: Seq<u8>,
    new: Seq<u8>,
    i: usize,
    k: Seq<u8>,
    v: Seq<u8>,
    r: bool,
) -> bool {
    &&& !r ==> new == old
    &&& r ==> valid_page(new) && added(old, new, i as int, k, v)
    &&& begins(k, prefix_of(old)) && free_space_of(old) >= 4 + k.len() - prefix_len_of(old) + v.len()
        + super::SLOT ==> r
}

/// The hint in `insert_leaf`, before each `open_entry`, which gets the page `base`: an entry written into its room
/// is the entry that was asked for.
pub proof fn leaf_goes_in(old: Seq<u8>, base: Seq<u8>, i: usize, k: Seq<u8>, v: Seq<u8>)
    requires
        insert_leaf_pre(old, i, k, v),
        rebuilt_from(old, base),
    ensures
        prefix_len_of(base) == prefix_of(base).len(),
        nslots_of(base) == nslots_of(old),
        begins(k, prefix_of(base)) ==> forall|mid: Seq<u8>, new: Seq<u8>, off: usize, len: int, ks: Seq<u8>|
            #![trigger opened(base, mid, i as int, len, off as int), leaf_entry_at(mid, new, off, ks, v)]
            opened(base, mid, i as int, len, off as int) && leaf_entry_at(mid, new, off, ks, v) && len == 4 + k.len()
                - prefix_len_of(base) + v.len() && ks == k.skip(prefix_len_of(base)) ==> valid_page(new) && added(
                old,
                new,
                i as int,
                k,
                v,
            ),
{
    let q = prefix_len_of(base);
    assert(entries_ok(base, nslots_of(base)));
    if begins(k, prefix_of(base)) {
        assert forall|mid: Seq<u8>, new: Seq<u8>, off: usize, len: int, ks: Seq<u8>|
            #![trigger opened(base, mid, i as int, len, off as int), leaf_entry_at(mid, new, off, ks, v)]
            opened(base, mid, i as int, len, off as int) && leaf_entry_at(mid, new, off, ks, v) && len == 4
                + k.len() - q + v.len() && ks == k.skip(q) implies valid_page(new) && added(
            old,
            new,
            i as int,
            k,
            v,
        ) by {
            written_in(old, base, mid, new, i as int, len, off as int, k);
            assert(rest_of(new, i as int) =~= v);
        }
    }
}

// `insert_leaf` as `put_in` and `delta::apply` use it, at the place that `search` gives. If its contract says less, or
// asks for more than a valid page, a search and the two lengths give, Verus refuses this.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn a_leaf_takes_a_key_at_its_place(p: &mut [u8], k: &[u8], v: &[u8])
    requires
        valid_page(old(p)@),
        is_leaf_of(old(p)@),
        k.len() <= max_key_of(old(p)@.len() as int),
        v.len() <= u16::MAX,
{
    if let Err(i) = super::search(p, k) {
        let n = super::nslots(p);
        if super::insert_leaf(p, i, k, v) {
            assert(valid_page(p@) && p@.len() == old(p)@.len() && is_leaf_of(p@));
            assert(rest_of_header_stays(old(p)@, p@));
            assert(nslots_of(p@) == n + 1);
            assert(key_of(p@, i as int) == k@ && rest_of(p@, i as int) == v@);
            assert(view_of(p@) == view_of(old(p)@).insert(k@, v@));
            assert(i > 0 ==> key_of(p@, i - 1) == key_of(old(p)@, i - 1));
            assert(i < n ==> key_of(p@, i + 1) == key_of(old(p)@, i as int) && rest_of(p@, i + 1) == rest_of(
                old(p)@,
                i as int,
            ));
            let got = super::value(p, i);
            proof {
                rest_is_value_or_child(p@, i as int);
            }
            assert(got@ == v@);
        } else {
            assert(p@ == old(p)@);
            assert(!(begins(k@, prefix_of(p@)) && free_space_of(p@) >= 6 + k.len() - prefix_len_of(p@) + v.len()));
        }
    }
}

/// The two entries have different keys.
proof fn keys_differ(p: Seq<u8>, i: int, j: int)
    requires
        entries_ok(p, nslots_of(p)),
        0 <= i < nslots_of(p),
        0 <= j < nslots_of(p),
        i != j,
    ensures
        key_of(p, i) != key_of(p, j),
{
    let (a, b) = (suffix_of(p, i), suffix_of(p, j));
    if i < j {
        keys_rise(p, i, j);
    } else {
        keys_rise(p, j, i);
    }
    order_equal(a, b);
    let n = prefix_of(p).len() as int;
    assert(key_of(p, i).skip(n) =~= a && key_of(p, j).skip(n) =~= b);
}

/// The map of the first `n` entries does not have the key of a later one.
proof fn view_lacks(p: Seq<u8>, n: int, i: int)
    requires
        entries_ok(p, nslots_of(p)),
        0 <= n <= i < nslots_of(p),
    ensures
        !view_to(p, n).contains_key(key_of(p, i)),
    decreases n,
{
    if n > 0 {
        view_lacks(p, n - 1, i);
        keys_differ(p, n - 1, i);
    }
}

/// Entry `a` of `old` is entry `b` of `new`, if it starts at the same place and its bytes did not change.
proof fn stays(old: Seq<u8>, new: Seq<u8>, a: int, b: int)
    requires
        entry_ok(old, a),
        0 <= slot_of(old, a) == slot_of(new, b),
        new.len() == old.len(),
        is_leaf_of(new) == is_leaf_of(old),
        prefix_len_of(new) == prefix_len_of(old),
        prefix_of(new) == prefix_of(old),
        forall|x: int| slot_of(old, a) <= x < end_of(old, a) ==> new[x] == old[x],
    ensures
        entry_ok(new, b) <==> heap_of(new) <= slot_of(new, b),
        end_of(new, b) == end_of(old, a),
        suffix_of(new, b) == suffix_of(old, a),
        key_of(new, b) == key_of(old, a),
        rest_of(new, b) == rest_of(old, a),
{
    let off = slot_of(old, a);
    assert(new.subrange(off, off + 2) =~= old.subrange(off, off + 2));
    if is_leaf_of(old) {
        assert(new.subrange(off + 2, off + 4) =~= old.subrange(off + 2, off + 4));
    }
    assert(suffix_of(new, b) =~= suffix_of(old, a));
    assert(rest_of(new, b) =~= rest_of(old, a));
}

/// The numbers of a header whose bytes did not change are the same. Also a hint in `remove`,
/// after the slots moved.
pub(super) proof fn header_stays(old: Seq<u8>, new: Seq<u8>)
    requires
        new.len() == old.len(),
        old.len() >= super::HDR,
        forall|x: int| 0 <= x < super::HDR ==> new[x] == old[x],
    ensures
        nslots_of(new) == nslots_of(old) && heap_of(new) == heap_of(old) && holes_of(new) == holes_of(old),
{
    assert forall|j: int| 0 <= j && j + 2 <= super::HDR implies #[trigger] u16_in(new, j) == u16_in(old, j) by {
        assert(new.subrange(j, j + 2) =~= old.subrange(j, j + 2));
    }
}

/// What `set_value` needs: a leaf, and an entry `i` in it. The last part follows from the others; with it here, the
/// body needs no hint.
pub open(super) spec fn set_value_pre(p: Seq<u8>, i: usize) -> bool {
    valid_page(p) && is_leaf_of(p) && i < nslots_of(p) && entry_ok(p, i as int)
}

/// The contract of `set_value`: `true` exactly if `v` is as long as the value that is there. `false`: no byte changed.
pub open(super) spec fn set_value_post(old: Seq<u8>, new: Seq<u8>, i: usize, v: Seq<u8>, r: bool) -> bool {
    let at = value_at_of(old, i as int);
    &&& r == (v.len() == value_of(old, i as int).len())
    &&& !r ==> new == old
    &&& r ==> {
        &&& valid_page(new)
        &&& new.len() == old.len()
        &&& forall|x: int| 0 <= x < old.len() && !(at <= x < at + v.len()) ==> new[x] == old[x]
        &&& nslots_of(new) == nslots_of(old)
        &&& forall|j: int|
            #![trigger key_of(new, j)]
            #![trigger rest_of(new, j)]
            0 <= j < nslots_of(old) ==> key_of(new, j) == key_of(old, j) && rest_of(new, j) == (if j == i {
                v
            } else {
                rest_of(old, j)
            })
        &&& view_of(new) == view_of(old).insert(key_of(old, i as int), v)
    }
}

/// Entry `j` of `new` is that of `old`, but for the value of entry `i`, which is `v`.
spec fn entry_with(old: Seq<u8>, new: Seq<u8>, i: int, v: Seq<u8>, j: int) -> bool {
    &&& slot_of(new, j) == slot_of(old, j) && end_of(new, j) == end_of(old, j)
    &&& u16_in(new, slot_of(new, j)) == u16_in(old, slot_of(old, j))
    &&& suffix_of(new, j) == suffix_of(old, j) && key_of(new, j) == key_of(old, j)
    &&& rest_of(new, j) == if j == i { v } else { rest_of(old, j) }
}

/// A value of the same length leaves `used_of` as it was.
proof fn used_with_value(old: Seq<u8>, new: Seq<u8>, i: int, v: Seq<u8>, n: int)
    requires
        forall|j: int| 0 <= j < n ==> #[trigger] entry_with(old, new, i, v, j),
    ensures
        used_of(new, n) == used_of(old, n),
    decreases n,
{
    if n > 0 {
        used_with_value(old, new, i, v, n - 1);
        assert(entry_with(old, new, i, v, n - 1));
    }
}

/// The map of the first `n` entries gets `v` at the key of entry `i`, once that is one of them.
proof fn view_with(old: Seq<u8>, new: Seq<u8>, i: int, v: Seq<u8>, n: int)
    requires
        entries_ok(old, nslots_of(old)),
        0 <= i < nslots_of(old),
        0 <= n <= nslots_of(old),
        forall|j: int| 0 <= j < n ==> #[trigger] entry_with(old, new, i, v, j),
    ensures
        n <= i ==> view_to(new, n) == view_to(old, n),
        n > i ==> view_to(new, n) == view_to(old, n).insert(key_of(old, i), v),
    decreases n,
{
    if n > 0 {
        view_with(old, new, i, v, n - 1);
        assert(entry_with(old, new, i, v, n - 1));
        if n - 1 > i {
            keys_differ(old, i, n - 1);
        }
        if n > i {
            assert(view_to(new, n) =~= view_to(old, n).insert(key_of(old, i), v));
        }
    }
}

/// The hint in `set_value`.
pub(super) proof fn value_set(old: Seq<u8>, new: Seq<u8>, i: usize, v: Seq<u8>)
    requires
        set_value_pre(old, i),
        v.len() == value_of(old, i as int).len(),
        new.len() == old.len(),
        ({
            let at = value_at_of(old, i as int);
            &&& new.subrange(at, at + v.len()) == v
            &&& forall|x: int| 0 <= x < old.len() && !(at <= x < at + v.len()) ==> new[x] == old[x]
        }),
    ensures
        set_value_post(old, new, i, v, true),
{
    let at = value_at_of(old, i as int);
    let n = nslots_of(old);
    header_stays(old, new);
    assert(prefix_of(new) =~= prefix_of(old));
    assert forall|j: int| 0 <= j < n implies slot_of(new, j) == #[trigger] slot_of(old, j) by {
        let s = slots_at_of(old) + super::SLOT * j;
        assert(new.subrange(s, s + 2) =~= old.subrange(s, s + 2));
    }
    assert forall|j: int| 0 <= j < n implies #[trigger] entry_with(old, new, i as int, v, j) by {
        assert(entry_ok(old, j) && slot_of(new, j) == slot_of(old, j));
        if j == i {
            let off = slot_of(old, j);
            assert(new.subrange(off, off + 2) =~= old.subrange(off, off + 2));
            assert(new.subrange(off + 2, off + 4) =~= old.subrange(off + 2, off + 4));
            assert(suffix_of(new, j) =~= suffix_of(old, j));
        } else {
            assert(if j < i { apart(old, j, i as int) } else { apart(old, i as int, j) });
            stays(old, new, j, j);
        }
    }
    assert forall|j: int| 0 <= j < n implies #[trigger] entry_ok(new, j) by {
        assert(entry_with(old, new, i as int, v, j) && entry_ok(old, j));
    }
    assert forall|j: int, k: int| 0 <= j < k < n implies #[trigger] apart(new, j, k) by {
        assert(entry_with(old, new, i as int, v, j) && entry_with(old, new, i as int, v, k) && apart(old, j, k));
    }
    assert forall|j: int| 0 < j < n implies #[trigger] rises(new, j) by {
        assert(entry_with(old, new, i as int, v, j - 1) && entry_with(old, new, i as int, v, j) && rises(old, j));
    }
    assert forall|j: int|
        #![trigger key_of(new, j)]
        #![trigger rest_of(new, j)]
        0 <= j < n implies key_of(new, j) == key_of(old, j) && rest_of(new, j) == (if j == i {
        v
    } else {
        rest_of(old, j)
    }) by {
        assert(entry_with(old, new, i as int, v, j));
    }
    used_with_value(old, new, i as int, v, n);
    view_with(old, new, i as int, v, n);
}

/// What `remove` needs: a page, and an entry `i` in it.
pub open(super) spec fn remove_pre(p: Seq<u8>, i: usize) -> bool {
    valid_page(p) && i < nslots_of(p)
}

/// An entry takes no more bytes than all entries do.
proof fn used_has(p: Seq<u8>, n: int, i: int)
    requires
        0 <= i < n,
    ensures
        entry_len_of(p, slot_of(p, i)) <= used_of(p, n),
    decreases n,
{
    used_is_not_negative(p, n - 1);
    if i < n - 1 {
        used_has(p, n - 1, i);
    }
}

/// `used_of` is never negative.
proof fn used_is_not_negative(p: Seq<u8>, n: int)
    ensures
        used_of(p, n) >= 0,
    decreases n,
{
    if n > 0 {
        used_is_not_negative(p, n - 1);
    }
}

/// The hint at the top of `remove`.
pub(super) proof fn removing(p: Seq<u8>, i: usize)
    requires
        remove_pre(p, i),
    ensures
        entry_ok(p, i as int),
        entry_len_of(p, slot_of(p, i as int)) <= used_of(p, nslots_of(p)),
        nslots_of(p) == 1 ==> view_of(p).remove(key_of(p, 0)) == Map::<Seq<u8>, Seq<u8>>::empty(),
{
    used_has(p, nslots_of(p), i as int);
    if nslots_of(p) == 1 {
        reveal_with_fuel(view_to, 2);
        assert(view_of(p).remove(key_of(p, 0)) =~= Map::<Seq<u8>, Seq<u8>>::empty());
    }
}

/// The index in the old page of what is entry `j` after entry `i` went.
pub open spec fn from_of(i: int, j: int) -> int {
    if j < i { j } else { j + 1 }
}

/// `new` has the entries of `old` but entry `i`: those before it at the same index, those after it one lower.
pub open spec fn without_entry(old: Seq<u8>, new: Seq<u8>, i: int) -> bool {
    &&& nslots_of(new) == nslots_of(old) - 1
    &&& forall|j: int|
        #![trigger key_of(new, j)]
        #![trigger rest_of(new, j)]
        0 <= j < nslots_of(new) ==> key_of(new, j) == key_of(old, from_of(i, j)) && rest_of(new, j) == rest_of(
            old,
            from_of(i, j),
        )
}

/// The contract of `remove`. An interior page that lost its last entry is not valid, as after `clear`.
pub open(super) spec fn remove_post(old: Seq<u8>, new: Seq<u8>, i: usize) -> bool {
    let n = nslots_of(old);
    &&& whole_page(new)
    &&& is_leaf_of(old) || n > 1 ==> valid_page(new)
    &&& new.len() == old.len() && kind_of(new) == kind_of(old) && level_of(new) == level_of(old)
    &&& rest_of_header_stays(old, new)
    &&& prefix_len_of(new) == (if n == 1 { 0 } else { prefix_len_of(old) })
    &&& free_space_of(new) == (if n == 1 { new.len() - super::HDR } else {
        free_space_of(old) + super::SLOT + entry_len_of(old, slot_of(old, i as int))
    })
    &&& without_entry(old, new, i as int)
    &&& view_of(new) == view_of(old).remove(key_of(old, i as int))
}

/// What `remove` leaves of a page with more than one entry.
pub open(super) spec fn took_out(old: Seq<u8>, new: Seq<u8>, i: usize) -> bool {
    let (n, off) = (nslots_of(old), slot_of(old, i as int));
    let len = entry_len_of(old, off);
    let (here, end) = (slots_at_of(old) + super::SLOT * i, slots_at_of(old) + super::SLOT * n);
    &&& new.len() == old.len()
    &&& forall|x: int| super::HDR <= x < old.len() && !(here <= x < end) ==> new[x] == old[x]
    &&& rest_of_header_stays(old, new)
    &&& prefix_len_of(new) == prefix_len_of(old)
    &&& nslots_of(new) == n - 1
    &&& forall|x: int| here <= x < end - super::SLOT ==> new[x] == old[x + super::SLOT]
    &&& if off == heap_of(old) {
        heap_of(new) == off + len && holes_of(new) == holes_of(old)
    } else {
        heap_of(new) == heap_of(old) && holes_of(new) == holes_of(old) + len
    }
}

/// Entry `j` of `new` is the entry of `old` that `from_of` names, at the same place.
spec fn entry_kept(old: Seq<u8>, new: Seq<u8>, i: int, j: int) -> bool {
    let from = from_of(i, j);
    &&& slot_of(new, j) == slot_of(old, from) && end_of(new, j) == end_of(old, from)
    &&& entry_ok(new, j)
    &&& suffix_of(new, j) == suffix_of(old, from) && key_of(new, j) == key_of(old, from)
    &&& rest_of(new, j) == rest_of(old, from)
}

/// Without entry `i`, `used_of` is less by the length of that entry.
proof fn used_without(old: Seq<u8>, new: Seq<u8>, i: int, n: int)
    requires
        0 <= i,
        0 <= n,
        forall|j: int| 0 <= j < n ==> #[trigger] entry_kept(old, new, i, j),
    ensures
        n <= i ==> used_of(new, n) == used_of(old, n),
        n >= i ==> used_of(new, n) == used_of(old, n + 1) - entry_len_of(old, slot_of(old, i)),
    decreases n,
{
    if n > 0 {
        used_without(old, new, i, n - 1);
        assert(entry_kept(old, new, i, n - 1));
        assert(used_of(new, n) == used_of(new, n - 1) + entry_len_of(new, slot_of(new, n - 1)));
    }
    assert(used_of(old, n + 1) == used_of(old, n) + entry_len_of(old, slot_of(old, n)));
}

/// Without entry `i`, the map is without its key.
proof fn view_without(old: Seq<u8>, new: Seq<u8>, i: int, n: int)
    requires
        entries_ok(old, nslots_of(old)),
        0 <= i < nslots_of(old),
        0 <= n < nslots_of(old),
        forall|j: int| 0 <= j < n ==> #[trigger] entry_kept(old, new, i, j),
    ensures
        n <= i ==> view_to(new, n) == view_to(old, n),
        n >= i ==> view_to(new, n) == view_to(old, n + 1).remove(key_of(old, i)),
    decreases n,
{
    if n > 0 {
        view_without(old, new, i, n - 1);
        assert(entry_kept(old, new, i, n - 1));
    }
    if n == i {
        view_lacks(old, n, i);
    } else if n > i {
        keys_differ(old, i, n);
    }
    if n >= i {
        assert(view_to(new, n) =~= view_to(old, n + 1).remove(key_of(old, i)));
    }
}

/// The hint at the end of `remove`.
pub(super) proof fn removed(old: Seq<u8>, new: Seq<u8>, i: usize)
    requires
        remove_pre(old, i),
        nslots_of(old) > 1,
        took_out(old, new, i),
    ensures
        remove_post(old, new, i),
{
    let (n, k) = (nslots_of(old), i as int);
    assert(entry_ok(old, k));
    assert(prefix_of(new) =~= prefix_of(old));
    assert forall|j: int| 0 <= j < n - 1 implies #[trigger] entry_kept(old, new, k, j) by {
        let from = from_of(k, j);
        let (s, t) = (slots_at_of(old) + super::SLOT * j, slots_at_of(old) + super::SLOT * from);
        assert(new.subrange(s, s + 2) =~= old.subrange(t, t + 2));
        assert(entry_ok(old, from));
        // it starts at or above the end of the entry that went, if that was the lowest
        assert(if from < k { apart(old, from, k) } else { apart(old, k, from) });
        stays(old, new, from, j);
    }
    assert forall|j: int| 0 <= j < n - 1 implies #[trigger] entry_ok(new, j) by {
        assert(entry_kept(old, new, k, j));
    }
    assert forall|a: int, b: int| 0 <= a < b < n - 1 implies #[trigger] apart(new, a, b) by {
        assert(entry_kept(old, new, k, a) && entry_kept(old, new, k, b));
        assert(apart(old, from_of(k, a), from_of(k, b)));
    }
    assert forall|j: int| 0 < j < n - 1 implies #[trigger] rises(new, j) by {
        assert(entry_kept(old, new, k, j - 1) && entry_kept(old, new, k, j));
        keys_rise(old, from_of(k, j - 1), from_of(k, j));
    }
    assert forall|j: int|
        #![trigger key_of(new, j)]
        #![trigger rest_of(new, j)]
        0 <= j < n - 1 implies key_of(new, j) == key_of(old, from_of(k, j)) && rest_of(new, j) == rest_of(
        old,
        from_of(k, j),
    ) by {
        assert(entry_kept(old, new, k, j));
    }
    used_has(old, n, k);
    used_without(old, new, k, n - 1);
    view_without(old, new, k, n - 1);
}

// `put_in` and `delta::apply` first try `set_value`, and take the entry out if it gives `false`. A valid leaf and an
// index in it is all they have. If one of the two loses its contract, asks for more or says less, Verus refuses this
// or `remove_takes_any_page`.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn set_value_and_remove_keep_their_contracts(p: &mut [u8], i: usize, v: &[u8])
    requires
        valid_page(old(p)@),
        is_leaf_of(old(p)@),
        i < nslots_of(old(p)@),
{
    let ghost k = key_of(p@, i as int);
    let ghost at = value_at_of(p@, i as int);
    assert(entry_ok(p@, i as int));
    let same_length = super::value(p, i).len() == v.len();
    if super::set_value(p, i, v) {
        assert(same_length);
        assert(valid_page(p@) && nslots_of(p@) == nslots_of(old(p)@));
        assert(view_of(p@) == view_of(old(p)@).insert(k, v@));
        assert(key_of(p@, i as int) == k && rest_of(p@, i as int) == v@);
        assert(i > 0 ==> key_of(p@, 0) == key_of(old(p)@, 0) && rest_of(p@, 0) == rest_of(old(p)@, 0));
        assert(p@.len() == old(p)@.len());
        assert(forall|x: int| 0 <= x < at ==> p@[x] == old(p)@[x]);
        assert(forall|x: int| at + v.len() <= x < p@.len() ==> p@[x] == old(p)@[x]);
    } else {
        assert(!same_length);
        assert(p@ == old(p)@);
        super::remove(p, i);
        assert(valid_page(p@) && view_of(p@) == view_of(old(p)@).remove(k));
    }
}

// The callers in the tree also take entries out of an interior page. `unlink` and `add_child` may take its last one.
#[expect(dead_code, reason = "only Verus reads it")]
fn remove_takes_any_page(p: &mut [u8], i: usize)
    requires
        valid_page(old(p)@),
        i < nslots_of(old(p)@),
    ensures
        whole_page(final(p)@),
        is_leaf_of(old(p)@) || nslots_of(old(p)@) > 1 ==> valid_page(final(p)@),
        final(p)@.len() == old(p)@.len(),
        kind_of(final(p)@) == kind_of(old(p)@) && level_of(final(p)@) == level_of(old(p)@),
        rest_of_header_stays(old(p)@, final(p)@),
        nslots_of(old(p)@) > 1 ==> prefix_len_of(final(p)@) == prefix_len_of(old(p)@),
        nslots_of(old(p)@) == 1 ==> prefix_len_of(final(p)@) == 0,
        nslots_of(old(p)@) == 1 ==> free_space_of(final(p)@) == old(p)@.len() - super::HDR,
        nslots_of(old(p)@) > 1 ==> free_space_of(final(p)@) == free_space_of(old(p)@) + super::SLOT + entry_len_of(
            old(p)@,
            slot_of(old(p)@, i as int),
        ),
        without_entry(old(p)@, final(p)@, i as int),
        view_of(final(p)@) == view_of(old(p)@).remove(key_of(old(p)@, i as int)),
{
    super::remove(p, i);
}

/// The contract of `tidy`: the page is whole and has no holes, and each entry keeps its index, its key and the bytes
/// after it.
pub open(super) spec fn tidy_post(old: Seq<u8>, new: Seq<u8>) -> bool {
    &&& whole_page(new) && holes_of(new) == 0
    &&& new.len() == old.len() && kind_of(new) == kind_of(old) && level_of(new) == level_of(old)
    &&& rest_of_header_stays(old, new)
    &&& same_entries(old, new)
    &&& view_of(new) == view_of(old)
}

/// The hint in `tidy`: the page has room for itself with the prefix that `best_prefix` gives. With two entries or
/// more that prefix is no shorter than the old one, so no entry grows; one entry grows by what the prefix loses.
pub(super) proof fn tidy_fits(p: Seq<u8>)
    requires
        whole_page(p),
    ensures
        forall|q: usize| #[trigger] best_prefix_post(p, None, q) && nslots_of(p) > 0 ==> rebuild_pre(p, q),
{
    let (n, old) = (nslots_of(p), prefix_len_of(p));
    assert forall|q: usize| #[trigger] best_prefix_post(p, None, q) && n > 0 implies rebuild_pre(p, q) by {
        packed_sum(p, n, q as int);
        assert(q + n * (old - q) <= old) by (nonlinear_arith)
            requires
                n == 1 || n >= 2 && q >= old,
        ;
    }
}

/// The first `b` entries take at least what the first `a` of them take, and that is not below zero.
proof fn used_rises(p: Seq<u8>, a: int, b: int)
    requires
        0 <= a <= b,
    ensures
        0 <= used_of(p, a) <= used_of(p, b),
    decreases b,
{
    if a < b {
        used_rises(p, a, b - 1);
    } else if b > 0 {
        used_rises(p, a - 1, b - 1);
    }
}

/// The first `m` entries of `r`, which are as long as those of `l` from `at` on, take what those take.
proof fn used_moved(l: Seq<u8>, r: Seq<u8>, at: int, m: int)
    requires
        0 <= at,
        0 <= m,
        forall|j: int|
            0 <= j < m ==> entry_len_of(r, #[trigger] slot_of(r, j)) == entry_len_of(l, slot_of(l, at + j)),
    ensures
        used_of(r, m) == used_of(l, at + m) - used_of(l, at),
    decreases m,
{
    if m > 0 {
        used_moved(l, r, at, m - 1);
        assert(entry_len_of(r, slot_of(r, m - 1)) == entry_len_of(l, slot_of(l, at + m - 1)));
    }
}

/// The map of the first `at + m` entries of `l` is that of the first `at` and that of the first `m` of `r`, which
/// are those of `l` from `at` on.
proof fn view_joins(l: Seq<u8>, r: Seq<u8>, at: int, m: int)
    requires
        0 <= at,
        0 <= m,
        forall|j: int|
            #![trigger key_of(r, j)]
            #![trigger rest_of(r, j)]
            0 <= j < m ==> key_of(r, j) == key_of(l, at + j) && rest_of(r, j) == rest_of(l, at + j),
    ensures
        view_to(l, at + m) == view_to(l, at).union_prefer_right(view_to(r, m)),
    decreases m,
{
    if m > 0 {
        view_joins(l, r, at, m - 1);
        assert(key_of(r, m - 1) == key_of(l, at + m - 1) && rest_of(r, m - 1) == rest_of(l, at + m - 1));
        assert(view_to(l, at + m) =~= view_to(l, at).union_prefer_right(view_to(r, m)));
    } else {
        assert(view_to(l, at) =~= view_to(l, at).union_prefer_right(view_to(r, 0)));
    }
}

/// A key of the map is the key of an entry.
proof fn view_keys(p: Seq<u8>, n: int, k: Seq<u8>) -> (j: int)
    requires
        view_to(p, n).dom().contains(k),
    ensures
        0 <= j < n && key_of(p, j) == k,
    decreases n,
{
    if n <= 0 {
        0
    } else if key_of(p, n - 1) == k {
        n - 1
    } else {
        view_keys(p, n - 1, k)
    }
}

/// What `split` needs: a whole page, an index up to the number of its entries, and a page of the same size and kind
/// that is empty as `init` and `clear` leave one.
pub open(super) spec fn split_pre(l: Seq<u8>, r: Seq<u8>, at: usize) -> bool {
    &&& whole_page(l) && at <= nslots_of(l)
    &&& header_ok(r) && r.len() == l.len() && kind_of(r) == kind_of(l)
    &&& nslots_of(r) == 0 && prefix_len_of(r) == 0 && heap_of(r) == r.len() && holes_of(r) == 0
}

/// The contract of `split`, where `l0` and `r0` are the pages before. Both pages are whole, and valid but for an
/// interior page that got no entry. The left one keeps its first `at` entries and the right one has the others, in
/// their order. Every key of the left is below every key of the right, and the two maps together are the old map.
pub open(super) spec fn split_post(l0: Seq<u8>, r0: Seq<u8>, l: Seq<u8>, r: Seq<u8>, at: usize) -> bool {
    let n = nslots_of(l0);
    &&& whole_page(l) && whole_page(r)
    &&& is_leaf_of(l0) || at > 0 ==> valid_page(l)
    &&& is_leaf_of(l0) || at < n ==> valid_page(r)
    &&& l.len() == l0.len() && kind_of(l) == kind_of(l0) && level_of(l) == level_of(l0)
    &&& r.len() == r0.len() && kind_of(r) == kind_of(r0) && level_of(r) == level_of(r0)
    &&& rest_of_header_stays(l0, l) && rest_of_header_stays(r0, r)
    &&& nslots_of(l) == at && nslots_of(r) == n - at
    &&& forall|j: int|
        #![trigger key_of(l, j)]
        #![trigger rest_of(l, j)]
        0 <= j < at ==> key_of(l, j) == key_of(l0, j) && rest_of(l, j) == rest_of(l0, j)
    &&& forall|j: int|
        #![trigger key_of(r, j)]
        #![trigger rest_of(r, j)]
        0 <= j < n - at ==> key_of(r, j) == key_of(l0, at + j) && rest_of(r, j) == rest_of(l0, at + j)
    &&& forall|a: Seq<u8>, b: Seq<u8>|
        #![trigger view_of(l).dom().contains(a), view_of(r).dom().contains(b)]
        view_of(l).dom().contains(a) && view_of(r).dom().contains(b) ==> below(a, b)
    &&& view_of(l).union_prefer_right(view_of(r)) == view_of(l0)
}

/// What holds in the loop of `split`, where `l0` and `r0` are the pages before: the left page is as it was, and the
/// right one is whole and holds the entries `at..i` of the left one, which take `moved` bytes.
pub open(super) spec fn moving(
    l0: Seq<u8>,
    l: Seq<u8>,
    r0: Seq<u8>,
    r: Seq<u8>,
    at: usize,
    n: usize,
    moved: usize,
    i: usize,
) -> bool {
    &&& l == l0 && split_pre(l, r0, at) && n == nslots_of(l) && at <= i <= n
    &&& whole_page(r) && r.len() == r0.len() && kind_of(r) == kind_of(r0) && level_of(r) == level_of(r0)
    &&& rest_of_header_stays(r0, r)
    &&& prefix_len_of(r) == prefix_len_of(l) && prefix_of(r) == prefix_of(l)
    &&& nslots_of(r) == i - at
    &&& moved == used_of(l, i as int) - used_of(l, at as int)
    &&& holes_of(l) + moved <= l.len() - heap_of(l)
    &&& forall|j: int|
        #![trigger key_of(r, j)]
        #![trigger rest_of(r, j)]
        0 <= j < i - at ==> key_of(r, j) == key_of(l, at + j) && rest_of(r, j) == rest_of(l, at + j)
}

/// The hint in `split` before its loop: with the prefix of the left page, the right one is still an empty page.
pub(super) proof fn split_begins(l: Seq<u8>, r0: Seq<u8>, r: Seq<u8>, at: usize)
    requires
        split_pre(l, r0, at),
        r.len() == r0.len(),
        r[super::field::PREFIX_LEN as int] == prefix_len_of(l),
        r.subrange(super::HDR as int, slots_at_of(l)) == prefix_of(l),
        forall|x: int|
            0 <= x < r.len() && x != super::field::PREFIX_LEN && !(super::HDR <= x < slots_at_of(l)) ==> r[x] == r0[x],
    ensures
        moving(l, l, r0, r, at, nslots_of(l) as usize, 0, at),
{
    assert(r.subrange(10, 12) =~= r0.subrange(10, 12));
    assert(r.subrange(12, 14) =~= r0.subrange(12, 14));
    assert(r.subrange(14, 16) =~= r0.subrange(14, 16));
    assert(prefix_of(r) =~= prefix_of(l));
}

/// The hint in the loop of `split`: entry `i` of the left page can be read, the right page has room for it, and with
/// its bytes in that room the loop may go on.
pub(super) proof fn moves_one(l: Seq<u8>, r0: Seq<u8>, r: Seq<u8>, at: usize, n: usize, moved: usize, i: usize)
    requires
        moving(l, l, r0, r, at, n, moved, i),
        i < n,
    ensures
        entry_ok(l, i as int),
        0 <= slot_of(l, i as int),
        slots_at_of(l) + super::SLOT * i + 2 <= l.len(),
        free_space_of(r) >= entry_len_of(l, slot_of(l, i as int)) + super::SLOT,
        forall|mid: Seq<u8>, new: Seq<u8>, j: int, len: int, to: int, moved2: usize, i2: usize|
            #![trigger opened(r, mid, j, len, to), moving(l, l, r0, new, at, n, moved2, i2)]
            {
                let off = slot_of(l, i as int);
                &&& opened(r, mid, j, len, to) && j == i - at && len == entry_len_of(l, off)
                &&& new == mid.subrange(0, to) + l.subrange(off, off + len) + mid.subrange(to + len, mid.len() as int)
                &&& moved2 == moved + len && i2 == i + 1
            } ==> moving(l, l, r0, new, at, n, moved2, i2),
{
    let (ii, a) = (i as int, at as int);
    let (off, q) = (slot_of(l, ii), prefix_len_of(l));
    let hdr = if is_leaf_of(l) { 4int } else { 2int };
    let k = key_of(l, ii);
    assert(entry_ok(l, ii));
    assert(prefix_of(l).len() == q);
    assert forall|j: int| 0 <= j < i - at implies entry_len_of(r, #[trigger] slot_of(r, j)) == entry_len_of(
        l,
        slot_of(l, a + j),
    ) by {
        assert(key_of(r, j) == key_of(l, a + j) && rest_of(r, j) == rest_of(l, a + j));
        assert(entry_ok(r, j) && entry_ok(l, a + j));
        len_of_entry(r, j);
        len_of_entry(l, a + j);
    }
    used_moved(l, r, a, i - at);
    used_rises(l, a, ii);
    used_rises(l, ii + 1, n as int);
    assert forall|j: int| 0 <= j < i - at implies below(#[trigger] key_of(r, j), k) by {
        assert(key_of(r, j) == key_of(l, a + j));
        whole_keys_rise(l, a + j, ii);
    }
    assert forall|mid: Seq<u8>, new: Seq<u8>, j: int, len: int, to: int, moved2: usize, i2: usize|
        #![trigger opened(r, mid, j, len, to), moving(l, l, r0, new, at, n, moved2, i2)]
        {
            &&& opened(r, mid, j, len, to) && j == i - at && len == entry_len_of(l, off)
            &&& new == mid.subrange(0, to) + l.subrange(off, off + len) + mid.subrange(to + len, mid.len() as int)
            &&& moved2 == moved + len && i2 == i + 1
        } implies moving(l, l, r0, new, at, n, moved2, i2) by {
        assert(new.subrange(to, to + 2) =~= l.subrange(off, off + 2));
        if is_leaf_of(l) {
            assert(new.subrange(to + 2, to + 4) =~= l.subrange(off + 2, off + 4));
        }
        assert(new.subrange(to + hdr, to + hdr + k.len() - q) =~= k.skip(q));
        assert(written(r, r, mid, new, j, len, to, k));
        written_at(r, r, mid, new, j, len, to, k);
        written_in(r, r, mid, new, j, len, to, k);
        assert(rest_of(new, j) =~= rest_of(l, ii));
        assert(prefix_of(new) =~= prefix_of(mid));
    }
}

/// The hint in `split` after its loop, where `l` is the left page with its new count and holes: both pages are whole,
/// and when `tidy` has written them again, they are what `split` promises.
pub(super) proof fn halves(l0: Seq<u8>, r0: Seq<u8>, l: Seq<u8>, r: Seq<u8>, at: usize, n: usize, moved: usize)
    requires
        moving(l0, l0, r0, r, at, n, moved, n),
        l.len() == l0.len(),
        forall|x: int|
            0 <= x < l.len() && !(super::field::NSLOTS <= x < super::field::NSLOTS + 2) && !(super::field::HOLES <= x
                < super::field::HOLES + 2) ==> l[x] == l0[x],
        nslots_of(l) == at,
        holes_of(l) == holes_of(l0) + moved,
    ensures
        whole_page(l) && whole_page(r),
        forall|l2: Seq<u8>, r2: Seq<u8>|
            #![trigger tidy_post(l, l2), tidy_post(r, r2)]
            tidy_post(l, l2) && tidy_post(r, r2) ==> split_post(l0, r0, l2, r2, at),
{
    let a = at as int;
    let q = prefix_len_of(l0);
    let s = slots_at_of(l0);
    assert(l.subrange(12, 14) =~= l0.subrange(12, 14));
    assert(prefix_of(l) =~= prefix_of(l0));
    assert(prefix_of(l0).len() == q);
    assert forall|j: int| 0 <= j < a implies #[trigger] slot_of(l, j) == slot_of(l0, j) && end_of(l, j) == end_of(l0, j)
        && suffix_of(l, j) == suffix_of(l0, j) && key_of(l, j) == key_of(l0, j) && rest_of(l, j) == rest_of(l0, j) by {
        assert(entry_ok(l0, j));
        assert(l.subrange(s + 2 * j, s + 2 * j + 2) =~= l0.subrange(s + 2 * j, s + 2 * j + 2));
        entry_stays(l0, l, j, j, super::HDR as int);
    }
    assert forall|j: int| 0 <= j < a implies #[trigger] entry_ok(l, j) by {
        assert(slot_of(l, j) == slot_of(l0, j) && entry_ok(l0, j));
    }
    assert forall|i: int, j: int| 0 <= i < j < a implies #[trigger] apart(l, i, j) by {
        assert(slot_of(l, i) == slot_of(l0, i) && slot_of(l, j) == slot_of(l0, j) && apart(l0, i, j));
    }
    assert forall|j: int| 0 < j < a implies #[trigger] rises(l, j) by {
        assert(slot_of(l, j - 1) == slot_of(l0, j - 1) && slot_of(l, j) == slot_of(l0, j) && rises(l0, j));
    }
    assert forall|j: int| 0 <= j < a implies entry_len_of(l, #[trigger] slot_of(l, j)) == len_for(l0, q, j) by {
        assert(slot_of(l, j) == slot_of(l0, j) && end_of(l, j) == end_of(l0, j));
    }
    used_is_packed(l0, l, q, a);
    packed_as_is(l0, a);
    assert(whole_page(l));
    assert forall|j: int|
        #![trigger key_of(l, j)]
        #![trigger rest_of(l, j)]
        0 <= j < a implies key_of(l, j) == key_of(l0, j) && rest_of(l, j) == rest_of(l0, j) by {
        assert(slot_of(l, j) == slot_of(l0, j));
    }
    same_view(l0, l, a);
    view_joins(l0, r, a, n - at);
    assert forall|l2: Seq<u8>, r2: Seq<u8>|
        #![trigger tidy_post(l, l2), tidy_post(r, r2)]
        tidy_post(l, l2) && tidy_post(r, r2) implies split_post(l0, r0, l2, r2, at) by {
        assert forall|j: int|
            #![trigger key_of(l2, j)]
            #![trigger rest_of(l2, j)]
            0 <= j < a implies key_of(l2, j) == key_of(l0, j) && rest_of(l2, j) == rest_of(l0, j) by {
            assert(key_of(l2, j) == key_of(l, j) && rest_of(l2, j) == rest_of(l, j));
        }
        assert forall|j: int|
            #![trigger key_of(r2, j)]
            #![trigger rest_of(r2, j)]
            0 <= j < n - at implies key_of(r2, j) == key_of(l0, a + j) && rest_of(r2, j) == rest_of(l0, a + j) by {
            assert(key_of(r2, j) == key_of(r, j) && rest_of(r2, j) == rest_of(r, j));
        }
        assert forall|x: Seq<u8>, y: Seq<u8>|
            view_of(l2).dom().contains(x) && view_of(r2).dom().contains(y) implies below(x, y) by {
            let (i, j) = (view_keys(l2, a, x), view_keys(r2, n - at, y));
            assert(key_of(l2, i) == key_of(l0, i) && key_of(r2, j) == key_of(l0, a + j));
            whole_keys_rise(l0, i, a + j);
        }
    }
}

// `split` as `put_in` uses it on a full leaf: both halves are valid leaves, no key is lost, and the key that did not
// fit may be searched for and put into either half. If the contract says less, Verus refuses this.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_full_leaf_is_split(left: &mut [u8], right: &mut [u8], at: usize, k: &[u8], v: &[u8])
    requires
        valid_page(old(left)@),
        is_leaf_of(old(left)@),
        at <= nslots_of(old(left)@),
        split_pre(old(left)@, old(right)@, at),
        k.len() <= max_key_of(old(left)@.len() as int),
        v.len() <= u16::MAX,
{
    let n = super::nslots(left);
    super::split(left, right, at);
    assert(valid_page(left@) && valid_page(right@) && is_leaf_of(left@) && is_leaf_of(right@));
    assert(left@.len() == old(left)@.len() && right@.len() == old(right)@.len());
    assert(nslots_of(left@) == at && nslots_of(right@) == n - at);
    assert(view_of(left@).union_prefer_right(view_of(right@)) == view_of(old(left)@));
    assert(rest_of_header_stays(old(left)@, left@) && rest_of_header_stays(old(right)@, right@));
    assert forall|x: Seq<u8>, y: Seq<u8>|
        view_of(left@).dom().contains(x) && view_of(right@).dom().contains(y) implies below(x, y) by {}
    assert(view_of(left@).dom().disjoint(view_of(right@).dom())) by {
        assert forall|x: Seq<u8>| view_of(left@).dom().contains(x) implies !view_of(right@).dom().contains(x) by {
            order_equal(x, x);
        }
    }
    if at < n {
        assert(key_of(right@, 0) == key_of(old(left)@, at as int));
    }
    if at > 0 {
        assert(rest_of(left@, at - 1) == rest_of(old(left)@, at - 1));
    }
    if let Err(i) = super::search(right, k) {
        let _ = super::insert_leaf(right, i, k, v);
    }
    if let Err(i) = super::search(left, k) {
        let _ = super::insert_leaf(left, i, k, v);
    }
}

// An interior page is split between two of its entries, as `add_entry` does with a full parent: both halves are
// valid. A half without an entry is whole, and not valid.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_full_parent_is_split(left: &mut [u8], right: &mut [u8], at: usize)
    requires
        valid_page(old(left)@),
        !is_leaf_of(old(left)@),
        split_pre(old(left)@, old(right)@, at),
{
    super::split(left, right, at);
    assert(0 < at < nslots_of(old(left)@) ==> valid_page(left@) && valid_page(right@));
    assert(whole_page(left@) && whole_page(right@));
    assert(at == 0 ==> !valid_page(left@));
}

/// The header names the address `addr`, and holds the checksum of the bytes after it.
pub open spec fn sealed_at(p: Seq<u8>, addr: u64) -> bool {
    &&& addr_of(p) == addr
    &&& crc_in(p) == crate::io::trusted::crc_of(0, p.subrange(super::field::MAGIC as int, p.len() as int))
}

/// The contract of `validate`.
pub open spec fn validate_post(p: &[u8], addr: u64, r: Result<(), &'static str>) -> bool {
    r is Ok ==> valid_page(p@) && sealed_at(p@, addr)
}

/// The contract of `arrives`: `Ok` only for a valid page of `psz` bytes that is the one `child` names, at `level`, and
/// then with its checkpoint number.
pub open spec fn arrives_post(
    p: &[u8],
    psz: usize,
    child: super::ChildRef,
    level: u8,
    r: Result<u64, &'static str>,
) -> bool {
    r matches Ok(checkpoint) ==> {
        &&& p.len() == psz && valid_page(p@)
        &&& sealed_at(p@, child.addr) && crc_in(p@) == child.crc && level_of(p@) == level
        &&& level == 0 ==> is_leaf_of(p@)
        &&& checkpoint == lsn_of(p@)
    }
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

// Calls `arrives` as `Core::install` does, for any bytes. If `arrives` loses its contract or asks for anything, Verus
// refuses this.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn arrives_keeps_its_contract(p: &[u8], psz: usize, child: super::ChildRef, level: u8) {
    if let Ok(checkpoint) = super::arrives(p, psz, child, level) {
        assert(p.len() == psz && valid_page(p@));
        assert(addr_of(p@) == child.addr && crc_in(p@) == child.crc && level_of(p@) == level);
        assert(child.crc == crate::io::trusted::crc_of(0, p@.subrange(4, p.len() as int)));
        assert(checkpoint == lsn_of(p@));
    }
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

/// The map has each of the first `n` entries.
proof fn view_has(p: Seq<u8>, n: int, i: int)
    requires
        entries_ok(p, nslots_of(p)),
        0 <= i < n <= nslots_of(p),
    ensures
        view_to(p, n).contains_pair(key_of(p, i), rest_of(p, i)),
    decreases n,
{
    if i < n - 1 {
        view_has(p, n - 1, i);
        keys_differ(p, n - 1, i);
    }
}

/// `new` is a valid leaf of the size of `old`.
pub open spec fn leaf_still(old: Seq<u8>, new: Seq<u8>) -> bool {
    valid_page(new) && is_leaf_of(new) && new.len() == old.len()
}

/// A valid leaf as a proof outside this module sees it, which cannot read the contracts of the writers: that of
/// `delta::apply`. `search` says whether the map has the key `k`. An entry that it found may be read, written and
/// removed, a key that it did not find may be inserted, and each writer leaves a valid leaf of the same size and
/// changes the map as its name says. `new` is the page after the writer; `false` from a writer means no change.
pub proof fn leaf_changes(p: &[u8], new: Seq<u8>, k: Seq<u8>, i: usize, v: Seq<u8>)
    requires
        valid_page(p@),
        is_leaf_of(p@),
    ensures
        max_entry_pre(p.len()),
        place(p@, k, i as int, true) ==> {
            &&& value_pre(p, i) && set_value_pre(p@, i) && remove_pre(p@, i)
            &&& view_of(p@).contains_pair(k, value_of(p@, i as int))
            &&& set_value_post(p@, new, i, v, false) ==> new == p@
            &&& set_value_post(p@, new, i, v, true) ==> leaf_still(p@, new) && view_of(new) == view_of(p@).insert(k, v)
            &&& remove_post(p@, new, i) ==> leaf_still(p@, new) && view_of(new) == view_of(p@).remove(k)
        },
        place(p@, k, i as int, false) ==> {
            &&& !view_of(p@).contains_key(k)
            &&& k.len() <= max_key_of(p.len() as int) && v.len() <= u16::MAX ==> insert_leaf_pre(p@, i, k, v)
            &&& insert_leaf_post(p@, new, i, k, v, false) ==> new == p@
            &&& insert_leaf_post(p@, new, i, k, v, true) ==> leaf_still(p@, new) && view_of(new) == view_of(p@).insert(
                k,
                v,
            )
        },
{
    let n = nslots_of(p@);
    if place(p@, k, i as int, true) {
        assert(entry_ok(p@, i as int));
        view_has(p@, n, i as int);
        rest_is_value_or_child(p@, i as int);
    }
    if place(p@, k, i as int, false) {
        if view_of(p@).contains_key(k) {
            let j = view_keys(p@, n, k);
            order_equal(key_of(p@, j), k);
            order_flips(key_of(p@, j), k);
        }
    }
}

} // verus!
