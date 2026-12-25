//! What the proofs of `tree` trust about the standard library, where `vstd` has no contract. Verus does not check
//! these contracts.

use vstd::prelude::*;

verus! {

/// The copy is as long as the slice. Nothing is said about its elements.
pub assume_specification<T: Clone>[ <[T]>::to_vec ](s: &[T]) -> (r: Vec<T>)
    ensures
        r.len() == s.len(),
;

} // verus!
