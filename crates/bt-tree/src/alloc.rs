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
