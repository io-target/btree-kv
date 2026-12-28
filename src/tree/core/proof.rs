//! What Verus must know to read [`Core`](super::Core), the type that holds the steps of the tree.
//! Only the feature `verify` compiles this file.

use vstd::prelude::*;

use super::{Base, Chain, Ckpt, Dead, DeltaPage, Frame, Hop};

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. A frame keeps its fields visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExFrame<B>(Frame<B>);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExBase(Base);

// The other types in a field of `Core` are opaque so far: `external_body` hides their fields from Verus, so no
// contract can speak of them, and nothing is trusted. A proof that needs a field opens the type first.
#[verifier::external_type_specification]
#[verifier::external_body]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExChain(Chain);

#[verifier::external_type_specification]
#[verifier::external_body]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExDead(Dead);

#[verifier::external_type_specification]
#[verifier::external_body]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExDeltaPage(DeltaPage);

#[verifier::external_type_specification]
#[verifier::external_body]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExHop(Hop);

#[verifier::external_type_specification]
#[verifier::external_body]
#[verifier::reject_recursive_types(B)]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExCkpt<B>(Ckpt<B>);

#[verifier::external_type_specification]
#[verifier::external_body]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExAddrHasher(crate::tree::addr::AddrHasher);

// Two types of `std` that `vstd` does not declare: the hasher of the maps by address, and the cell of `referenced`.
#[verifier::external_type_specification]
#[verifier::external_body]
#[verifier::reject_recursive_types(H)]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExBuildHasherDefault<H>(core::hash::BuildHasherDefault<H>);

#[verifier::external_type_specification]
#[verifier::external_body]
#[verifier::reject_recursive_types(T)]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExCell<T: ?Sized>(core::cell::Cell<T>);

} // verus!
