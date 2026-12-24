//! What Verus proves about [`Geometry::check`](super::Geometry::check). Only the feature `verify` compiles this
//! file, and only `cargo verus verify --features verify` reads the contract: a plain build erases it.

use vstd::prelude::*;

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. Their fields stay visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExGeometry(super::Geometry);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExError(super::Error);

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

// If `check` loses its contract, Verus refuses this call. Without the call, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn check_keeps_its_contract(g: super::Geometry, block: u64, len: usize) -> (r: super::Result<u32>)
    ensures
        check_post(g, block, len, r),
{
    g.check(block, len)
}

} // verus!
