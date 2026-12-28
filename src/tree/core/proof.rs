//! What Verus proves about the steps of the tree: so far, that it reads [`Core`] at all, and three small functions.
//! Only the feature `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts:
//! a plain build erases them.

use vstd::prelude::*;

use super::{Base, Chain, Ckpt, Core, Dead, DeltaPage, Frame, Hop};
use crate::io::Device;
use crate::tree::Result;
// stable Rust, which only checks that this file compiles, does not see the spec functions of another file
#[cfg(verus_only)]
use crate::tree::page::proof::{max_entry_pre, max_key_of};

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

/// Frame `f` holds a page.
pub open(super) spec fn live<D: Device>(c: &Core<D>, f: u32) -> bool {
    f < c.frames@.len() && c.frames@[f as int] is Some
}

/// The contract of `frame`: the frame in place `f`, and no other.
pub open(super) spec fn frame_post<D: Device>(c: &Core<D>, f: u32, r: &Frame<D::Buf>) -> bool {
    c.frames@[f as int] == Some(*r)
}

/// Frame `f` holds a page, and its buffer is not out for a device write. Then no `expect` in `buf` fails. What the
/// `as_ref` of the buffer does is up to its type.
pub open(super) spec fn in_memory<D: Device>(c: &Core<D>, f: u32) -> bool {
    live(c, f) && c.frames@[f as int].unwrap().buf is Some
}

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

// If `frame` loses its contract, Verus refuses this call. Without the call, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn frame_keeps_its_contract<D: Device>(c: &Core<D>, f: u32) -> (r: &Frame<D::Buf>)
    requires
        live(c, f),
    ensures
        frame_post(c, f, r),
{
    c.frame(f)
}

// The same for `buf`.
#[expect(dead_code, reason = "only Verus reads it")]
fn buf_keeps_its_contract<D: Device>(c: &Core<D>, f: u32) -> &[u8]
    requires
        in_memory(c, f),
{
    c.buf(f)
}

// The same for `check_entry`.
#[expect(dead_code, reason = "only Verus reads it")]
fn check_entry_keeps_its_contract<D: Device>(c: &Core<D>, key: &[u8], val: &[u8]) -> (r: Result<()>)
    requires
        entry_pre(c.psz, key, val),
    ensures
        entry_post(c.psz, key, val, r),
{
    c.check_entry(key, val)
}

} // verus!
