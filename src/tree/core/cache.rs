//! The page cache of the tree: the pages in memory, each in a frame, the map that finds a frame by the address of its
//! page, and the clock that chooses the page to evict.
//!
//! It knows neither the bitmap nor the running checkpoint: a step that needs one of them too is in `core.rs`.

use super::{Frame, PageState};
use crate::io::IoBuf;
use crate::tree::addr::AddrMap;

#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
pub(super) mod proof;

#[cfg_attr(feature = "verify", verus_verify)]
pub(crate) struct Cache<B> {
    frames: Vec<Option<Frame<B>>>,
    free_frames: Vec<u32>,
    map: AddrMap<u32>,
    /// Number of frames with the dirty mark: kept as a count, because every commit asks for it.
    dirty: usize,
    /// Most pages to keep in memory. Dirty pages cannot leave, so there may be more for a while.
    cache_pages: usize,
    /// The clock hand: the next frame to look at for eviction.
    hand: usize,
    /// Counts installs and evictions.
    installs: u64,
    evictions: u64,
}

#[cfg_attr(feature = "verify", verus_verify)]
impl<B: IoBuf> Cache<B> {
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::new_post(cache_pages, r)))]
    pub(super) fn new(cache_pages: usize) -> Self {
        Cache {
            frames: Vec::new(),
            free_frames: Vec::new(),
            map: AddrMap::default(),
            dirty: 0,
            cache_pages,
            hand: 0,
            installs: 0,
            evictions: 0,
        }
    }

    /// The limit it was made with. [`Core::cache_pages`](super::Core::cache_pages) says if it applies now.
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::limit_post(self, r)))]
    pub(super) fn limit(&self) -> usize {
        self.cache_pages
    }

    /// The frame of each page in memory, by the address of the page.
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::map_post(self, r), proof::map_shows(self, r)))]
    pub(super) fn map(&self) -> &AddrMap<u32> {
        #[cfg(feature = "verify")]
        proof!(proof::shown(self));
        &self.map
    }

    /// All frames; `None`: an empty place.
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::frames_post(self, r)))]
    pub(super) fn frames(&self) -> &[Option<Frame<B>>] {
        &self.frames
    }

    /// Two different frames at once, to move entries from one page to the other.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::pair_mut_pre(*old(self), a, b) ensures proof::pair_mut_post(*old(self), *final(self), a, b, *r.0, *final(r.0), *r.1, *final(r.1)), proof::pair_mut_keeps(*old(self), *final(self), a, b, *r.0, *final(r.0), *r.1, *final(r.1))))]
    pub(super) fn pair_mut(&mut self, a: u32, b: u32) -> (&mut Frame<B>, &mut Frame<B>) {
        #[cfg(feature = "verify")]
        proof!(proof::lending_two(*self, a, b));
        let (a, b) = (a as usize, b as usize);
        if a < b {
            let (low, high) = self.frames.split_at_mut(b);
            (
                low[a].as_mut().expect("a live frame"),
                high[0].as_mut().expect("a live frame"),
            )
        } else {
            let (low, high) = self.frames.split_at_mut(a);
            (
                high[0].as_mut().expect("a live frame"),
                low[b].as_mut().expect("a live frame"),
            )
        }
    }

    /// Take the page in frame `f` out of memory, dirty or not.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::holds_page(old(self), f) ensures proof::take_post(*old(self), *final(self), f, r)))]
    pub(super) fn take(&mut self, f: u32) -> Frame<B> {
        #[cfg(feature = "verify")]
        proof!(proof::map_facts_hold());
        let frame = self.frames[f as usize].take().expect("a live frame");
        self.map.remove(&frame.addr);
        self.free_frames.push(f);
        #[cfg(feature = "verify")]
        proof!(proof::emptied(*old(self), *self, f));
        self.dirty -= frame.dirty as usize;
        frame
    }

    /// The page in frame `f` moves to the address `new`.
    #[cfg_attr(feature = "verify", verus_spec(requires proof::readdress_pre(*old(self), f, new) ensures proof::readdress_post(*old(self), *final(self), f, new)))]
    pub(super) fn readdress(&mut self, f: u32, new: u64) {
        #[cfg(feature = "verify")]
        proof!(proof::map_facts_hold());
        let from = std::mem::replace(&mut self.frame_mut(f).addr, new);
        self.map.remove(&from);
        self.map.insert(new, f);
        #[cfg(feature = "verify")]
        proof!(proof::moved(*old(self), *self, f, new));
    }

    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::holds_page(self, f) ensures proof::frame_post(self, f, r)))]
    pub(super) fn frame(&self, f: u32) -> &Frame<B> {
        self.frames[f as usize].as_ref().expect("a live frame")
    }

    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::holds_page(old(self), f) ensures proof::frame_mut_post(*old(self), *final(self), f, *r, *final(r)), proof::frame_mut_keeps(*old(self), *final(self), f, *r, *final(r))))]
    pub(super) fn frame_mut(&mut self, f: u32) -> &mut Frame<B> {
        #[cfg(feature = "verify")]
        proof!(proof::lending(*self, f));
        self.frames[f as usize].as_mut().expect("a live frame")
    }

    #[cfg_attr(feature = "verify", verus_spec(requires proof::holds_buf(self, f)))]
    pub(super) fn buf(&self, f: u32) -> &[u8] {
        self.frame(f).buf.as_ref().expect("the page is in memory").as_ref()
    }

    #[cfg_attr(feature = "verify", verus_spec(requires proof::holds_buf(old(self), f) ensures proof::buf_mut_post(*old(self), *final(self), f)))]
    pub(super) fn buf_mut(&mut self, f: u32) -> &mut [u8] {
        self.frame_mut(f).buf.as_mut().expect("the page is in memory").as_mut()
    }

    #[cfg_attr(feature = "verify", verus_spec(f => requires proof::add_frame_pre(*old(self), frame) ensures proof::add_frame_post(*old(self), *final(self), frame, f)))]
    pub(super) fn add_frame(&mut self, frame: Frame<B>) -> u32 {
        let (addr, dirty) = (frame.addr, frame.dirty);
        #[cfg(feature = "verify")]
        proof!(proof::adding(*self));
        let f = match self.free_frames.pop() {
            Some(f) => {
                self.frames[f as usize] = Some(frame);
                f
            }
            None => {
                self.frames.push(Some(frame));
                (self.frames.len() - 1) as u32
            }
        };
        self.map.insert(addr, f);
        #[cfg(feature = "verify")]
        proof!(proof::added(*old(self), *self, frame, f));
        self.dirty += dirty as usize;
        f
    }

    /// Take a page that came from the device into memory: count the install, make room under `limit`, and add the
    /// frame. The frame gets the number of the install.
    #[cfg_attr(feature = "verify", verus_spec(requires proof::admit_pre(*old(self), frame) ensures proof::admit_post(*old(self), *final(self), frame)))]
    pub(super) fn admit(&mut self, limit: usize, mut frame: Frame<B>) {
        self.installs += 1;
        frame.installed = Some(self.installs);
        self.make_room(limit);
        #[cfg(feature = "verify")]
        proof!(proof::none_came(*old(self), *self));
        self.add_frame(frame);
    }

    /// Set the dirty mark of frame `f`, keeping the count of dirty pages right.
    #[cfg_attr(feature = "verify", verus_spec(requires proof::holds_page(old(self), f) ensures proof::set_dirty_post(*old(self), *final(self), f, dirty)))]
    pub(super) fn set_dirty(&mut self, f: u32, dirty: bool) {
        let was = std::mem::replace(&mut self.frame_mut(f).dirty, dirty);
        #[cfg(feature = "verify")]
        proof!(proof::marked(*old(self), *self, f, dirty));
        self.dirty = self.dirty + dirty as usize - was as usize;
    }

    /// Forget a clean page; it stays on the device.
    #[cfg_attr(feature = "verify", verus_spec(requires proof::evict_pre(*old(self), f) ensures proof::evict_post(*old(self), *final(self), f)))]
    pub fn evict(&mut self, f: u32) {
        #[cfg(feature = "verify")]
        proof!(proof::evicting(*self, f));
        let frame = self.frames[f as usize].take().expect("a live frame");
        debug_assert!(!frame.dirty);
        debug_assert_eq!(self.map.get(&frame.addr), Some(&f), "one frame per address");
        self.map.remove(&frame.addr);
        self.free_frames.push(f);
        #[cfg(feature = "verify")]
        proof!(proof::emptied(*old(self), *self, f));
    }

    /// Where the page at `addr` is right now.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::inv(self) ensures proof::state_of_post(self, addr, r)))]
    pub fn state_of(&self, addr: u64) -> PageState {
        #[cfg(feature = "verify")]
        proof!(proof::looking(self, addr));
        match self.map.get(&addr) {
            None => PageState::Absent,
            Some(&f) if self.frame(f).buf.is_some() => PageState::Ready,
            Some(_) => PageState::Busy,
        }
    }

    /// Number of dirty pages in memory.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::inv(self) ensures proof::dirty_pages_post(self, r)))]
    pub fn dirty_pages(&self) -> usize {
        debug_assert_eq!(self.dirty, self.count_dirty());
        self.dirty
    }

    /// The frames with the dirty mark, counted one by one.
    #[cfg_attr(feature = "verify", verus_spec(n => ensures proof::dirty_pages_post(self, n)))]
    fn count_dirty(&self) -> usize {
        let mut n = 0;
        #[cfg_attr(verus_only, verus_spec(it => invariant proof::counting(self, it.index(), n)))]
        for place in &self.frames {
            #[cfg(feature = "verify")]
            proof!(proof::count_next(self, it.index()));
            if matches!(place, Some(frame) if frame.dirty) {
                n += 1;
            }
        }
        #[cfg(feature = "verify")]
        proof!(proof::counted(self));
        n
    }

    #[cfg(test)]
    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Forget every clean page, so that the next use loads it again.
    #[cfg(test)]
    pub fn evict_clean(&mut self) {
        for f in 0..self.frames.len() as u32 {
            if self.frames[f as usize].as_ref().is_some_and(|fr| !fr.dirty) {
                self.evict(f);
            }
        }
    }

    /// Evict pages until there is room for one more, as far as pages can leave.
    #[cfg_attr(feature = "verify", verus_spec(requires proof::make_room_pre(*old(self)) ensures proof::make_room_post(*old(self), *final(self))))]
    pub fn make_room(&mut self, limit: usize) {
        #[cfg_attr(verus_only, verus_spec(invariant proof::making_room(*old(self), *self) decreases self.map@.len()))]
        while self.map.len() >= limit && self.evict_one() {}
    }

    /// CLOCK: go round the frames; a page that was used since the hand last passed gets another round, the first one
    /// that was not is evicted. A page cannot leave while it is dirty, while its buffer is out, or shortly after it
    /// came in (the task that asked for it has not used it yet). `false`: no page can leave now.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::evict_one_pre(*old(self)) ensures proof::evict_one_post(*old(self), *final(self), r)))]
    fn evict_one(&mut self) -> bool {
        let n = self.frames.len();
        let fresh = (self.cache_pages / 2) as u64;
        #[cfg_attr(verus_only, verus_spec(invariant proof::turning(*old(self), *self, n)))]
        for _ in 0..2 * n {
            let f = self.hand;
            self.hand = (self.hand + 1) % n;
            let Some(frame) = &self.frames[f] else {
                continue;
            };
            let just_came = matches!(frame.installed, Some(at) if self.installs - at < fresh);
            if frame.dirty || frame.buf.is_none() || just_came {
                continue;
            }
            if !frame.referenced.replace(false) {
                self.evict(f as u32);
                self.evictions += 1;
                return true;
            }
        }
        false
    }
}
