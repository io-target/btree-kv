//! What the proofs trust about the crate `crc32c`. Verus does not check this contract.

use vstd::prelude::*;

verus! {

/// It returns for every input. Nothing is said about the value.
pub assume_specification[ crc32c::crc32c_append ](crc: u32, data: &[u8]) -> u32;

} // verus!
