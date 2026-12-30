//! What a checkpoint writes besides tree pages: the bitmap pages and the root slot.
//!
//! ```text
//! root slot (page 0 or 1, and a copy in one of the last two pages), version 3:
//!   0 crc u32        |   4 magic u32      |   8 version u32      |  12 page_size u32
//!  16 seq u64        |  24 incompat u64
//!  32 root addr u64  |  40 root crc u32   |  44 height u32       |  48 pages u64
//!  56 bitmap addr u64        |  64 bitmap crc u32        |  68 bitmap pages u32
//!  72 change list addr u64   |  80 change list crc u32   |  84 change list pages u32
//!  88 delta directory addr u64 | 96 delta directory crc u32 | 100 delta directory pages u32
//! 104 meta_len u32   | 108 zero           | 128 meta
//!
//! chain page (bitmap, change list, delta directory):
//! 0 crc u32 | 4 magic u32 | 8 self addr u64 | 16 next addr u64 | 24 next crc u32 | 28 len u32 | 32 bytes
//!
//! entry of the delta directory:
//! 0 checkpoint u64 | 8 delta page addr u64 | 16 delta page crc u32
//! ```
//!
//! The checksum of a page is over its bytes from 4 to the end. The pages of a chain name each other: the slot names
//! the first page and its checksum, each page names the next.
//!
//! **The bitmap and its change lists.** The bitmap chain holds the whole bitmap as some checkpoint wrote it. The
//! change list chain holds what the checkpoints since then changed: runs of pages whose bits are turned over, 8
//! bytes each (`alloc::run`). The bitmap of the slot is the one after all of them; their order does not matter.
//!
//! **`incompat`** has a bit for each feature of the tree's format that a reader must know to read it. A slot with a
//! bit this code does not know is not a slot it can use. No bit is defined yet.

use crate::io::crc32c;
use crate::tree::page::ChildRef;
#[cfg(verus_only)]
use vstd::prelude::*;

#[cfg(feature = "verify")]
pub(super) mod proof;

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SLOT_MAGIC: u32 = 0x5352_5442; // "BTRS"
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const BITS_MAGIC: u32 = 0x4d42_5442; // "BTBM"
/// Version 3: the change lists of the bitmap, the feature bits, and room. Older slots are not read.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const VERSION: u32 = 3;
/// The feature bits this code knows.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const INCOMPAT_KNOWN: u64 = 0;
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
const SLOT_HDR: usize = 128;
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub(super) const BITS_HDR: usize = 32;
/// Longest caller meta a root slot carries.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub const MAX_META: usize = 256;
/// The highest checkpoint number: a checkpoint adds 1 to the one before it, and that must not overflow. A tree counts
/// from 1 and never gets there.
pub(super) const MAX_SEQ: u64 = u64::MAX - 1;
/// The fewest pages of a device: the two root slots and their copies, and room for a small tree to change.
pub(super) const MIN_PAGES: u64 = 10;
/// The most levels a root slot may state. A split leaves room in both halves, at every level, so each level more takes
/// a multiple of the puts: no tree gets near this. A slot that lies has room above it, in the `u8`, for the splits.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub(super) const MAX_HEIGHT: u8 = 128;
/// Bytes of one entry of the delta directory: checkpoint, address, checksum.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub(super) const DIR_ENTRY: usize = 20;

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(p, at, 4) ensures proof::u32_post(p, at, r)))]
pub(super) fn u32_at(p: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]])
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(p, at, 8) ensures proof::u64_post(p, at, r)))]
pub(super) fn u64_at(p: &[u8], at: usize) -> u64 {
    u64::from_le_bytes([
        p[at],
        p[at + 1],
        p[at + 2],
        p[at + 3],
        p[at + 4],
        p[at + 5],
        p[at + 6],
        p[at + 7],
    ])
}

/// A chain as the root slot names it: its first page, and how many there are.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(p, at, 16) ensures proof::chain_post(p, at, r)))]
fn chain_at(p: &[u8], at: usize) -> (ChildRef, u32) {
    let head = ChildRef {
        addr: u64_at(p, at),
        crc: u32_at(p, at + 8),
    };
    (head, u32_at(p, at + 12))
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(p), at, 4) ensures proof::put_u32_post(old(p), final(p), at, v)))]
pub(super) fn put_u32(p: &mut [u8], at: usize, v: u32) {
    p[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(p), at, 8) ensures proof::put_u64_post(old(p), final(p), at, v)))]
pub(super) fn put_u64(p: &mut [u8], at: usize, v: u64) {
    p[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// Write a chain as the root slot names it: what `chain_at` reads.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::holds(old(p), at, 16) ensures proof::put_chain_post(old(p), final(p), at, head, pages)))]
fn put_chain(p: &mut [u8], at: usize, head: ChildRef, pages: u32) {
    put_u64(p, at, head.addr);
    put_u32(p, at + 8, head.crc);
    put_u32(p, at + 12, pages);
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::holds(old(p), 0, 4) ensures proof::seal_post(old(p), final(p), r)))]
fn seal(p: &mut [u8]) -> u32 {
    let crc = crc32c(0, &p[4..]);
    put_u32(p, 0, crc);
    crc
}

/// What a root slot says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
    /// Counts checkpoints. The valid slot with the greater number is the current one.
    pub seq: u64,
    pub root: ChildRef,
    pub height: u8,
    /// Pages of the device when it was formatted.
    pub pages: u64,
    /// The first bitmap page, and how many there are.
    pub bitmap: ChildRef,
    pub bitmap_pages: u32,
    /// The newest page of the change lists written since that bitmap, and how many there are.
    pub changes: ChildRef,
    pub change_pages: u32,
    /// The first page of the delta directory, and how many there are.
    pub deltas: ChildRef,
    pub delta_pages: u32,
    /// Opaque bytes of the caller.
    pub meta: Vec<u8>,
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_verify)]
impl Slot {
    /// Whether this slot is of a later checkpoint than `other`.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::newer_post(self, other, r)))]
    pub(super) fn newer(&self, other: &Slot) -> bool {
        self.seq > other.seq
    }

    /// Whether this slot and `other` are of two checkpoints in a row, in either order.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::next_to_post(self, other, r)))]
    pub(super) fn next_to(&self, other: &Slot) -> bool {
        self.seq.abs_diff(other.seq) == 1
    }

    /// Whether the bitmap and its change lists can be as long as the slot says.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::bitmap_counts_post(self, r)))]
    pub(super) fn bitmap_counts_ok(&self) -> bool {
        u64::from(self.bitmap_pages) <= self.pages && self.change_pages <= self.bitmap_pages
    }

    /// Whether the delta directory can be as long as the slot says.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::delta_count_post(self, r)))]
    pub(super) fn delta_count_ok(&self) -> bool {
        u64::from(self.delta_pages) <= self.pages
    }

    /// Write the slot into the page `p`.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::encode_pre(self, old(p)) ensures proof::encode_post(self, old(p), final(p))))]
    pub fn encode(&self, p: &mut [u8]) {
        p.fill(0);
        put_u32(p, 4, SLOT_MAGIC);
        put_u32(p, 8, VERSION);
        put_u32(p, 12, p.len() as u32);
        put_u64(p, 16, self.seq);
        put_u64(p, 24, INCOMPAT_KNOWN);
        put_u64(p, 32, self.root.addr);
        put_u32(p, 40, self.root.crc);
        put_u32(p, 44, u32::from(self.height));
        put_u64(p, 48, self.pages);
        put_chain(p, 56, self.bitmap, self.bitmap_pages);
        put_chain(p, 72, self.changes, self.change_pages);
        put_chain(p, 88, self.deltas, self.delta_pages);
        put_u32(p, 104, self.meta.len() as u32);
        p[SLOT_HDR..SLOT_HDR + self.meta.len()].copy_from_slice(&self.meta);
        seal(p);
    }

    /// Read a slot. `None`: the page is not a whole, valid slot of a store with this page size.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::is_page(p) ensures proof::slot_post(p, r)))]
    pub fn decode(p: &[u8]) -> Option<Slot> {
        if u32_at(p, 0) != crc32c(0, &p[4..]) || u32_at(p, 4) != SLOT_MAGIC || u32_at(p, 8) != VERSION {
            return None;
        }
        // a feature this code does not know: the rest may mean something else
        if u64_at(p, 24) & !INCOMPAT_KNOWN != 0 {
            return None;
        }
        let meta_len = u32_at(p, 104) as usize;
        let height = u8::try_from(u32_at(p, 44)).ok()?;
        if u32_at(p, 12) as usize != p.len() || meta_len > MAX_META || height == 0 || height > MAX_HEIGHT {
            return None;
        }
        let (bitmap, bitmap_pages) = chain_at(p, 56);
        let (changes, change_pages) = chain_at(p, 72);
        let (deltas, delta_pages) = chain_at(p, 88);
        Some(Slot {
            seq: u64_at(p, 16),
            root: ChildRef {
                addr: u64_at(p, 32),
                crc: u32_at(p, 40),
            },
            height,
            pages: u64_at(p, 48),
            bitmap,
            bitmap_pages,
            changes,
            change_pages,
            deltas,
            delta_pages,
            meta: p[SLOT_HDR..SLOT_HDR + meta_len].to_vec(),
        })
    }
}

/// Bytes one page of a chain holds, in pages of `psz` bytes.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::has_header(psz) ensures proof::room_post(psz, r)))]
pub(crate) fn bits_per_page(psz: usize) -> usize {
    psz - BITS_HDR
}

/// Write one page of the bitmap chain into `p` and return its checksum. `next`: the page after it (zero for the last).
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::bits_pre(old(p), bits) ensures proof::bits_written(old(p), final(p), addr, next, bits, r)))]
pub(crate) fn encode_bits(p: &mut [u8], addr: u64, next: ChildRef, bits: &[u8]) -> u32 {
    p.fill(0);
    put_u32(p, 4, BITS_MAGIC);
    put_u64(p, 8, addr);
    put_u64(p, 16, next.addr);
    put_u32(p, 24, next.crc);
    put_u32(p, 28, bits.len() as u32);
    p[BITS_HDR..BITS_HDR + bits.len()].copy_from_slice(bits);
    seal(p)
}

/// Read the bitmap page that `named` names: its bits and the page after it. `None`: it is not that page.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires proof::is_page(p) ensures proof::bits_post(p, named, r)))]
pub(crate) fn decode_bits(p: &[u8], named: ChildRef) -> Option<(&[u8], ChildRef)> {
    let len = u32_at(p, 28) as usize;
    let ok = u32_at(p, 0) == crc32c(0, &p[4..])
        && u32_at(p, 0) == named.crc
        && u32_at(p, 4) == BITS_MAGIC
        && u64_at(p, 8) == named.addr
        && len <= bits_per_page(p.len());
    if !ok {
        return None;
    }
    let next = ChildRef {
        addr: u64_at(p, 16),
        crc: u32_at(p, 24),
    };
    Some((&p[BITS_HDR..BITS_HDR + len], next))
}

/// The page with the copy of the root slot in page `slot` (0 or 1), on a device of `pages` pages: one of the last two, so
/// that damage to one part of the device does not take both.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => requires slot < 2 <= pages ensures proof::copy_post(slot, pages, r)))]
pub(super) fn copy_of(slot: u64, pages: u64) -> u64 {
    pages - 2 + slot
}

/// Whether `addr` is a page of a tree of `pages` pages: below `pages`, and not a root slot or a copy of one.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::in_tree_post(addr, pages, r)))]
pub(super) fn in_tree(addr: u64, pages: u64) -> bool {
    addr >= 2 && addr < pages.saturating_sub(2)
}

/// Read the entry `e` of the delta directory of a tree of `pages` pages: the checkpoint of a delta page, and the page.
/// `None`: it is not a whole entry, or it names no page of the tree.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::dir_entry_post(e, pages, r)))]
pub(super) fn dir_entry(e: &[u8], pages: u64) -> Option<(u64, ChildRef)> {
    if e.len() != DIR_ENTRY {
        return None;
    }
    let at = ChildRef {
        addr: u64_at(e, 8),
        crc: u32_at(e, 16),
    };
    if !in_tree(at.addr, pages) {
        return None;
    }
    Some((u64_at(e, 0), at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::sim::Rng;

    fn slot() -> Slot {
        Slot {
            seq: 9,
            root: ChildRef { addr: 5, crc: 77 },
            height: 3,
            pages: 1000,
            bitmap: ChildRef { addr: 6, crc: 88 },
            bitmap_pages: 1,
            changes: ChildRef { addr: 7, crc: 66 },
            change_pages: 4,
            deltas: ChildRef { addr: 9, crc: 99 },
            delta_pages: 2,
            meta: b"caller meta".to_vec(),
        }
    }

    #[test]
    fn numbers_are_little_endian() {
        let p = [0, 1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(u32_at(&p, 1), 0x0403_0201);
        assert_eq!(u64_at(&p, 1), 0x0807_0605_0403_0201);
    }

    #[test]
    fn a_slot_round_trips() {
        let mut p = vec![0; 4096];
        slot().encode(&mut p);
        assert_eq!(Slot::decode(&p), Some(slot()));
        assert_eq!(Slot::decode(&vec![0; 4096]), None, "a page of zeroes is not a slot");
    }

    #[test]
    fn a_height_that_no_tree_has_is_refused() {
        let mut p = vec![0; 4096];
        for height in 0..=u8::MAX {
            let slot = Slot { height, ..slot() };
            slot.encode(&mut p);
            assert_eq!(Slot::decode(&p), (1..=MAX_HEIGHT).contains(&height).then_some(slot));
        }
    }

    #[test]
    fn a_damaged_or_foreign_slot_is_refused_without_a_panic() {
        let mut p = vec![0; 4096];
        slot().encode(&mut p);
        assert_eq!(Slot::decode(&p[..2048]), None, "another page size");
        let mut rng = Rng::new(3);
        for _ in 0..3000 {
            let mut q = p.clone();
            let at = rng.below(SLOT_HDR as u64 + 16) as usize;
            q[at] = rng.u64() as u8;
            if q != p {
                // fix the checksum so that the other checks are reached
                let crc = crc32c(0, &q[4..]);
                q[0..4].copy_from_slice(&crc.to_le_bytes());
                let _ = Slot::decode(&q);
            }
        }
    }

    #[test]
    fn a_bitmap_page_is_accepted_only_as_the_page_that_was_named() {
        let mut p = vec![0; 4096];
        let next = ChildRef { addr: 12, crc: 3 };
        let crc = encode_bits(&mut p, 11, next, &[0xaa; 100]);
        let named = ChildRef { addr: 11, crc };
        assert_eq!(decode_bits(&p, named), Some((&[0xaa; 100][..], next)));
        assert_eq!(decode_bits(&p, ChildRef { addr: 10, crc }), None, "another address");
        assert_eq!(
            decode_bits(&p, ChildRef { addr: 11, crc: crc + 1 }),
            None,
            "another version"
        );
        p[40] ^= 1;
        assert_eq!(decode_bits(&p, named), None, "damaged");
    }

    #[test]
    fn a_slot_of_another_version_or_with_an_unknown_feature_is_refused() {
        let mut p = vec![0; 4096];
        slot().encode(&mut p);
        for version in [1u32, 2, 4] {
            let mut q = p.clone();
            q[8..12].copy_from_slice(&version.to_le_bytes());
            seal(&mut q);
            assert_eq!(Slot::decode(&q), None, "version {version}");
        }
        for bit in [0, 17, 63] {
            let mut q = p.clone();
            q[24..32].copy_from_slice(&(1u64 << bit).to_le_bytes());
            seal(&mut q);
            assert_eq!(Slot::decode(&q), None, "feature bit {bit}");
        }
        // the room after the header means nothing
        p[108..128].fill(0xff);
        seal(&mut p);
        assert_eq!(Slot::decode(&p), Some(slot()));
    }
}
