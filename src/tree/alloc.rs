//! Which pages of the device are in use: one bit per page, kept in memory.
//!
//! A checkpoint must write how the bitmap changed since the checkpoint before. The map remembers which of its words
//! changed ([`Bitmap::take_changed`]), so that a checkpoint looks at those words only: [`Changes`] is a bitmap given
//! as another bitmap and the words that differ from it.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::tree::meta::{put_u64, u64_at};

#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
pub(super) mod proof;

/// A set of page addresses.
#[cfg_attr(feature = "verify", verus_verify)]
#[derive(Clone, Debug)]
pub(crate) struct Bitmap {
    words: Vec<u64>,
    pages: u64,
    used: u64,
    /// Where the next search starts.
    hint: u64,
    /// The words that changed since [`Bitmap::take_changed`], each once, and a mark for each word that is in the
    /// list (one bit per word).
    changed: Vec<usize>,
    marks: Vec<u64>,
}

/// Two maps are equal when they hold the same pages. Where the next search starts, and what changed since when, is
/// not part of that.
#[cfg_attr(feature = "verify", verus_verify)]
impl PartialEq for Bitmap {
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::eq_post(*self, *other, r)))]
    fn eq(&self, other: &Bitmap) -> bool {
        self.pages == other.pages && self.words == other.words
    }
}

impl Eq for Bitmap {}

/// Longest run of pages one entry of a change list names.
#[cfg_attr(feature = "verify", verus_spec)]
const MAX_RUN: u64 = 1 << 16;
#[cfg_attr(feature = "verify", verus_spec)]
const RUN_ADDR: u64 = u64::MAX >> 16;

/// A run of `len` pages from `addr` as the 8 bytes of a change list: the address in the low 48 bits, the length
/// less one above them.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::run_pre(addr, len) ensures proof::run_post(addr, len, r)))]
fn run(addr: u64, len: u64) -> u64 {
    #[cfg(feature = "verify")]
    proof!(proof::packing(addr, len));
    debug_assert!(addr <= RUN_ADDR && (1..=MAX_RUN).contains(&len));
    addr | (len - 1) << 48
}

/// The address and the length that [`run`] packed.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::unpack_run_post(run, r)))]
fn unpack_run(run: u64) -> (u64, u64) {
    #[cfg(feature = "verify")]
    proof!(proof::unpacking(run));
    (run & RUN_ADDR, (run >> 48) + 1)
}

/// Not every bit of `word` is set.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::has_free_post(*word, r)))]
fn has_free(word: &u64) -> bool {
    *word != u64::MAX
}

#[cfg_attr(feature = "verify", verus_verify)]
impl Bitmap {
    /// A map of `pages` pages, none in use.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::new_pre(pages) ensures proof::new_post(pages, r)))]
    pub fn new(pages: u64) -> Bitmap {
        #[cfg(feature = "verify")]
        proof!(proof::zeros_are_free());
        Bitmap {
            words: vec![0; pages.div_ceil(64) as usize],
            pages,
            used: 0,
            hint: 0,
            changed: Vec::new(),
            marks: vec![0; pages.div_ceil(64 * 64) as usize],
        }
    }
}

// `new` has an `impl` of its own: Verus needs an attribute on the block for a function without `self`
impl Bitmap {
    /// Note that word `i` changed.
    #[cfg_attr(feature = "verify", verus_spec(requires proof::mark_pre(*old(self), i) ensures proof::mark_post(*old(self), *final(self), i)))]
    fn mark(&mut self, i: usize) {
        #[cfg(feature = "verify")]
        proof!(proof::marking(*self, i));
        let (mark, bit) = (&mut self.marks[i / 64], 1 << (i % 64));
        if *mark & bit == 0 {
            *mark |= bit;
            self.changed.push(i);
        }
    }

    /// The words that changed since the last call (or since the map was made), as they are now. A word that
    /// changed and changed back is among them.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::inv(*old(self)) ensures proof::take_changed_post(*old(self), *final(self), r)))]
    pub fn take_changed(&mut self) -> Changes {
        let mut words = BTreeMap::new();
        #[cfg_attr(verus_only, verus_spec(it => invariant proof::take_changed_inv(*old(self), *self, words, it.index())))]
        for &i in &self.changed {
            #[cfg(feature = "verify")]
            proof!(proof::unmarking(*old(self), *self, words, it.index()));
            self.marks[i / 64] &= !(1 << (i % 64));
            words.insert(i, self.words[i]);
        }
        #[cfg(feature = "verify")]
        proof!(proof::took(*old(self), *self, words));
        self.changed.clear();
        Changes { words }
    }

    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::pages_post(*self, r)))]
    pub fn pages(&self) -> u64 {
        self.pages
    }

    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::inv(*self) ensures proof::free_post(*self, r)))]
    pub fn free(&self) -> u64 {
        self.pages - self.used
    }

    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::inv(*self) ensures proof::is_set_post(*self, addr, r)))]
    pub fn is_set(&self, addr: u64) -> bool {
        addr < self.pages && self.words[(addr / 64) as usize] >> (addr % 64) & 1 == 1
    }

    #[cfg_attr(feature = "verify", verus_spec(requires proof::set_pre(*old(self), addr) ensures proof::set_post(*old(self), *final(self), addr)))]
    pub fn set(&mut self, addr: u64) {
        assert!(!self.is_set(addr) && addr < self.pages, "page {addr} is in use");
        #[cfg(feature = "verify")]
        proof!(proof::setting_a_bit(*self, addr));
        self.words[(addr / 64) as usize] |= 1 << (addr % 64);
        self.used += 1;
        self.mark((addr / 64) as usize);
    }

    #[cfg_attr(feature = "verify", verus_spec(requires proof::clear_pre(*old(self), addr) ensures proof::clear_post(*old(self), *final(self), addr)))]
    pub fn clear(&mut self, addr: u64) {
        assert!(self.is_set(addr), "page {addr} is not in use");
        #[cfg(feature = "verify")]
        proof!(proof::clearing_a_bit(*self, addr));
        self.words[(addr / 64) as usize] &= !(1 << (addr % 64));
        self.used -= 1;
        self.mark((addr / 64) as usize);
    }

    /// Turn the bits of `len` pages from `addr` over. `false`: they are not all pages of the map, and nothing changed.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::inv(*old(self)) ensures proof::toggle_post(*old(self), *final(self), addr, len, r)))]
    pub fn toggle(&mut self, addr: u64, len: u64) -> bool {
        let end = match addr.checked_add(len) {
            Some(end) if end <= self.pages => end,
            _ => return false,
        };
        #[cfg_attr(verus_only, verus_spec(invariant proof::toggle_inv(*old(self), *self, addr, a, end)))]
        for a in addr..end {
            #[cfg(feature = "verify")]
            proof!(proof::flipping_a_bit(*self, a));
            let (word, bit) = (&mut self.words[(a / 64) as usize], 1 << (a % 64));
            *word ^= bit;
            if *word & bit == 0 {
                self.used -= 1;
            } else {
                self.used += 1;
            }
            self.mark((a / 64) as usize);
        }
        true
    }

    /// Turn the bits of every run of a change list over: `bytes` has 8 bytes for each, as [`run`] packs it. `false`: a
    /// run is not whole, or not all its pages are pages of the map. The runs before it are turned over then.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::inv(*old(self)) ensures proof::toggle_runs_post(*old(self), *final(self), bytes, r)))]
    pub(super) fn toggle_runs(&mut self, bytes: &[u8]) -> bool {
        #[cfg_attr(verus_only, verus_spec(it => invariant proof::toggle_runs_inv(*old(self), *self, bytes, it.seq(), it.index())))]
        for run in bytes.chunks(8) {
            #[cfg(feature = "verify")]
            proof!(proof::reading_a_run(*old(self), *self, bytes, it.seq(), it.index()));
            if run.len() != 8 {
                return false;
            }
            let (addr, len) = unpack_run(u64_at(run, 0));
            if !self.toggle(addr, len) {
                return false;
            }
        }
        true
    }

    /// Where this map and `other`, a map of the same pages, differ: runs of pages, each as [`run`] packs it.
    /// Toggling them in either map gives the other. It looks at every word: [`Changes::runs`] is the way that does
    /// not.
    #[cfg(test)]
    pub fn diff(&self, other: &Bitmap) -> Vec<u64> {
        debug_assert_eq!(self.pages, other.pages);
        let words = self.words.iter().zip(&other.words).enumerate();
        runs_of(&words.map(|(i, (a, b))| (i as u64, a ^ b)).collect::<Vec<_>>())
    }

    /// Take a free page. `None`: there is none.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::inv(*old(self)) ensures proof::alloc_post(*old(self), *final(self), r)))]
    pub fn alloc(&mut self) -> Option<u64> {
        #[cfg(feature = "verify")]
        proof!(proof::counts(*self));
        if self.used == self.pages {
            return None;
        }
        let start = (self.hint / 64) as usize;
        let addr = match self.first_free(start..self.words.len()) {
            Some(addr) => addr,
            None => self.first_free(0..start)?,
        };
        self.set(addr);
        self.hint = addr + 1;
        Some(addr)
    }

    /// The first free page in the words of `range`.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::first_free_pre(*self, range) ensures proof::first_free_post(*self, range, r)))]
    fn first_free(&self, range: Range<usize>) -> Option<u64> {
        #[cfg(feature = "verify")]
        proof!(proof::lowest_zeros(*self, range));
        let i = range.start + self.words[range].iter().position(has_free)?;
        let addr = i as u64 * 64 + u64::from((!self.words[i]).trailing_zeros());
        // only the last word has bits past the last page, so no word after this one is left out
        if addr < self.pages { Some(addr) } else { None }
    }

    /// Length of [`Bitmap::to_bytes`], without building it.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::byte_len_pre(*self) ensures proof::byte_len_post(*self, r)))]
    pub fn byte_len(&self) -> usize {
        self.words.len() * 8
    }

    /// The bits as bytes, for the device.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::byte_len_pre(*self) ensures proof::to_bytes_post(*self, r)))]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.byte_len());
        #[cfg_attr(verus_only, verus_spec(it => invariant proof::to_bytes_inv(*self, bytes, it.index())))]
        for w in &self.words {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        bytes
    }
}

// an `impl` of its own, as for `new`
#[cfg_attr(feature = "verify", verus_verify)]
impl Bitmap {
    /// The map that [`Bitmap::to_bytes`] wrote. `None`: the bytes do not fit `pages`.
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::from_bytes_post(bytes, pages, r)))]
    pub fn from_bytes(bytes: &[u8], pages: u64) -> Option<Bitmap> {
        if bytes.len() as u64 != pages.div_ceil(64) * 8 {
            return None;
        }
        #[cfg(feature = "verify")]
        proof!(proof::ones_are_pages(pages));
        let len = bytes.len() / 8;
        let mut words = Vec::with_capacity(len);
        let mut used = 0;
        #[cfg_attr(verus_only, verus_spec(invariant proof::from_bytes_inv(bytes, words, pages, used, i, len)))]
        for i in 0..len {
            let word = u64_at(bytes, i * 8);
            #[cfg(feature = "verify")]
            proof!(proof::reading_a_word(bytes@, words@, pages));
            // no bit past the last page
            if i as u64 == pages / 64 && word >> (pages % 64) != 0 {
                return None;
            }
            #[cfg(feature = "verify")]
            proof!(proof::adding_a_word(words@, word, pages));
            used += u64::from(word.count_ones());
            words.push(word);
        }
        Some(Bitmap {
            marks: vec![0; pages.div_ceil(64 * 64) as usize],
            changed: Vec::new(),
            words,
            pages,
            used,
            hint: 0,
        })
    }
}

/// The runs of the bits set in `words`: pairs of a word's index and its bits, in the order of the index.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::runs_of_pre(words) ensures proof::runs_of_post(words, r)))]
fn runs_of(words: &[(u64, u64)]) -> Vec<u64> {
    let mut runs = Vec::new();
    // the run that is open: its first page and its length
    let (mut start, mut len) = (0, 0);
    #[cfg_attr(verus_only, verus_spec(it => invariant proof::so_far(words@, runs@, start, len, it.index(), 0)))]
    for &(i, mut x) in words {
        #[cfg(feature = "verify")]
        proof!(proof::a_word_begins(words@, runs@, start, len, it.index()));
        #[cfg_attr(verus_only, verus_spec(invariant proof::in_a_word(words@, runs@, start, len, it.index(), i, x) decreases x))]
        while x != 0 {
            #[cfg(feature = "verify")]
            proof!(proof::a_bit_is_next(words@, runs@, start, len, it.index(), x));
            let addr = i * 64 + u64::from(x.trailing_zeros());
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
    #[cfg(feature = "verify")]
    proof!(proof::the_last_run(words@, runs@, start, len));
    if len > 0 {
        runs.push(run(start, len));
    }
    runs
}

/// A bitmap, given as the words in which it differs from another one, its **base**. Every call takes the base.
///
/// A checkpoint builds its bitmap like this from the bitmap of the checkpoint before: the work and the memory follow
/// what changed, not the size of the device.
#[cfg_attr(feature = "verify", verus_verify)]
#[derive(Clone, Debug, Default)]
pub(crate) struct Changes {
    /// The words that may differ from the base, by index, as they are in this bitmap.
    words: BTreeMap<usize, u64>,
}

impl Changes {
    /// The word of page `addr` in this bitmap: its index, the word, and the bit of the page in it.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::word_pre(*self, *base, addr) ensures proof::word_post(*self, *base, addr, r)))]
    fn word(&self, base: &Bitmap, addr: u64) -> (usize, u64, u64) {
        assert!(addr < base.pages, "page {addr} is not on the device");
        let i = (addr / 64) as usize;
        (i, *self.words.get(&i).unwrap_or(&base.words[i]), 1 << (addr % 64))
    }

    #[cfg_attr(feature = "verify", verus_spec(requires proof::changes_set_pre(*old(self), *base, addr) ensures proof::changes_set_post(*old(self), *final(self), *base, addr)))]
    pub fn set(&mut self, base: &Bitmap, addr: u64) {
        #[cfg(feature = "verify")]
        proof!(proof::setting_a_changed_bit(*self, *base, addr));
        let (i, word, bit) = self.word(base, addr);
        assert!(word & bit == 0, "page {addr} is in use");
        self.words.insert(i, word | bit);
    }

    #[cfg_attr(feature = "verify", verus_spec(requires proof::changes_clear_pre(*old(self), *base, addr) ensures proof::changes_clear_post(*old(self), *final(self), *base, addr)))]
    pub fn clear(&mut self, base: &Bitmap, addr: u64) {
        #[cfg(feature = "verify")]
        proof!(proof::clearing_a_changed_bit(*self, *base, addr));
        let (i, word, bit) = self.word(base, addr);
        assert!(word & bit != 0, "page {addr} is not in use");
        self.words.insert(i, word & !bit);
    }

    /// Where this bitmap differs from its base: runs of pages, each as [`run`] packs it.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::runs_pre(*self, *base) ensures proof::runs_post(*self, *base, r)))]
    pub fn runs(&self, base: &Bitmap) -> Vec<u64> {
        let mut words = Vec::with_capacity(self.words.len());
        #[cfg_attr(verus_only, verus_spec(it => invariant proof::runs_inv(*self, *base, words@, it.seq(), it.index())))]
        for (&i, &w) in self.words.iter() {
            #[cfg(feature = "verify")]
            proof!(proof::a_changed_word(*self, *base, words@, it.seq(), it.index()));
            words.push((i as u64, w ^ base.words[i]));
        }
        #[cfg(feature = "verify")]
        proof!(proof::changed_bits(*self, *base, words@));
        runs_of(&words)
    }

    /// The whole bitmap as bytes, for the device.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::changes_to_bytes_pre(*self, *base) ensures proof::changes_to_bytes_post(*self, *base, r)))]
    pub fn to_bytes(&self, base: &Bitmap) -> Vec<u8> {
        let mut bytes = base.to_bytes();
        #[cfg_attr(verus_only, verus_spec(words => invariant proof::changes_to_bytes_inv(*self, *base, bytes, words.seq(), words.index())))]
        for (&i, &w) in self.words.iter() {
            #[cfg(feature = "verify")]
            proof!(proof::writing_a_word(*self, *base, bytes, words.seq(), words.index()));
            put_u64(&mut bytes, i * 8, w);
        }
        bytes
    }

    /// Make the base this bitmap.
    #[cfg_attr(feature = "verify", verus_spec(requires proof::changes_inv(self, *old(base)) ensures proof::apply_post(self, *old(base), *final(base))))]
    pub fn apply(self, base: &mut Bitmap) {
        #[cfg_attr(verus_only, verus_spec(words => invariant proof::apply_inv(self, *old(base), *base, words.seq(), words.index())))]
        for (&i, &w) in self.words.iter() {
            #[cfg(feature = "verify")]
            proof!(proof::applying(self, *old(base), *base, words.seq(), words.index()));
            let word = &mut base.words[i];
            base.used = base.used - u64::from(word.count_ones()) + u64::from(w.count_ones());
            *word = w;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runs_between_two_maps_turn_one_into_the_other() {
        let mut rng = crate::io::sim::Rng::new(7);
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
    fn the_words_that_changed_give_the_bitmap_and_its_runs_without_a_look_at_the_rest() {
        let mut rng = crate::io::sim::Rng::new(9);
        for pages in [1, 64, 65, 5000, 300_000] {
            // `saved` is the bitmap of the checkpoint before; `map` goes on from it
            let mut map = Bitmap::new(pages);
            let mut saved = map.clone();
            for round in 0..30 {
                let mut retired = Vec::new();
                for _ in 0..rng.below(40) {
                    match rng.below(4) {
                        0 => drop(map.alloc()),
                        // a page set and cleared again: its word is among the changed ones, with no bit changed
                        1 => {
                            if let Some(addr) = map.alloc() {
                                map.clear(addr);
                            }
                        }
                        _ => {
                            let addr = rng.below(pages);
                            if map.is_set(addr) && saved.is_set(addr) && !retired.contains(&addr) {
                                retired.push(addr);
                            }
                        }
                    }
                }
                // the checkpoint: the map as it is, without the retired pages, with a page of its own
                let mut want = map.clone();
                let mut ck = map.take_changed();
                for &addr in &retired {
                    ck.clear(&saved, addr);
                    want.clear(addr);
                }
                let own = map.alloc();
                if let Some(addr) = own {
                    ck.set(&saved, addr);
                    want.set(addr);
                }
                assert_eq!(ck.runs(&saved), want.diff(&saved), "{pages} pages, round {round}");
                assert_eq!(ck.to_bytes(&saved), want.to_bytes());
                ck.apply(&mut saved);
                assert_eq!((&saved, saved.free()), (&want, want.free()));
                // the checkpoint is durable: the retired pages are free in the map too
                for addr in retired {
                    map.clear(addr);
                }
                assert_eq!(map, saved);
            }
        }
    }

    #[test]
    fn words_2_to_the_32_apart_are_noted_as_two() {
        // the marks alone, without the 32 GiB of words: the kernel gives memory only to the marks that are set
        let mut m = Bitmap::new(0);
        m.marks = vec![0; (1 << 26) + 1];
        m.mark(0);
        m.mark(1 << 32);
        assert_ne!(m.changed[0], m.changed[1]);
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
