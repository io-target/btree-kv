//! What Verus proves about [`Geometry`](super::Geometry). Only the feature `verify` compiles this file, and only
//! `cargo verus verify --features verify` reads the contracts: a plain build erases them.

use vstd::prelude::*;

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. Their fields stay visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExGeometry(super::Geometry);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExError(super::Error);

// The same for a trait. Verus takes it that a member returns for every input: a caller's `as_ref` or `alloc` that
// panics is outside the proofs.
#[verifier::external_trait_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub trait ExIoBuf: AsRef<[u8]> + AsMut<[u8]> + 'static {
    type ExternalTraitSpecificationFor: super::IoBuf;
}

/// The bytes of a buffer, and what is trusted of them. It is all the proofs know of a caller's buffer type.
///
/// `AsRef` and `AsMut` are declared here because every layer may name `io`, and a trait can be declared once only.
/// Their bound must be the one `std` gives them, and only the Rust of Verus can name it: so the module is for Verus
/// only.
#[cfg(verus_only)]
pub mod buf {
    use super::super::IoBuf;
    use vstd::prelude::*;

    // The contract of `as_ref` says something only of a type for which `obeys_as_ref_spec` holds, as `vstd` does it
    // for `Borrow`. Nothing says that it holds of a type, but `io_buf_keeps_its_bytes` of an `IoBuf`.
    #[verifier::external_trait_specification]
    #[verifier::external_trait_extension(AsRefSpec via AsRefSpecImpl)]
    pub trait ExAsRef<T: core::marker::PointeeSized>: core::marker::PointeeSized {
        type ExternalTraitSpecificationFor: AsRef<T>;

        spec fn obeys_as_ref_spec() -> bool;

        spec fn as_ref_spec(&self) -> &T;

        fn as_ref(&self) -> (r: &T)
            ensures
                Self::obeys_as_ref_spec() ==> r == self.as_ref_spec(),
        ;
    }

    // The same for `as_mut`. `as_mut_spec` gets the two borrows whole, because `old` and `final` do not take a type
    // with the bound of `std`.
    #[verifier::external_trait_specification]
    #[verifier::external_trait_extension(AsMutSpec via AsMutSpecImpl)]
    pub trait ExAsMut<T: core::marker::PointeeSized>: core::marker::PointeeSized {
        type ExternalTraitSpecificationFor: AsMut<T>;

        spec fn obeys_as_mut_spec() -> bool;

        spec fn as_mut_spec(this: &mut Self, r: &mut T) -> bool;

        fn as_mut(&mut self) -> (r: &mut T)
            ensures
                Self::obeys_as_mut_spec() ==> Self::as_mut_spec(self, r),
        ;
    }

    /// The bytes of a buffer: what `as_ref` gives.
    pub open spec fn bytes<B: IoBuf>(b: &B) -> Seq<u8> {
        <B as AsRefSpec<[u8]>>::as_ref_spec(b)@
    }

    /// The buffer type `B` keeps the rule of `IoBuf`: `as_ref` gives `bytes`, `as_mut` gives the same bytes, and what
    /// is written through `as_mut` is `bytes` afterwards.
    #[verifier::prophetic]
    pub open spec fn kept<B: IoBuf>() -> bool {
        &&& <B as AsRefSpec<[u8]>>::obeys_as_ref_spec()
        &&& <B as AsMutSpec<[u8]>>::obeys_as_mut_spec()
        &&& forall|b: &mut B, r: &mut [u8]| #[trigger]
            <B as AsMutSpec<[u8]>>::as_mut_spec(b, r) ==> r@ == bytes(&*b) && final(r)@ == bytes(&*final(b))
    }

    /// Trusted: every buffer type keeps the rule that the documentation of `IoBuf` states for whoever implements it. It
    /// is true of a type that keeps the rule: its bytes change only by a write through its own `as_mut`, so they are a
    /// function of the buffer, as `bytes` says. `Vec<u8>` keeps it with `bytes(v) == v@`, as `vstd` says of its
    /// `as_ref`. The fields of a type that only points to its bytes must stay hidden from the proofs.
    pub axiom fn io_buf_keeps_its_bytes<B: IoBuf>()
        ensures
            kept::<B>(),
    ;

    // What the rule gives: `as_ref` after a write through `as_mut` has the byte that was written, and the others as they
    // were. If `as_ref` or `as_mut` loses its contract, Verus refuses this.
    #[expect(dead_code, reason = "only Verus reads it")]
    fn a_write_is_read_back<B: IoBuf>(mut b: B)
        requires
            bytes(&b).len() > 0,
    {
        proof!(io_buf_keeps_its_bytes::<B>());
        let ghost was = bytes(&b);
        b.as_mut()[0] = 7;
        let now = b.as_ref();
        assert(now@ == was.update(0, 7));
    }

}

// Only the members that do not wait: Verus cannot read an `async fn` of a trait.
#[verifier::external_trait_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub trait ExDevice {
    type ExternalTraitSpecificationFor: super::Device;

    type Buf: super::IoBuf;

    fn geometry(&self) -> super::Geometry;

    fn alloc(&self, len: usize) -> Self::Buf;

    fn alloc_for_read(&self, len: usize) -> Self::Buf;
}

/// The number of blocks in `len` bytes, when it is a whole number.
pub open spec fn blocks_of(g: super::Geometry, len: usize) -> int {
    len as int / g.block_size as int
}

/// A transfer of `len` bytes at `block` is allowed on a device of shape `g`.
pub open spec fn allowed(g: super::Geometry, block: u64, len: usize) -> bool {
    &&& len > 0
    &&& g.block_size > 0
    &&& len as int % g.block_size as int == 0
    &&& blocks_of(g, len) <= g.max_transfer
    &&& block + blocks_of(g, len) <= g.blocks
}

/// The contract of `check`: `Ok` exactly when the transfer is allowed, and then with its number of blocks.
pub open spec fn check_post(g: super::Geometry, block: u64, len: usize, r: super::Result<u32>) -> bool {
    match r {
        Ok(n) => allowed(g, block, len) && n == blocks_of(g, len),
        Err(_) => !allowed(g, block, len),
    }
}

/// The contract of `check_region`: `Ok` exactly when the region ends inside the device. The sum is a plain number, so it
/// cannot wrap.
pub open spec fn region_post(g: super::Geometry, start: u64, blocks: u64, r: super::Result<()>) -> bool {
    r is Ok <==> start + blocks <= g.blocks
}

/// The contract on plain numbers, so that a slip in `allowed` shows here: 512-byte blocks, 100 of them, 8 at a time.
proof fn examples() {
    let g = super::Geometry { block_size: 512, blocks: 100, max_transfer: 8 };
    assert(allowed(g, 98, 1024));  // the last two blocks
    assert(!allowed(g, 99, 1024));  // one block past the end
    assert(allowed(g, 0, 4096));  // max_transfer blocks
    assert(!allowed(g, 0, 4608));  // one more
    assert(!allowed(g, 0, 0));
    assert(!allowed(g, 0, 100));  // not whole blocks
    assert(!allowed(super::Geometry { block_size: 0, ..g }, 0, 512));
    // at the top of u64, where `block + count` could wrap
    let top = super::Geometry { blocks: u64::MAX, ..g };
    assert(allowed(top, (u64::MAX - 1) as u64, 512));
    assert(!allowed(top, u64::MAX, 512));
}

/// The same for a region: the end of the device, an empty region there, one block past it, and a sum beyond u64.
proof fn region_examples() {
    let g = super::Geometry { block_size: 512, blocks: 100, max_transfer: 8 };
    let past = super::Error::OutOfRange { block: 0, blocks: 0 };
    assert(region_post(g, 8, 92, Ok(())) && !region_post(g, 8, 92, Err(past)));
    assert(region_post(g, 100, 0, Ok(())));
    assert(!region_post(g, 99, 2, Ok(())) && region_post(g, 99, 2, Err(past)));
    assert(!region_post(super::Geometry { blocks: u64::MAX, ..g }, u64::MAX, 1, Ok(())));
}

// If `check` loses its contract, Verus refuses this call. Without the call, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn check_keeps_its_contract(g: super::Geometry, block: u64, len: usize) -> (r: super::Result<u32>)
    ensures
        check_post(g, block, len, r),
{
    g.check(block, len)
}

// The same for `check_region`.
#[expect(dead_code, reason = "only Verus reads it")]
fn check_region_keeps_its_contract(g: super::Geometry, start: u64, blocks: u64) -> (r: super::Result<()>)
    ensures
        region_post(g, start, blocks, r),
{
    g.check_region(start, blocks)
}

} // verus!
