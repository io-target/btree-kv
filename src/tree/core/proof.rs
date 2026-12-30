//! What Verus proves about the steps of the tree: so far, that it reads [`Core`] at all, and the small
//! functions on its plain numbers.
//! Only the feature `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts:
//! a plain build erases them.

use vstd::prelude::*;

use super::{Base, Chain, Ckpt, Core, Dead, DeltaPage, Frame, Hop};
use crate::io::Device;
use crate::tree::Result;
// stable Rust, which only checks that this file compiles, does not see the spec functions of another file, and
// erases the text that names these numbers
#[cfg(verus_only)]
use crate::tree::{
    alloc::proof as alloc,
    meta::{BITS_HDR, DIR_ENTRY},
    page::proof::{max_entry_pre, max_key_of},
    page::{HDR, MAX_PAGE, MIN_PAGE},
};

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. A frame keeps its fields visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExFrame<B>(Frame<B>);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExBase(Base);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExPageState(super::PageState);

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

/// What holds of the three numbers that `Core::with` sets, and that nothing changes after it: the page size is one
/// that `blocks_per_page` accepts, a page has at least one block, and the block of every page is a `u64`.
pub open(super) spec fn numbers_ok(psz: int, bpp: int, pages: int) -> bool {
    &&& MIN_PAGE <= psz <= MAX_PAGE
    &&& bpp >= 1
    &&& pages * bpp <= u64::MAX
}

/// The invariant of the numbers of `Core`.
pub open(super) spec fn sized<D: Device>(c: &Core<D>) -> bool {
    numbers_ok(c.psz as int, c.bpp as int, c.pages as int)
}

/// `Core::with` sets the page size `psz`, the blocks of a page `psz / bs` and the pages `blocks / (psz / bs)`, for a
/// device of `blocks` blocks of `bs` bytes. `requires` is what `blocks_per_page` checks before. That the two functions
/// do this is read, not proved: they have no contract.
proof fn with_sets_good_numbers(psz: usize, bs: u32, blocks: u64)
    requires
        MIN_PAGE <= psz <= MAX_PAGE,
        bs > 0,
        psz as int % bs as int == 0,
    ensures
        numbers_ok(psz as int, psz as int / bs as int, blocks as int / (psz as int / bs as int)),
{
    let (p, b) = (psz as int, bs as int);
    assert(p / b >= 1) by (nonlinear_arith)
        requires
            p % b == 0,
            b > 0,
            p > 0,
    ;
    let bpp = p / b;
    assert((blocks as int / bpp) * bpp <= blocks) by (nonlinear_arith)
        requires
            bpp >= 1,
            blocks >= 0,
    ;
}

/// What `block_of` needs: the product is a `u64`. `a_page_has_a_block` shows it for every page of the device.
pub open(super) spec fn block_pre<D: Device>(c: &Core<D>, addr: u64) -> bool {
    addr * c.bpp <= u64::MAX
}

pub open(super) spec fn block_post<D: Device>(c: &Core<D>, addr: u64, r: u64) -> bool {
    r == addr * c.bpp
}

proof fn a_page_has_a_block<D: Device>(c: &Core<D>, addr: u64)
    requires
        sized(c),
        addr < c.pages,
    ensures
        block_pre(c, addr),
{
    assert(addr * c.bpp <= c.pages * c.bpp) by (nonlinear_arith)
        requires
            addr < c.pages,
    ;
}

/// A third of the bytes of a page after its header.
pub open(super) spec fn thin_post<D: Device>(c: &Core<D>, r: usize) -> bool {
    r == (c.psz - HDR) / 3
}

/// The most whole entries that the room of a page holds, in bytes. At least one: the callers divide by it.
pub open(super) spec fn dir_page_post<D: Device>(c: &Core<D>, r: usize) -> bool {
    r == (c.psz - BITS_HDR) / DIR_ENTRY as int * DIR_ENTRY && r >= DIR_ENTRY
}

// Uses each contract. Without these calls Verus would say nothing if a function lost its attribute line: it would only
// verify less.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn the_numbers_keep_their_contracts<D: Device>(c: &Core<D>, addr: u64)
    requires
        sized(c),
        addr < c.pages,
        bitmap_ok(c),
{
    let (height, seq, meta, psz) = (c.height(), c.seq(), c.meta(), c.page_size());
    assert(height == c.height && seq == c.seq && meta@ == c.meta@ && psz == c.psz);
    let (began, dead, skipped, stats) = (c.checkpoint_began(), c.has_dead(), c.fold_skipped(), c.delta_stats());
    assert(began == c.ckpt is Some && dead == (c.dead.len() > 0) && skipped == c.fold_skipped);
    assert(stats == (c.dpages.len(), c.chain_bytes));
    let free = c.free_pages();
    assert(alloc::free_post(c.alloc, free));
    proof!(a_page_has_a_block(c, addr));
    let (block, thin) = (c.block_of(addr), c.thin());
    let dir = c.dir_page_bytes();
    assert(dir == (c.psz - BITS_HDR) / DIR_ENTRY as int * DIR_ENTRY && dir > 0);
    assert(block == addr * c.bpp && thin == (c.psz - HDR) / 3);
}

} // verus!
