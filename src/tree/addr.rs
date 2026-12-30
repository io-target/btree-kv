//! Hash maps keyed by a page address.
//!
//! The default hasher of `std` is made to resist chosen keys, and costs more than the rest of a lookup. Page
//! addresses come from the tree's own allocator, not from a caller, so one multiplication is enough here.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
mod proof;

/// Multiplies the address by a large odd number and folds the high half into the low half, so that both the bucket
/// (low bits) and the tag (high bits) of the table depend on every bit of the address.
#[cfg_attr(feature = "verify", verus_verify)]
#[derive(Debug, Default, Clone, Copy)]
pub struct AddrHasher(u64);

#[cfg_attr(feature = "verify", verus_verify)]
impl Hasher for AddrHasher {
    #[cfg_attr(feature = "verify", verus_spec(ensures proof::write_u64_post(*old(self), x, *final(self))))]
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0 ^ x).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    #[cfg_attr(feature = "verify", verus_spec())]
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::finish_post(*self, r)))]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

pub type AddrMap<V> = HashMap<u64, V, BuildHasherDefault<AddrHasher>>;
pub type AddrSet = HashSet<u64, BuildHasherDefault<AddrHasher>>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::BuildHasher;

    #[test]
    fn addresses_one_page_apart_spread_over_buckets_and_tags() {
        let build = BuildHasherDefault::<AddrHasher>::default();
        let (mut low, mut high) = (HashSet::new(), HashSet::new());
        for page in 0..4096u64 {
            let h = build.hash_one(page * 8192);
            low.insert(h & 0xfff);
            high.insert(h >> 57);
        }
        // a hash that kept the address as it is would give one bucket and one tag
        assert!(low.len() > 2000, "{} buckets", low.len());
        assert_eq!(high.len(), 128);
    }

    #[test]
    fn a_map_by_address_works_as_a_map() {
        let mut map = AddrMap::default();
        for page in 0..1000u64 {
            map.insert(page * 8192, page);
        }
        assert_eq!(map.len(), 1000);
        assert_eq!(map.get(&(77 * 8192)), Some(&77));
        assert_eq!(map.remove(&(77 * 8192)), Some(77));
        assert_eq!(map.get(&(77 * 8192)), None);
    }
}
