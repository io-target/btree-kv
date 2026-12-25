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
pub open(super) spec fn has_header(psz: usize) -> bool {
    psz >= super::BITS_HDR
}

/// The contract of `bits_per_page`: all but the header.
pub open(super) spec fn room_post(psz: usize, r: usize) -> bool {
    r == psz - super::BITS_HDR
}

/// The contract of `Slot::decode`: a slot has at most `MAX_META` bytes of meta and is at least one level high.
pub open(super) spec fn slot_post(r: Option<Slot>) -> bool {
    r matches Some(slot) ==> slot.meta.len() <= super::MAX_META && slot.height >= 1
}

/// The contract of `decode_bits`: the bits are bytes of `p` that start right after the header.
pub open(super) spec fn bits_post(p: &[u8], r: Option<(&[u8], ChildRef)>) -> bool {
    r matches Some((bits, _)) ==> {
        &&& bits.len() <= p.len() - super::BITS_HDR
        &&& bits@ == p@.subrange(super::BITS_HDR as int, super::BITS_HDR + bits.len())
    }
}

// If a decoder loses its contract, Verus refuses these calls. Without them, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn decode_keeps_its_contract(p: &[u8]) -> (r: Option<Slot>)
    requires
        is_page(p),
    ensures
        slot_post(r),
{
    Slot::decode(p)
}

#[expect(dead_code, reason = "only Verus reads it")]
fn decode_bits_keeps_its_contract(p: &[u8], named: ChildRef) -> (r: Option<(&[u8], ChildRef)>)
    requires
        is_page(p),
    ensures
        bits_post(p, r),
{
    super::decode_bits(p, named)
}

} // verus!
