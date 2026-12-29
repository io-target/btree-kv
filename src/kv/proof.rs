//! What Verus proves about `Config::check`, `Layout::of`, the readers of the superblock and of a checkpoint's meta, and
//! the decisions of `Store` on plain numbers.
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
pub open(super) spec fn u32_in(b: Seq<u8>, at: int) -> u32 {
    vstd::bytes::spec_u32_from_le_bytes(seq![b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The number in the 8 bytes at `at`.
pub open(super) spec fn u64_in(b: Seq<u8>, at: int) -> u64 {
    vstd::bytes::spec_u64_from_le_bytes(
        seq![b[at], b[at + 1], b[at + 2], b[at + 3], b[at + 4], b[at + 5], b[at + 6], b[at + 7]],
    )
}

/// The contract of `u32_at`.
pub open(super) spec fn u32_post(b: &[u8], at: usize, r: u32) -> bool {
    r == u32_in(b@, at as int)
}

/// The contract of `u64_at`.
pub open(super) spec fn u64_post(b: &[u8], at: usize, r: u64) -> bool {
    r == u64_in(b@, at as int)
}

/// `after` is `before` with other bytes in the `n` bytes at `at` only. The last line says of each run of bytes after
/// them what the line before says of each byte: a checksum is taken of a run.
pub open(super) spec fn wrote(before: &[u8], after: &[u8], at: int, n: int) -> bool {
    &&& after.len() == before.len()
    &&& forall|i: int| 0 <= i < at || at + n <= i < before.len() ==> after[i] == before[i]
    &&& forall|i: int, j: int|
        at + n <= i <= j <= before.len() ==> #[trigger] after@.subrange(i, j) =~= before@.subrange(i, j)
}

/// The contract of `put_u32`: `u32_at` reads `v` there, and no other byte changed.
pub open(super) spec fn put_u32_post(before: &[u8], after: &[u8], at: usize, v: u32) -> bool {
    wrote(before, after, at as int, 4) && u32_in(after@, at as int) == v
}

/// The contract of `put_u64`: `u64_at` reads `v` there, and no other byte changed.
pub open(super) spec fn put_u64_post(before: &[u8], after: &[u8], at: usize, v: u64) -> bool {
    wrote(before, after, at as int, 8) && u64_in(after@, at as int) == v
}

/// `b` is a whole superblock: it has the magic, and its checksum fits the length it states, which is from `SB_LEN`
/// to the length of `b`.
pub open(super) spec fn whole(b: &[u8]) -> bool {
    &&& b.len() >= super::SB_LEN
    &&& super::SB_LEN <= u32_in(b@, 12) <= b.len()
    &&& u32_in(b@, 4) == super::SB_MAGIC
    &&& u32_in(b@, 0) == crate::io::trusted::crc_of(0, b@.subrange(4, u32_in(b@, 12) as int))
}

/// The contract of `superblock_whole`.
pub open(super) spec fn whole_post(b: &[u8], r: bool) -> bool {
    r == whole(b)
}

/// The superblock is of a store with these sizes and this layout.
pub open(super) spec fn states(b: Seq<u8>, cfg: super::Config, block_size: int, l: super::Layout) -> bool {
    &&& u32_in(b, 8) == super::SB_VERSION
    &&& b[80] == super::SB_CRC32C
    &&& u64_in(b, 16) == cfg.id
    &&& u32_in(b, 48) == block_size
    &&& u32_in(b, 52) == cfg.page_size
    &&& l.log == (u64_in(b, 56), u64_in(b, 64))
    &&& l.tree.0 == u64_in(b, 72)
}

/// The layout that the superblock gives on a device of shape `g`.
pub open(super) spec fn layout_in(b: Seq<u8>, g: Geometry) -> super::Layout {
    super::Layout { log: (u64_in(b, 56), u64_in(b, 64)), tree: (u64_in(b, 72), (g.blocks - u64_in(b, 72)) as u64) }
}

/// `read_superblock` takes the superblock: it uses no feature this code does not know, it is of a store with this
/// configuration on blocks of this size, and what it states lies on the device.
pub open(super) spec fn readable(b: Seq<u8>, g: Geometry, cfg: super::Config) -> bool {
    &&& states(b, cfg, g.block_size as int, layout_in(b, g))
    &&& u64_in(b, 32) & !super::SB_RO_COMPAT == 0
    &&& u64_in(b, 40) & !super::SB_INCOMPAT == 0
    &&& u64_in(b, 64) == cfg.log_blocks
    &&& super::SB_BLOCKS <= u64_in(b, 56)
    &&& u64_in(b, 56) + u64_in(b, 64) <= u64_in(b, 72) < g.blocks
}

/// The contract of `read_superblock`: `Ok` exactly for a superblock it takes, and then with the layout that one gives,
/// which keeps the rule for a new store.
pub open(super) spec fn read_post(b: &[u8], g: Geometry, cfg: super::Config, r: super::Result<super::Layout>) -> bool {
    match r {
        Ok(l) => readable(b@, g, cfg) && l == layout_in(b@, g) && fits(g, cfg, l),
        Err(_) => !readable(b@, g, cfg),
    }
}

/// What `superblock` needs: room, and sizes that fit their fields.
pub open(super) spec fn superblock_pre(b: &[u8], cfg: super::Config) -> bool {
    super::SB_LEN <= b.len() <= u32::MAX && cfg.page_size <= u32::MAX
}

/// The contract of `superblock`: `b` is a whole superblock with the feature bits this code knows, of a store with
/// this configuration and layout on blocks as long as `b`.
pub open(super) spec fn superblock_post(before: &[u8], b: &[u8], cfg: super::Config, l: super::Layout) -> bool {
    &&& b.len() == before.len()
    &&& whole(b)
    &&& states(b@, cfg, b.len() as int, l)
    &&& u64_in(b@, 32) == super::SB_RO_COMPAT
    &&& u64_in(b@, 40) == super::SB_INCOMPAT
}

/// What the meta of a checkpoint says.
pub open(super) spec fn meta_in(m: Seq<u8>) -> (Lsn, Position) {
    (u64_in(m, 0), Position { block: u64_in(m, 8), lsn: u64_in(m, 16), prev_crc: u32_in(m, 24) })
}

/// The contract of `encode_meta`.
pub open(super) spec fn meta_written(lsn: Lsn, pos: Position, r: [u8; 28]) -> bool {
    meta_in(r@) == (lsn, pos)
}

/// The contract of `decode_meta`: `Some` exactly for 28 bytes that start the log at an LSN from 1 to `MAX_START_LSN`,
/// and then with what they say.
pub open(super) spec fn meta_post(m: &[u8], r: Option<(Lsn, Position)>) -> bool {
    let whole = m.len() == 28 && 0 < meta_in(m@).1.lsn <= super::MAX_START_LSN;
    match r {
        Some(said) => whole && said == meta_in(m@),
        None => !whole,
    }
}

// If one of the readers loses its contract, Verus refuses these calls, which are the ones of `open`.
#[expect(dead_code, reason = "only Verus reads it")]
fn whole_then_read(b: &[u8], g: Geometry, cfg: super::Config) -> (r: super::Result<super::Layout>)
    ensures
        r matches Ok(l) ==> whole(b) && readable(b@, g, cfg) && fits(g, cfg, l),
{
    if super::superblock_whole(b) {
        super::read_superblock(b, g, cfg)
    } else {
        Err(super::Error::NotAStore("no superblock"))
    }
}

// `open` reads the meta from the device: if `decode_meta` asks for anything, Verus refuses this call.
#[expect(dead_code, reason = "only Verus reads it")]
fn decode_meta_takes_any_bytes(m: &[u8]) {
    let _said = super::decode_meta(m);
}

/// The feature bits this code writes are bits it knows.
proof fn known_bits_are_known()
    ensures
        super::SB_RO_COMPAT & !super::SB_RO_COMPAT == 0,
        super::SB_INCOMPAT & !super::SB_INCOMPAT == 0,
{
    assert(super::SB_RO_COMPAT & !super::SB_RO_COMPAT == 0) by (bit_vector);
    assert(super::SB_INCOMPAT & !super::SB_INCOMPAT == 0) by (bit_vector);
}

/// `open` finds the layout that `create` wrote: `create` takes it from `Layout::of` and writes it into a block of
/// the device, and `open` reads it as here.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_superblock_round_trips(b: &mut [u8], g: Geometry, cfg: super::Config) -> (r: super::Result<(super::Layout, super::Layout)>)
    requires
        old(b).len() == g.block_size,
        cfg.page_size <= u32::MAX,
    ensures
        r matches Ok((written, read)) ==> read == written,
{
    let lay = super::Layout::of(g, cfg)?;
    super::superblock(b, cfg, lay);
    proof {
        known_bits_are_known();
    }
    let _whole = super::superblock_whole(b);
    assert(_whole);
    match super::read_superblock(b, g, cfg) {
        Ok(read) => Ok((lay, read)),
        Err(_) => {
            assert(false);
            Err(super::Error::NotAStore("no superblock"))
        },
    }
}

/// `open` finds the LSN and the replay position that a checkpoint wrote. `checkpoint_now` writes no higher LSN.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_meta_round_trips(lsn: Lsn, pos: Position) -> (r: Option<(Lsn, Position)>)
    requires
        0 < pos.lsn <= super::MAX_START_LSN,
    ensures
        r == Some((lsn, pos)),
{
    let m = super::encode_meta(lsn, pos);
    super::decode_meta(&m)
}

/// What `replay_reaches` needs: the first LSN is 1, so no replay starts at 0. Then `start - 1` cannot wrap. `open` has
/// `start` from `decode_meta`, which refuses 0.
pub open(super) spec fn replay_pre(start: Lsn) -> bool {
    start >= 1
}

/// The contract of `replay_reaches`: no batch lies between the checkpoint and the start of the replay, and the log, once
/// it is read, does not end before the checkpoint.
pub open(super) spec fn replay_post(ckpt: Lsn, start: Lsn, last: Option<Lsn>, r: bool) -> bool {
    r == (start <= ckpt + 1 && (last matches Some(end) ==> ckpt <= end))
}

/// The contract of `never_fits`: no batch came after the checkpoint.
pub open(super) spec fn never_fits_post(checkpointed: Lsn, last: Lsn, r: bool) -> bool {
    r == (checkpointed == last)
}

/// The contract of `due`: `used` is `percent` of `total` or more, in numbers without a limit.
pub open(super) spec fn due_post(used: u64, total: u64, percent: u8, r: bool) -> bool {
    r == (used * 100 >= total * percent)
}

/// What `log_due` needs: no more blocks are free than the ring has.
pub open(super) spec fn log_pre(free: u64, total: u64) -> bool {
    free <= total
}

/// The product in `due` fits in a `u128`, for any numbers.
pub(super) proof fn share_fits(total: u64, percent: u8)
    ensures
        total * percent <= u128::MAX,
{
    assert(total * percent <= u64::MAX * u8::MAX) by (nonlinear_arith)
        requires
            total <= u64::MAX,
            percent <= u8::MAX,
    ;
}

/// The contracts on plain numbers, so that a slip in one shows here.
proof fn decision_examples() {
    assert(replay_post(5, 6, None, true));  // the batch after the checkpoint is the first
    assert(replay_post(5, 7, None, false));  // batch 6 is in neither
    assert(replay_post(5, 1, Some(5), true));  // the log ends with the checkpoint
    assert(replay_post(5, 1, Some(4), false));  // the log ends before it
    assert(due_post(50, 100, 50, true));
    assert(due_post(49, 100, 50, false));
    assert(due_post(u64::MAX, u64::MAX, 100, true));
}

// The checks of `open`, with the meta it reads from the device: if its contract allowed a start of 0, Verus
// would refuse the calls of `replay_reaches`.
#[expect(dead_code, reason = "only Verus reads it")]
fn meta_then_replay(m: &[u8], last: Lsn) -> (r: Option<(Lsn, Position)>)
    ensures
        r matches Some((ckpt, start)) ==> start.lsn <= ckpt + 1 && ckpt <= last,
{
    let (ckpt, start) = super::decode_meta(m)?;
    if !super::replay_reaches(ckpt, start.lsn, None) {
        return None;
    }
    if !super::replay_reaches(ckpt, start.lsn, Some(last)) {
        return None;
    }
    Some((ckpt, start))
}

// If one of the other decisions loses its contract, Verus refuses these calls.
#[expect(dead_code, reason = "only Verus reads it")]
fn decisions_keep_their_contracts(free: u64, total: u64, percent: u8, checkpointed: Lsn, last: Lsn) -> (r: (
    bool,
    bool,
    bool,
))
    requires
        free <= total,
    ensures
        due_post(free, total, percent, r.0),
        due_post((total - free) as u64, total, percent, r.1),
        never_fits_post(checkpointed, last, r.2),
{
    (super::due(free, total, percent), super::log_due(free, total, percent), super::never_fits(checkpointed, last))
}

} // verus!
