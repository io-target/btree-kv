//! What the proofs of `wal` trust about the standard library, where `vstd` has no contract. Verus does not check
//! this contract.

use vstd::prelude::*;

verus! {

/// The quotient, rounded up. It panics when `b` is 0.
pub assume_specification[ usize::div_ceil ](a: usize, b: usize) -> (r: usize)
    requires
        b != 0,
    ensures
        r == (a + b - 1) / b as int,
;

} // verus!
