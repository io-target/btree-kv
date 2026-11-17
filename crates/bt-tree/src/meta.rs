//! What a checkpoint writes besides tree pages: the bitmap pages and the root slot.
//!
//! ```text
//! root slot (page 0 or 1):
//! 0 crc u32 | 4 magic u32 | 8 version u32 | 12 page_size u32 | 16 seq u64 | 24 root addr u64 | 32 root crc u32
//! 36 height u32 | 40 pages u64 | 48 bitmap addr u64 | 56 bitmap crc u32 | 60 bitmap pages u32 | 64 meta_len u32
//! 68 delta directory addr u64 | 76 delta directory crc u32 | 80 delta directory pages u32 | 84 meta
//! (version 1: the meta starts at 68 and there is no delta directory)
//!
//! bitmap page:
//! 0 crc u32 | 4 magic u32 | 8 self addr u64 | 16 next addr u64 | 24 next crc u32 | 28 len u32 | 32 bits
//! ```
//!
//! The checksum of a page is over its bytes from 4 to the end. The bitmap pages form a chain: the slot names the
//! first page and its checksum, each page names the next.

use crate::page::ChildRef;
use bt_io::crc32c;

const SLOT_MAGIC: u32 = 0x5352_5442; // "BTRS"
const BITS_MAGIC: u32 = 0x4d42_5442; // "BTBM"
/// Version 2 adds the delta directory. A version 1 slot has none.
const VERSION: u32 = 2;
const SLOT_HDR: usize = 84;
const BITS_HDR: usize = 32;
/// Longest caller meta a root slot carries.
pub const MAX_META: usize = 256;

fn u32_at(p: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(p[at..at + 4].try_into().unwrap())
}

fn u64_at(p: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(p[at..at + 8].try_into().unwrap())
}

fn seal(p: &mut [u8]) -> u32 {
    let crc = crc32c(0, &p[4..]);
    p[0..4].copy_from_slice(&crc.to_le_bytes());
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
    /// The first page of the delta directory, and how many there are. None in a version 1 slot.
    pub deltas: ChildRef,
    pub delta_pages: u32,
    /// Opaque bytes of the caller.
    pub meta: Vec<u8>,
}

impl Slot {
    /// Write the slot into the page `p`.
    pub fn encode(&self, p: &mut [u8]) {
        p.fill(0);
        p[4..8].copy_from_slice(&SLOT_MAGIC.to_le_bytes());
        p[8..12].copy_from_slice(&VERSION.to_le_bytes());
        let psz = p.len() as u32;
        p[12..16].copy_from_slice(&psz.to_le_bytes());
        p[16..24].copy_from_slice(&self.seq.to_le_bytes());
        p[24..32].copy_from_slice(&self.root.addr.to_le_bytes());
        p[32..36].copy_from_slice(&self.root.crc.to_le_bytes());
        p[36..40].copy_from_slice(&u32::from(self.height).to_le_bytes());
        p[40..48].copy_from_slice(&self.pages.to_le_bytes());
        p[48..56].copy_from_slice(&self.bitmap.addr.to_le_bytes());
        p[56..60].copy_from_slice(&self.bitmap.crc.to_le_bytes());
        p[60..64].copy_from_slice(&self.bitmap_pages.to_le_bytes());
        p[64..68].copy_from_slice(&(self.meta.len() as u32).to_le_bytes());
        p[68..76].copy_from_slice(&self.deltas.addr.to_le_bytes());
        p[76..80].copy_from_slice(&self.deltas.crc.to_le_bytes());
        p[80..84].copy_from_slice(&self.delta_pages.to_le_bytes());
        p[SLOT_HDR..SLOT_HDR + self.meta.len()].copy_from_slice(&self.meta);
        seal(p);
    }

    /// Read a slot. `None`: the page is not a whole, valid slot of a store with this page size.
    pub fn decode(p: &[u8]) -> Option<Slot> {
        let version = u32_at(p, 8);
        if u32_at(p, 0) != crc32c(0, &p[4..]) || u32_at(p, 4) != SLOT_MAGIC || !(1..=VERSION).contains(&version) {
            return None;
        }
        // a version 1 slot has no delta directory: its meta starts where the directory is now
        let (hdr, deltas, delta_pages) = if version == 1 {
            (68, ChildRef::default(), 0)
        } else {
            let deltas = ChildRef {
                addr: u64_at(p, 68),
                crc: u32_at(p, 76),
            };
            (SLOT_HDR, deltas, u32_at(p, 80))
        };
        let meta_len = u32_at(p, 64) as usize;
        let height = u8::try_from(u32_at(p, 36)).ok()?;
        if u32_at(p, 12) as usize != p.len() || meta_len > MAX_META || height == 0 {
            return None;
        }
        Some(Slot {
            seq: u64_at(p, 16),
            root: ChildRef {
                addr: u64_at(p, 24),
                crc: u32_at(p, 32),
            },
            height,
            pages: u64_at(p, 40),
            bitmap: ChildRef {
                addr: u64_at(p, 48),
                crc: u32_at(p, 56),
            },
            bitmap_pages: u32_at(p, 60),
            deltas,
            delta_pages,
            meta: p[hdr..hdr + meta_len].to_vec(),
        })
    }
}

/// Bytes of the bitmap one bitmap page of `psz` bytes holds.
pub(crate) fn bits_per_page(psz: usize) -> usize {
    psz - BITS_HDR
}

/// Write one page of the bitmap chain into `p` and return its checksum. `next`: the page after it (zero for the last).
pub(crate) fn encode_bits(p: &mut [u8], addr: u64, next: ChildRef, bits: &[u8]) -> u32 {
    p.fill(0);
    p[4..8].copy_from_slice(&BITS_MAGIC.to_le_bytes());
    p[8..16].copy_from_slice(&addr.to_le_bytes());
    p[16..24].copy_from_slice(&next.addr.to_le_bytes());
    p[24..28].copy_from_slice(&next.crc.to_le_bytes());
    p[28..32].copy_from_slice(&(bits.len() as u32).to_le_bytes());
    p[BITS_HDR..BITS_HDR + bits.len()].copy_from_slice(bits);
    seal(p)
}

/// Read the bitmap page that `named` names: its bits and the page after it. `None`: it is not that page.
pub(crate) fn decode_bits(p: &[u8], named: ChildRef) -> Option<(&[u8], ChildRef)> {
    let len = u32_at(p, 28) as usize;
    let ok = u32_at(p, 0) == crc32c(0, &p[4..])
        && u32_at(p, 0) == named.crc
        && u32_at(p, 4) == BITS_MAGIC
        && u64_at(p, 8) == named.addr
        && len <= bits_per_page(p.len());
    let next = ChildRef {
        addr: u64_at(p, 16),
        crc: u32_at(p, 24),
    };
    ok.then(|| (&p[BITS_HDR..BITS_HDR + len], next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_io::sim::Rng;

    fn slot() -> Slot {
        Slot {
            seq: 9,
            root: ChildRef { addr: 5, crc: 77 },
            height: 3,
            pages: 1000,
            bitmap: ChildRef { addr: 6, crc: 88 },
            bitmap_pages: 1,
            deltas: ChildRef { addr: 9, crc: 99 },
            delta_pages: 2,
            meta: b"caller meta".to_vec(),
        }
    }

    #[test]
    fn a_slot_round_trips() {
        let mut p = vec![0; 4096];
        slot().encode(&mut p);
        assert_eq!(Slot::decode(&p), Some(slot()));
        assert_eq!(Slot::decode(&vec![0; 4096]), None, "a page of zeroes is not a slot");
    }

    #[test]
    fn a_damaged_or_foreign_slot_is_refused_without_a_panic() {
        let mut p = vec![0; 4096];
        slot().encode(&mut p);
        assert_eq!(Slot::decode(&p[..2048]), None, "another page size");
        let mut rng = Rng::new(3);
        for _ in 0..3000 {
            let mut q = p.clone();
            let at = rng.below(80) as usize;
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
    fn a_version_1_slot_is_read_as_a_slot_without_delta_pages() {
        // a version 1 slot, written as version 1 wrote it: the meta right after the header of 68 bytes
        let mut p = vec![0; 4096];
        let s = slot();
        s.encode(&mut p);
        p[8..12].copy_from_slice(&1u32.to_le_bytes());
        p[68..100].fill(0);
        p[68..68 + s.meta.len()].copy_from_slice(&s.meta);
        seal(&mut p);
        let old = Slot::decode(&p).unwrap();
        assert_eq!((old.deltas, old.delta_pages), (ChildRef::default(), 0));
        assert_eq!((old.meta, old.root, old.seq), (s.meta, s.root, s.seq));
        p[8..12].copy_from_slice(&3u32.to_le_bytes());
        seal(&mut p);
        assert_eq!(Slot::decode(&p), None, "a slot of a later version is refused");
    }
}
