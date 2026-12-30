//! What the proofs of `tree` trust about the standard library, where `vstd` has no contract, and about the hasher of
//! the maps by address. Verus does not check these contracts.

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

/// The order `std` gives two byte slices: that of the first byte in which they differ. If there is none, the one that
/// ends first is below. Opaque: a proof that needs the text reveals it.
#[verifier::opaque]
pub open spec fn bytes_order(a: Seq<u8>, b: Seq<u8>) -> core::cmp::Ordering
    decreases a.len(),
{
    if a.len() == 0 || b.len() == 0 {
        if a.len() < b.len() {
            core::cmp::Ordering::Less
        } else if a.len() > b.len() {
            core::cmp::Ordering::Greater
        } else {
            core::cmp::Ordering::Equal
        }
    } else if a[0] < b[0] {
        core::cmp::Ordering::Less
    } else if a[0] > b[0] {
        core::cmp::Ordering::Greater
    } else {
        bytes_order(a.skip(1), b.skip(1))
    }
}

/// `<`, `<=`, `>`, `>=` and `cmp` of two byte slices give `bytes_order`. It does not work as a broadcast: a function
/// that compares byte slices calls it by name.
pub axiom fn std_orders_bytes()
    ensures
        <[u8] as vstd::std_specs::cmp::PartialOrdSpec>::obeys_partial_cmp_spec(),
        <[u8] as vstd::std_specs::cmp::OrdSpec>::obeys_cmp_spec(),
        forall|a: &[u8], b: &[u8]|
            #[trigger] <[u8] as vstd::std_specs::cmp::PartialOrdSpec>::partial_cmp_spec(a, b) == Some(bytes_order(a@, b@)),
        forall|a: &[u8], b: &[u8]|
            #[trigger] <[u8] as vstd::std_specs::cmp::OrdSpec>::cmp_spec(a, b) == bytes_order(a@, b@),
;

/// The number whose bytes, the highest first, are the 8 bytes of `b`. Opaque: a proof that needs the text reveals it.
#[verifier::opaque]
pub open spec fn be64(b: Seq<u8>) -> u64 {
    (b[0] as u64) << 56 | (b[1] as u64) << 48 | (b[2] as u64) << 40 | (b[3] as u64) << 32 | (b[4] as u64) << 24
        | (b[5] as u64) << 16 | (b[6] as u64) << 8 | (b[7] as u64)
}

/// The number that `b` holds, its highest byte first.
pub assume_specification[ u64::from_be_bytes ](b: [u8; 8]) -> (r: u64)
    ensures
        r == be64(b@),
;

/// The old value comes back, and the new one is in its place. `std`: "Moves `src` into the referenced `dest`,
/// returning the previous `dest` value." In the words of `vstd`'s contract for `mem::swap`.
pub assume_specification<T>[ core::mem::replace::<T> ](dest: &mut T, src: T) -> (r: T)
    ensures
        *final(dest) == src,
        r == *old(dest),
    opens_invariants none
    no_unwind
;

/// It returns. Nothing is said of the value: `std` promises "Replaces the contained value with `val`, and returns the old
/// contained value", but the change goes through a shared reference, and a proof does not see it. It cannot panic: it
/// is a `mem::replace` of the content.
pub assume_specification<T>[ core::cell::Cell::<T>::replace ](cell: &core::cell::Cell<T>, val: T) -> T;

/// `std`: "Returns `true` if the option is a `Some` and the value inside of it matches a predicate." In the words of
/// `vstd`'s contract for `Option::map`.
pub assume_specification<T, F: FnOnce(T) -> bool>[ Option::<T>::is_some_and ](o: Option<T>, f: F) -> (r: bool)
    requires
        o.is_some() ==> f.requires((o.unwrap(),)),
    ensures
        o.is_none() ==> !r,
        o.is_some() ==> f.ensures((o.unwrap(),), r),
;

/// A cell with the value. Nothing is said of the value, as for `replace`. `std`: "Creates a new `Cell` containing the
/// given value." It cannot panic: it wraps the value.
pub assume_specification<T>[ core::cell::Cell::<T>::new ](value: T) -> core::cell::Cell<T>;

/// The hasher of the maps by address is a valid one: two hashers it builds give the same hash after the same writes.
/// `BuildHasherDefault` makes each one with `default`, which gives the number 0, and `AddrHasher` has no other state
/// and calls nothing that could differ from one time to the next. In the words of `vstd`'s axiom for the default
/// hasher of `std`, `axiom_random_state_builds_valid_hashers`; `vstd` asks for such a line for any other hasher.
pub axiom fn addr_hasher_is_valid()
    ensures
        vstd::std_specs::hash::builds_valid_hashers::<
            core::hash::BuildHasherDefault<crate::tree::addr::AddrHasher>,
        >(),
;

} // verus!
