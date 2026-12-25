//! What the proofs of `tree` trust about the standard library, where `vstd` has no contract. Verus does not check
//! these contracts.

use vstd::prelude::*;

verus! {

/// The copy is as long as the slice, and each element is a clone of the one in its place. In the words of `vstd`'s
/// contract for `Vec::clone`.
pub assume_specification<T: Clone>[ <[T]>::to_vec ](s: &[T]) -> (r: Vec<T>)
    ensures
        r.len() == s.len(),
        forall|i| #![all_triggers] 0 <= i < s.len() ==> cloned::<T>(s[i], r[i]),
;

/// The quotient, rounded up. It panics when `rhs` is 0.
pub assume_specification[ u64::div_ceil ](lhs: u64, rhs: u64) -> (r: u64)
    requires
        rhs != 0,
    ensures
        r == (lhs + rhs - 1) / rhs as int,
;

} // verus!
