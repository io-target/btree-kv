//! What the proofs trust about the crate `crc32c` and about the standard library, where `vstd` has no contract. Verus
//! does not check these contracts. They are here because every layer may name `io`, and a function can have one
//! contract only.

use vstd::prelude::*;

verus! {

/// The checksum of `data` that continues from `crc`. Nothing is said about the value: only that the same input gives
/// the same checksum.
pub uninterp spec fn crc_of(crc: u32, data: Seq<u8>) -> u32;

/// The contract of `io::crc32c`, which only calls the crate.
pub open spec fn crc_post(crc: u32, data: &[u8], r: u32) -> bool {
    r == crc_of(crc, data@)
}

pub assume_specification[ crc32c::crc32c_append ](crc: u32, data: &[u8]) -> (r: u32)
    ensures
        r == crc_of(crc, data@),
;

/// The slice keeps its length. Nothing is said about its elements.
pub assume_specification<T: Clone>[ <[T]>::fill ](s: &mut [T], value: T)
    ensures
        final(s).len() == old(s).len(),
;

/// `from_le_bytes` reads the bytes back as `x`.
pub assume_specification[ u16::to_le_bytes ](x: u16) -> (r: [u8; 2])
    ensures
        vstd::bytes::spec_u16_from_le_bytes(r@) == x,
;

/// `from_le_bytes` reads the bytes back as `x`.
pub assume_specification[ u32::to_le_bytes ](x: u32) -> (r: [u8; 4])
    ensures
        vstd::bytes::spec_u32_from_le_bytes(seq![r[0], r[1], r[2], r[3]]) == x,
;

/// `from_le_bytes` reads the bytes back as `x`.
pub assume_specification[ u64::to_le_bytes ](x: u64) -> (r: [u8; 8])
    ensures
        vstd::bytes::spec_u64_from_le_bytes(seq![r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]]) == x,
;

} // verus!
