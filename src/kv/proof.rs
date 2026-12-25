//! What Verus proves about `Config::check`, `Layout::of` and the readers of the superblock and of a checkpoint's meta.
//! Only the feature `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts: a
//! plain build erases them.

use crate::io::Geometry;
use crate::wal::{Lsn, Position};
use vstd::prelude::*;

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. Their fields stay visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExConfig(super::Config);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExError(super::Error);

#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExLayout(super::Layout);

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

/// The superblock and its copy, the log and the tree lie in this order on a device of shape `g`, none over another,
/// and the tree has a block at least and ends where the device ends. `create` and `open` are both held to it.
pub open(super) spec fn fits(g: Geometry, cfg: super::Config, l: super::Layout) -> bool {
    &&& super::SB_BLOCKS <= l.log.0
    &&& l.log.1 == cfg.log_blocks
    &&& l.log.0 + l.log.1 <= l.tree.0
    &&& l.tree.1 >= 1
    &&& l.tree.0 + l.tree.1 == g.blocks
}

/// A block holds the superblock, and a page is a whole number of blocks.
pub open(super) spec fn sizes_fit(g: Geometry, cfg: super::Config) -> bool {
    &&& g.block_size >= super::SB_LEN
    &&& cfg.page_size as int % g.block_size as int == 0
}

/// The contract of `Layout::of`.
pub open(super) spec fn of_post(g: Geometry, cfg: super::Config, r: super::Result<super::Layout>) -> bool {
    r matches Ok(l) ==> fits(g, cfg, l) && sizes_fit(g, cfg)
}

/// The contract on plain numbers, so that a slip in it shows here: 100 blocks of 512 bytes, a log of 10.
proof fn layout_examples(cfg: super::Config)
    requires
        cfg.log_blocks == 10,
        cfg.page_size == 1024,
{
    let g = Geometry { block_size: 512, blocks: 100, max_transfer: 8 };
    assert(fits(g, cfg, super::Layout { log: (2, 10), tree: (12, 88) }));
    assert(!fits(g, cfg, super::Layout { log: (1, 10), tree: (12, 88) }));  // over the superblock's copy
    assert(!fits(g, cfg, super::Layout { log: (2, 10), tree: (11, 88) }));  // the tree over the log
    assert(!fits(g, cfg, super::Layout { log: (2, 10), tree: (12, 89) }));  // past the end
    assert(!fits(g, cfg, super::Layout { log: (2, 10), tree: (12, 87) }));  // a block left over
    assert(!fits(g, cfg, super::Layout { log: (2, 10), tree: (100, 0) }));  // no tree
    assert(sizes_fit(g, cfg));
    assert(!sizes_fit(Geometry { block_size: 64, ..g }, cfg));  // too small for the superblock
    assert(!sizes_fit(Geometry { block_size: 4096, ..g }, cfg));  // larger than a page
}

// If `of` loses its contract, Verus refuses this call. Without the call, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn of_keeps_its_contract(g: Geometry, cfg: super::Config) -> (r: super::Result<super::Layout>)
    ensures
        of_post(g, cfg, r),
{
    super::Layout::of(g, cfg)
}

/// `n` bytes at `at` lie inside `b`.
pub open(super) spec fn holds(b: &[u8], at: usize, n: int) -> bool {
    at + n <= b.len()
}

/// The number in the 4 bytes at `at`.
pub open(super) spec fn u32_in(b: &[u8], at: int) -> u32 {
    vstd::bytes::spec_u32_from_le_bytes(seq![b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The number in the 8 bytes at `at`.
pub open(super) spec fn u64_in(b: &[u8], at: int) -> u64 {
    vstd::bytes::spec_u64_from_le_bytes(
        seq![b[at], b[at + 1], b[at + 2], b[at + 3], b[at + 4], b[at + 5], b[at + 6], b[at + 7]],
    )
}

/// The contract of `u32_at`.
pub open(super) spec fn u32_post(b: &[u8], at: usize, r: u32) -> bool {
    r == u32_in(b, at as int)
}

/// The contract of `u64_at`.
pub open(super) spec fn u64_post(b: &[u8], at: usize, r: u64) -> bool {
    r == u64_in(b, at as int)
}

/// `b` has room for a superblock, and the length it states is from `SB_LEN` to the length of `b`.
pub open(super) spec fn whole(b: &[u8]) -> bool {
    b.len() >= super::SB_LEN && super::SB_LEN <= u32_in(b, 12) <= b.len()
}

/// The contract of `superblock_whole`. Nothing is said about the magic and the checksum.
pub open(super) spec fn whole_post(b: &[u8], r: bool) -> bool {
    r ==> whole(b)
}

/// The contract of `read_superblock`: the rule for a new store, whatever the bytes say.
pub open(super) spec fn read_post(g: Geometry, cfg: super::Config, r: super::Result<super::Layout>) -> bool {
    r matches Ok(l) ==> fits(g, cfg, l)
}

/// The contract of `decode_meta`: `Some` exactly for 28 bytes that start the log at an LSN from 1 to `MAX_START_LSN`,
/// and then with the LSN they state.
pub open(super) spec fn meta_post(m: &[u8], r: Option<(Lsn, Position)>) -> bool {
    &&& r is Some <==> m.len() == 28 && 0 < u64_in(m, 16) <= super::MAX_START_LSN
    &&& r matches Some((_, pos)) ==> pos.lsn == u64_in(m, 16)
}

// If one of the readers loses its contract, Verus refuses these calls, which are the ones of `open`.
#[expect(dead_code, reason = "only Verus reads it")]
fn whole_then_read(b: &[u8], g: Geometry, cfg: super::Config) -> (r: super::Result<super::Layout>)
    ensures
        r is Ok ==> whole(b),
        read_post(g, cfg, r),
{
    if super::superblock_whole(b) {
        super::read_superblock(b, g, cfg)
    } else {
        Err(super::Error::NotAStore("no superblock"))
    }
}

#[expect(dead_code, reason = "only Verus reads it")]
fn decode_meta_keeps_its_contract(m: &[u8]) -> (r: Option<(Lsn, Position)>)
    ensures
        meta_post(m, r),
{
    super::decode_meta(m)
}

} // verus!
