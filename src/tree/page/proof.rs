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
