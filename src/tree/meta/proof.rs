//! What Verus proves about the decoders of [`meta`](super): no content of a page makes them panic, and what they
//! return is in range. Only the feature `verify` compiles this file.
//!
//! `open(super)`: the text of a contract that names a private constant can be read in `meta` only.

use super::Slot;
use crate::tree::page::ChildRef;
use vstd::prelude::*;

verus! {

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExChildRef(ChildRef);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub(crate) struct ExSlot(Slot);

/// `n` bytes at `at` lie inside `p`.
pub open spec fn holds(p: &[u8], at: usize, n: int) -> bool {
    at + n <= p.len()
}

/// `p` is at least as long as the smallest page. The callers read whole pages.
pub open spec fn is_page(p: &[u8]) -> bool {
    p.len() >= crate::tree::page::MIN_PAGE
}

/// A page of `psz` bytes has room for the header of a chain page.
pub open(in crate::tree) spec fn has_header(psz: usize) -> bool {
    psz >= super::BITS_HDR
}

/// The contract of `bits_per_page`: all but the header.
pub open(in crate::tree) spec fn room_post(psz: usize, r: usize) -> bool {
    r == psz - super::BITS_HDR
}

/// The number in the 4 bytes at `at`.
pub open spec fn u32_in(p: &[u8], at: int) -> u32 {
    vstd::bytes::spec_u32_from_le_bytes(seq![p[at], p[at + 1], p[at + 2], p[at + 3]])
}

/// The number in the 8 bytes at `at`.
pub open spec fn u64_in(p: &[u8], at: int) -> u64 {
    vstd::bytes::spec_u64_from_le_bytes(
        seq![p[at], p[at + 1], p[at + 2], p[at + 3], p[at + 4], p[at + 5], p[at + 6], p[at + 7]],
    )
}

/// The chain that the 16 bytes at `at` name.
pub open spec fn chain_in(p: &[u8], at: int) -> (ChildRef, u32) {
    (ChildRef { addr: u64_in(p, at), crc: u32_in(p, at + 8) }, u32_in(p, at + 12))
}

/// The contract of `u32_at`.
pub open spec fn u32_post(p: &[u8], at: usize, r: u32) -> bool {
    r == u32_in(p, at as int)
}

/// The contract of `u64_at`.
pub open spec fn u64_post(p: &[u8], at: usize, r: u64) -> bool {
    r == u64_in(p, at as int)
}

/// The contract of `chain_at`.
pub open spec fn chain_post(p: &[u8], at: usize, r: (ChildRef, u32)) -> bool {
    r == chain_in(p, at as int)
}

/// `after` is `before` with other bytes in the `n` bytes at `at` only. The last line says of each run of bytes after
/// them what the line before says of each byte: a checksum is taken of a run.
pub open spec fn wrote(before: &[u8], after: &[u8], at: int, n: int) -> bool {
    &&& after.len() == before.len()
    &&& forall|i: int| 0 <= i < at || at + n <= i < before.len() ==> after[i] == before[i]
    &&& forall|i: int, j: int|
        at + n <= i <= j <= before.len() ==> #[trigger] after@.subrange(i, j) =~= before@.subrange(i, j)
}

/// The contract of `put_u32`: `u32_at` reads `v` there, and no other byte changed.
pub open spec fn put_u32_post(before: &[u8], after: &[u8], at: usize, v: u32) -> bool {
    wrote(before, after, at as int, 4) && u32_in(after, at as int) == v
}

/// The contract of `put_u64`: `u64_at` reads `v` there, and no other byte changed.
pub open spec fn put_u64_post(before: &[u8], after: &[u8], at: usize, v: u64) -> bool {
    wrote(before, after, at as int, 8) && u64_in(after, at as int) == v
}

/// The contract of `put_chain`: `chain_at` reads the chain there, and no other byte changed.
pub open spec fn put_chain_post(before: &[u8], after: &[u8], at: usize, head: ChildRef, pages: u32) -> bool {
    wrote(before, after, at as int, 16) && chain_in(after, at as int) == (head, pages)
}

/// The first four bytes of `p` are the checksum of the rest.
pub open spec fn sealed(p: &[u8]) -> bool {
    u32_in(p, 0) == crate::io::trusted::crc_of(0, p@.subrange(4, p.len() as int))
}

/// The contract of `seal`: the page is sealed with the checksum that is returned, and no other byte changed.
pub open spec fn seal_post(before: &[u8], after: &[u8], r: u32) -> bool {
    wrote(before, after, 0, 4) && sealed(after) && r == u32_in(after, 0)
}

/// `p` has the frame of a root slot: all that `Slot::decode` checks but the feature bits.
pub open(super) spec fn slot_frame(p: &[u8]) -> bool {
    &&& sealed(p)
    &&& u32_in(p, 4) == super::SLOT_MAGIC
    &&& u32_in(p, 8) == super::VERSION
    &&& u32_in(p, 12) == p.len()
    &&& u32_in(p, 104) <= super::MAX_META
    &&& 1 <= u32_in(p, 44) <= super::MAX_HEIGHT
}

/// `p` is a root slot that `Slot::decode` reads: it has no feature bit that this code does not know.
pub open(super) spec fn is_slot(p: &[u8]) -> bool {
    slot_frame(p) && u64_in(p, 24) & !super::INCOMPAT_KNOWN == 0
}

/// `slot` is what the root slot in `p` says.
pub open(super) spec fn slot_in(p: &[u8], slot: Slot) -> bool {
    &&& slot.seq == u64_in(p, 16)
    &&& slot.root == ChildRef { addr: u64_in(p, 32), crc: u32_in(p, 40) }
    &&& slot.height == u32_in(p, 44)
    &&& slot.pages == u64_in(p, 48)
    &&& (slot.bitmap, slot.bitmap_pages) == chain_in(p, 56)
    &&& (slot.changes, slot.change_pages) == chain_in(p, 72)
    &&& (slot.deltas, slot.delta_pages) == chain_in(p, 88)
    &&& slot.meta@ =~= p@.subrange(super::SLOT_HDR as int, super::SLOT_HDR + u32_in(p, 104))
}

/// The contract of `Slot::decode`: `Some` exactly for a root slot, and then with what it says.
pub open(super) spec fn slot_post(p: &[u8], r: Option<Slot>) -> bool {
    match r {
        Some(slot) => is_slot(p) && slot_in(p, slot),
        None => !is_slot(p),
    }
}

/// What `Slot::encode` needs: a page, and a slot that `Slot::decode` can give.
pub open(super) spec fn encode_pre(slot: &Slot, p: &[u8]) -> bool {
    &&& is_page(p)
    &&& p.len() <= u32::MAX
    &&& slot.meta.len() <= super::MAX_META
    &&& 1 <= slot.height <= super::MAX_HEIGHT
}

/// The contract of `Slot::encode`: the page is a root slot with the feature bits this code knows, and says `slot`.
pub open(super) spec fn encode_post(slot: &Slot, before: &[u8], after: &[u8]) -> bool {
    &&& after.len() == before.len()
    &&& slot_frame(after)
    &&& u64_in(after, 24) == super::INCOMPAT_KNOWN
    &&& slot_in(after, *slot)
}

/// The feature bits this code writes are bits it knows.
proof fn known_bits_are_known()
    ensures
        super::INCOMPAT_KNOWN & !super::INCOMPAT_KNOWN == 0,
{
    assert(super::INCOMPAT_KNOWN & !super::INCOMPAT_KNOWN == 0) by (bit_vector);
}

/// `p` is the chain page that `named` names.
pub open(super) spec fn is_bits(p: &[u8], named: ChildRef) -> bool {
    &&& sealed(p)
    &&& u32_in(p, 0) == named.crc
    &&& u32_in(p, 4) == super::BITS_MAGIC
    &&& u64_in(p, 8) == named.addr
    &&& u32_in(p, 28) <= p.len() - super::BITS_HDR
}

/// `bits` and `next` are what the chain page in `p` says.
pub open(super) spec fn bits_in(p: &[u8], bits: &[u8], next: ChildRef) -> bool {
    &&& bits@ =~= p@.subrange(super::BITS_HDR as int, super::BITS_HDR + u32_in(p, 28))
    &&& next == ChildRef { addr: u64_in(p, 16), crc: u32_in(p, 24) }
}

/// The contract of `decode_bits`: `Some` exactly for the chain page that `named` names, and then with what it says.
pub open(super) spec fn bits_post(p: &[u8], named: ChildRef, r: Option<(&[u8], ChildRef)>) -> bool {
    match r {
        Some((bits, next)) => is_bits(p, named) && bits_in(p, bits, next),
        None => !is_bits(p, named),
    }
}

/// What `encode_bits` needs: a page with room for the bits.
pub open(super) spec fn bits_pre(p: &[u8], bits: &[u8]) -> bool {
    is_page(p) && bits.len() <= p.len() - super::BITS_HDR && bits.len() <= u32::MAX
}

/// The contract of `encode_bits`: the page is the chain page at `addr` with the checksum `crc`, and says `bits` and
/// `next`.
pub open(super) spec fn bits_written(before: &[u8], p: &[u8], addr: u64, next: ChildRef, bits: &[u8], crc: u32) -> bool {
    p.len() == before.len() && is_bits(p, ChildRef { addr, crc }) && bits_in(p, bits, next)
}

/// The contract of `Slot::newer`.
pub open(super) spec fn newer_post(slot: &Slot, other: &Slot, r: bool) -> bool {
    r == (slot.seq > other.seq)
}

/// The contract of `Slot::next_to`.
pub open(super) spec fn next_to_post(slot: &Slot, other: &Slot, r: bool) -> bool {
    r == (slot.seq == other.seq + 1 || other.seq == slot.seq + 1)
}

/// The contract of `Slot::bitmap_counts_ok`: no more bitmap pages than pages, no more change lists than bitmap pages.
pub open(super) spec fn bitmap_counts_post(slot: &Slot, r: bool) -> bool {
    r == (slot.change_pages <= slot.bitmap_pages <= slot.pages)
}

/// The contract of `Slot::delta_count_ok`.
pub open(super) spec fn delta_count_post(slot: &Slot, r: bool) -> bool {
    r == (slot.delta_pages <= slot.pages)
}

/// `addr` is a page of a tree of `pages` pages: after the two root slots, and before their copies in the last two pages.
pub open spec fn tree_page(addr: u64, pages: u64) -> bool {
    2 <= addr < pages - 2
}

/// The contract of `copy_of`: the copy is on the device, and no page of the tree.
pub open spec fn copy_post(slot: u64, pages: u64, r: u64) -> bool {
    r == pages - 2 + slot && r < pages && !tree_page(r, pages)
}

/// The contract of `in_tree`.
pub open spec fn in_tree_post(addr: u64, pages: u64, r: bool) -> bool {
    r == tree_page(addr, pages)
}

/// The contract of `dir_entry`: `Some` exactly for a whole entry that names a page of the tree, and then with what
/// it says. It asks nothing of `e`: no bytes make it panic.
pub open(super) spec fn dir_entry_post(e: &[u8], pages: u64, r: Option<(u64, ChildRef)>) -> bool {
    let at = ChildRef { addr: u64_in(e, 8), crc: u32_in(e, 16) };
    let ok = e.len() == super::DIR_ENTRY && tree_page(at.addr, pages);
    match r {
        Some(got) => ok && got == (u64_in(e, 0), at),
        None => !ok,
    }
}

// The callers read pages from the device: if a decoder asks for more than a page, Verus refuses these calls.
#[expect(dead_code, reason = "only Verus reads it")]
fn decoders_take_any_page(p: &[u8], named: ChildRef)
    requires
        is_page(p),
{
    let _slot = Slot::decode(p);
    let _bits = super::decode_bits(p, named);
}

/// A slot that was written is read back as it was.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_slot_round_trips(slot: &Slot, p: &mut [u8]) -> (r: Option<Slot>)
    requires
        encode_pre(slot, old(p)),
    ensures
        r matches Some(got) && got.meta@ == slot.meta@ && (Slot { meta: slot.meta, ..got }) == *slot,
{
    slot.encode(p);
    proof {
        known_bits_are_known();
    }
    Slot::decode(p)
}

/// A chain page that was written is read back as it was, by the name the writer gives it.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_chain_page_round_trips<'a>(p: &'a mut [u8], addr: u64, next: ChildRef, bits: &[u8]) -> (r: Option<(&'a [u8], ChildRef)>)
    requires
        bits_pre(old(p), bits),
    ensures
        r matches Some((got, after)) && got@ == bits@ && after == next,
{
    let crc = super::encode_bits(p, addr, next, bits);
    super::decode_bits(p, ChildRef { addr, crc })
}

} // verus!
