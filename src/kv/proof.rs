//! What Verus proves about `Config::check`. Only the feature `verify` compiles this file, and only
//! `cargo verus verify --features verify` reads the contract: a plain build erases it.

use vstd::prelude::*;

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. Their fields stay visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExConfig(super::Config);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExError(super::Error);

/// The shares that start a checkpoint are in their ranges.
pub open(super) spec fn usable(c: super::Config) -> bool {
    &&& 1 <= c.checkpoint_log_percent <= 100
    &&& 1 <= c.checkpoint_dirty_percent <= 100int / super::DIRTY_LIMIT as int
}

/// The contract of `check`: `Ok` exactly when the settings are usable.
pub open(super) spec fn check_post(c: super::Config, r: super::Result<()>) -> bool {
    r is Ok <==> usable(c)
}

/// The contract on plain numbers. The error text of `check` and the docs of `Config` say 50 too, and Verus does not
/// read them: when another `DIRTY_LIMIT` fails this proof, change them with it.
proof fn examples(c: super::Config) {
    let shares = |log: u8, dirty: u8|
        super::Config { checkpoint_log_percent: log, checkpoint_dirty_percent: dirty, ..c };
    assert(usable(shares(1, 1)));
    assert(usable(shares(100, 50)));
    assert(!usable(shares(0, 25)));
    assert(!usable(shares(101, 25)));
    assert(!usable(shares(50, 0)));
    assert(!usable(shares(50, 51)));
}

// If `check` loses its contract, Verus refuses this call. Without the call, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn check_keeps_its_contract(c: super::Config) -> (r: super::Result<()>)
    ensures
        check_post(c, r),
{
    c.check()
}

} // verus!
