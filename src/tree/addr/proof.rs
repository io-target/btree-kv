//! What Verus proves about [`AddrHasher`](super::AddrHasher): no function of it panics, for any bytes, and `write_u64`
//! and `finish` give the numbers their contracts name. Only the feature `verify` compiles this file.
//!
//! Not proven: which number `write` gives, and that the hasher is a valid one for a `HashMap`.

use vstd::prelude::*;

// stable Rust, which only checks that this file compiles, sees no spec function
#[cfg(verus_only)]
use super::AddrHasher;

verus! {

/// The contract of `write_u64`: the old number with the bits of `x` flipped, times the odd number, modulo 2^64.
pub open(super) spec fn write_u64_post(before: AddrHasher, x: u64, after: AddrHasher) -> bool {
    after.0 == (before.0 ^ x) as int * 0x9e37_79b9_7f4a_7c15 % 0x1_0000_0000_0000_0000
}

/// The contract of `finish`: the number with its high half folded into its low half.
pub open(super) spec fn finish_post(h: AddrHasher, r: u64) -> bool {
    r == h.0 ^ (h.0 >> 32)
}

} // verus!
