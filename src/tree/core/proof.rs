//! What Verus proves about the steps of the tree: so far, that it reads [`Core`] at all, and the small
//! functions on its plain numbers.
//! Only the feature `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts:
//! a plain build erases them.

use vstd::prelude::*;

use super::{Base, Chain, Ckpt, Core, Dead, DeltaPage, Frame, Hop};
use crate::io::Device;
use crate::tree::Result;
// stable Rust, which only checks that this file compiles, does not see the spec functions of another file
#[cfg(verus_only)]
use crate::tree::{
    alloc::proof as alloc,
    page::proof::{max_entry_pre, max_key_of},
};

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

/// What `check_entry` needs: a page so large that `max_entry` does not go below zero, and two lengths whose sum is a
/// `usize`. Rust gives the second for any two slices, since none is longer than `isize::MAX`; Verus does not know it.
pub open(super) spec fn entry_pre(psz: usize, key: &[u8], val: &[u8]) -> bool {
    max_entry_pre(psz) && key.len() + val.len() <= usize::MAX
}

/// Most bytes of a key and its value in a page of `psz` bytes.
pub open(super) spec fn max_entry_of(psz: usize) -> int {
    psz / 4 - 32
}

/// A key and a value that a leaf of `psz` bytes takes.
pub open(super) spec fn entry_fits(psz: usize, key: Seq<u8>, val: Seq<u8>) -> bool {
    key.len() <= max_key_of(psz as int) && key.len() + val.len() <= max_entry_of(psz)
}

/// The contract of `check_entry`: `Ok` exactly for an entry that fits, and the error names the limit that was passed.
pub open(super) spec fn entry_post(psz: usize, key: &[u8], val: &[u8], r: Result<()>) -> bool {
    match r {
        Ok(()) => entry_fits(psz, key@, val@),
        Err(crate::tree::Error::KeyTooLong { len, max }) => len == key.len() && max == max_key_of(psz as int) && len > max,
        Err(crate::tree::Error::EntryTooLarge { len, max }) => {
            &&& key.len() <= max_key_of(psz as int)
            &&& len == key.len() + val.len() && max == max_entry_of(psz) && len > max
        },
        Err(_) => false,
    }
}

// If `check_entry` loses its contract, Verus refuses this call. Without the call, Verus would pass and verify
// less.
#[expect(dead_code, reason = "only Verus reads it")]
fn check_entry_keeps_its_contract<D: Device>(c: &Core<D>, key: &[u8], val: &[u8]) -> (r: Result<()>)
    requires
        entry_pre(c.psz, key, val),
    ensures
        entry_post(c.psz, key, val, r),
{
    c.check_entry(key, val)
}

pub open(super) spec fn height_post<D: Device>(c: &Core<D>, r: u8) -> bool {
    r == c.height
}

pub open(super) spec fn seq_post<D: Device>(c: &Core<D>, r: u64) -> bool {
    r == c.seq
}

pub open(super) spec fn meta_post<D: Device>(c: &Core<D>, r: &[u8]) -> bool {
    r@ == c.meta@
}

pub open(super) spec fn page_size_post<D: Device>(c: &Core<D>, r: usize) -> bool {
    r == c.psz
}

pub open(super) spec fn began_post<D: Device>(c: &Core<D>, r: bool) -> bool {
    r == c.ckpt is Some
}

pub open(super) spec fn has_dead_post<D: Device>(c: &Core<D>, r: bool) -> bool {
    r == (c.dead.len() > 0)
}

pub open(super) spec fn fold_skipped_post<D: Device>(c: &Core<D>, r: u64) -> bool {
    r == c.fold_skipped
}

/// The number of entries of the map, as `std` counts them, and the bytes of the chains.
pub open(super) spec fn delta_stats_post<D: Device>(c: &Core<D>, r: (usize, usize)) -> bool {
    r == (c.dpages.len(), c.chain_bytes)
}

/// The bitmap of the pages in use is valid. `alloc.rs` keeps it: every function there is proved to give it back.
/// Here `inv` and `alloc::free_post` are closed names: a proof that needs more of them needs a lemma of `alloc` first.
pub open(super) spec fn bitmap_ok<D: Device>(c: &Core<D>) -> bool {
    alloc::inv(c.alloc)
}

/// The contract of `free_pages`: that of `Bitmap::free`.
pub open(super) spec fn free_post<D: Device>(c: &Core<D>, r: u64) -> bool {
    alloc::free_post(c.alloc, r)
}

// Uses each contract. Without these calls Verus would say nothing if a function lost its attribute line: it would only
// verify less.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn the_numbers_keep_their_contracts<D: Device>(c: &Core<D>)
    requires
        bitmap_ok(c),
{
    let (height, seq, meta, psz) = (c.height(), c.seq(), c.meta(), c.page_size());
    assert(height == c.height && seq == c.seq && meta@ == c.meta@ && psz == c.psz);
    let (began, dead, skipped, stats) = (c.checkpoint_began(), c.has_dead(), c.fold_skipped(), c.delta_stats());
    assert(began == c.ckpt is Some && dead == (c.dead.len() > 0) && skipped == c.fold_skipped);
    assert(stats == (c.dpages.len(), c.chain_bytes));
    let free = c.free_pages();
    assert(alloc::free_post(c.alloc, free));
}

} // verus!
