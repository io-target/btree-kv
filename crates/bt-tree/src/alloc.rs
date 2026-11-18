//! Which pages of the device are in use: one bit per page, kept in memory.

/// A set of page addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bitmap {
    words: Vec<u64>,
    pages: u64,
    used: u64,
    /// Where the next search starts.
    hint: u64,
}

/// Longest run of pages one entry of a change list names.
const MAX_RUN: u64 = 1 << 16;
const RUN_ADDR: u64 = (1 << 48) - 1;

/// A run of `len` pages from `addr` as the 8 bytes of a change list: the address in the low 48 bits, the length
/// less one above them.
fn run(addr: u64, len: u64) -> u64 {
    debug_assert!(addr <= RUN_ADDR && (1..=MAX_RUN).contains(&len));
    addr | (len - 1) << 48
}

/// The address and the length that [`run`] packed.
pub(crate) fn unpack_run(run: u64) -> (u64, u64) {
    (run & RUN_ADDR, (run >> 48) + 1)
}

impl Bitmap {
    /// A map of `pages` pages, none in use.
    pub fn new(pages: u64) -> Bitmap {
        Bitmap {
            words: vec![0; pages.div_ceil(64) as usize],
            pages,
            used: 0,
            hint: 0,
        }
    }

    pub fn pages(&self) -> u64 {
        self.pages
    }

    pub fn free(&self) -> u64 {
        self.pages - self.used
    }

    pub fn is_set(&self, addr: u64) -> bool {
        addr < self.pages && self.words[(addr / 64) as usize] >> (addr % 64) & 1 == 1
    }

    pub fn set(&mut self, addr: u64) {
        assert!(!self.is_set(addr) && addr < self.pages, "page {addr} is in use");
        self.words[(addr / 64) as usize] |= 1 << (addr % 64);
        self.used += 1;
    }

    pub fn clear(&mut self, addr: u64) {
        assert!(self.is_set(addr), "page {addr} is not in use");
        self.words[(addr / 64) as usize] &= !(1 << (addr % 64));
        self.used -= 1;
    }

    /// Turn the bits of `len` pages from `addr` over. `false`: they are not all pages of the map, and nothing changed.
    pub fn toggle(&mut self, addr: u64, len: u64) -> bool {
        let Some(end) = addr.checked_add(len).filter(|&end| end <= self.pages) else {
            return false;
        };
        for a in addr..end {
            let (word, bit) = (&mut self.words[(a / 64) as usize], 1 << (a % 64));
            *word ^= bit;
            if *word & bit == 0 {
                self.used -= 1;
            } else {
                self.used += 1;
            }
        }
        true
    }

    /// Where this map and `other`, a map of the same pages, differ: runs of pages, each as [`run`] packs it.
    /// Toggling them in either map gives the other.
    pub fn diff(&self, other: &Bitmap) -> Vec<u64> {
        debug_assert_eq!(self.pages, other.pages);
        let mut runs = Vec::new();
        // the run that is open: its first page and its length
        let (mut start, mut len) = (0, 0);
        for (i, (a, b)) in self.words.iter().zip(&other.words).enumerate() {
            let mut x = a ^ b;
            while x != 0 {
                let addr = i as u64 * 64 + u64::from(x.trailing_zeros());
                x &= x - 1;
                if len > 0 && addr == start + len && len < MAX_RUN {
                    len += 1;
                } else {
                    if len > 0 {
                        runs.push(run(start, len));
                    }
                    (start, len) = (addr, 1);
                }
            }
        }
        if len > 0 {
            runs.push(run(start, len));
        }
        runs
    }

    /// Take a free page. `None`: there is none.
    pub fn alloc(&mut self) -> Option<u64> {
        if self.used == self.pages {
            return None;
        }
        let n = self.words.len();
        let start = (self.hint / 64) as usize;
        for i in (start..n).chain(0..start) {
            let free = !self.words[i];
            if free != 0 {
                let addr = i as u64 * 64 + u64::from(free.trailing_zeros());
                if addr < self.pages {
                    self.set(addr);
                    self.hint = addr + 1;
                    return Some(addr);
                }
            }
        }
        None
    }

    /// Length of [`Bitmap::to_bytes`], without building it.
    pub fn byte_len(&self) -> usize {
        self.words.len() * 8
    }

    /// The bits as bytes, for the device.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The map that [`Bitmap::to_bytes`] wrote. `None`: the bytes do not fit `pages`.
    pub fn from_bytes(bytes: &[u8], pages: u64) -> Option<Bitmap> {
        if bytes.len() != pages.div_ceil(64) as usize * 8 {
            return None;
        }
        let words: Vec<u64> = bytes
            .chunks(8)
            .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let used = words.iter().map(|w| u64::from(w.count_ones())).sum();
        let m = Bitmap {
            words,
            pages,
            used,
            hint: 0,
        };
        // no bit past the last page
        (pages..m.words.len() as u64 * 64)
            .all(|a| m.words[(a / 64) as usize] >> (a % 64) & 1 == 0)
            .then_some(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runs_between_two_maps_turn_one_into_the_other() {
        let mut rng = bt_io::sim::Rng::new(7);
        for pages in [1, 63, 64, 65, 1000, 70_000] {
            let (mut a, mut b) = (Bitmap::new(pages), Bitmap::new(pages));
            for _ in 0..pages / 3 + 1 {
                let addr = rng.below(pages);
                if !a.is_set(addr) {
                    a.set(addr);
                }
            }
            // a long run, longer than one entry holds when the map is large enough
            for addr in pages / 4..pages {
                if !b.is_set(addr) {
                    b.set(addr);
                }
            }
            let runs = a.diff(&b);
            assert_eq!(runs, b.diff(&a));
            let mut c = a.clone();
            for &r in &runs {
                let (addr, len) = unpack_run(r);
                assert!(c.toggle(addr, len));
            }
            assert_eq!((c.to_bytes(), c.free()), (b.to_bytes(), b.free()));
            assert!(a.diff(&a).is_empty());
        }
    }

    #[test]
    fn a_run_past_the_last_page_changes_nothing() {
        let mut m = Bitmap::new(100);
        m.set(5);
        let before = m.clone();
        assert!(!m.toggle(99, 2));
        assert!(!m.toggle(100, 1));
        assert!(!m.toggle(u64::MAX, 2));
        assert_eq!(m, before);
        assert!(m.toggle(99, 1) && m.is_set(99));
    }

    #[test]
    fn alloc_gives_every_page_once_and_then_none() {
        let mut m = Bitmap::new(130);
        let mut got: Vec<u64> = std::iter::from_fn(|| m.alloc()).collect();
        got.sort_unstable();
        assert_eq!(got, (0..130).collect::<Vec<_>>());
        assert_eq!(m.free(), 0);
    }

    #[test]
    fn a_cleared_page_is_given_out_again() {
        let mut m = Bitmap::new(70);
        while m.alloc().is_some() {}
        m.clear(3);
        m.clear(69);
        assert_eq!(m.free(), 2);
        let mut got = [m.alloc().unwrap(), m.alloc().unwrap()];
        got.sort_unstable();
        assert_eq!(got, [3, 69]);
        assert_eq!(m.alloc(), None);
    }

    #[test]
    fn bytes_round_trip_and_bad_bytes_are_refused() {
        let mut m = Bitmap::new(100);
        for a in [0, 1, 64, 99] {
            m.set(a);
        }
        let bytes = m.to_bytes();
        assert_eq!(bytes.len(), m.byte_len());
        let back = Bitmap::from_bytes(&bytes, 100).unwrap();
        assert!(back.is_set(64) && !back.is_set(65));
        assert_eq!(back.free(), 96);
        assert_eq!(Bitmap::from_bytes(&bytes[1..], 100), None);
        let mut past = bytes.clone();
        past[12] |= 0x10; // page 100: past the end
        assert_eq!(Bitmap::from_bytes(&past, 100), None);
    }
}
