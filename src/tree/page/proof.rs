//! What Verus proves about the page: [`validate`](super::validate) returns for any bytes, and what it accepts is a
//! page as `valid_page` says; on such a page each read accessor returns what the format says, and `search` finds the
//! place of a key. Only the feature `verify` compiles this file.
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

/// `k` starts with the bytes of `pre`.
pub open spec fn begins(k: Seq<u8>, pre: Seq<u8>) -> bool {
    pre.len() <= k.len() && forall|i: int| 0 <= i < pre.len() ==> pre[i] == k[i]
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

/// What a page is: the slot array lies below the heap, each entry lies inside the heap, entries share no byte, keys
/// rise strictly, and the entries and the holes fill the heap. An interior page has an entry: one that is new, or
/// whose last entry was removed, is not valid.
pub open spec fn valid_page(p: Seq<u8>) -> bool {
    &&& header_ok(p)
    &&& is_leaf_of(p) || nslots_of(p) > 0
    &&& entries_ok(p, nslots_of(p))
    &&& used_of(p, nslots_of(p)) + holes_of(p) == p.len() - heap_of(p)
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

} // verus!
