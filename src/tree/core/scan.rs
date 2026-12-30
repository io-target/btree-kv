//! Ordered reads: one step of a forward scan, and the predecessor lookup.

use super::{Core, Pos, Range, Try};
use crate::io::Device;
use crate::tree::page;
use std::ops::ControlFlow;

/// The position of a scan: the next key to deliver.
///
/// A cursor holds a key, not a place in a page. So a scan can stop at any point and go on later, and it stays correct
/// when the tree changes in between: it then simply continues from that key in the tree as it is.
#[derive(Clone, Debug)]
pub struct Cursor {
    next: Vec<u8>,
    end: Option<Vec<u8>>,
    done: bool,
    /// Scratch: the lowest key of the leaf after the current one.
    fence: Vec<u8>,
    /// Scratch: the key being delivered, put together from the prefix of its leaf and its own bytes.
    key: Vec<u8>,
}

impl Cursor {
    /// A scan of the keys from `start` (included) to `end` (excluded; `None`: to the last key).
    pub fn new(start: &[u8], end: Option<&[u8]>) -> Cursor {
        Cursor {
            next: start.to_vec(),
            end: end.map(<[u8]>::to_vec),
            done: end.is_some_and(|end| end <= start),
            fence: Vec::new(),
            key: Vec::new(),
        }
    }

    /// True once the scan has delivered its last key.
    pub fn is_done(&self) -> bool {
        self.done
    }
}

impl<D: Device> Core<D> {
    /// One step of a scan: deliver the entries of one leaf. `Break`: `f` asked to stop.
    ///
    /// A `Want` comes before anything is delivered, so running the step again delivers nothing twice.
    pub fn scan_leaf(
        &self,
        cur: &mut Cursor,
        f: &mut impl FnMut(&[u8], &[u8]) -> ControlFlow<()>,
    ) -> Try<ControlFlow<()>> {
        // descend, and note the lowest key of the next leaf on the way: the nearest separator to the right
        let mut has_fence = false;
        let mut range = Range::default();
        let mut frame = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.cache.buf(frame);
            let i = page::route(p, &cur.next);
            range = self.narrow(range, frame, i)?;
            if i + 1 < page::nslots(p) {
                cur.fence.clear();
                cur.fence.extend_from_slice(page::suffix(p, i + 1));
                has_fence = true;
            }
            let child = page::child(p, i);
            frame = if level == 1 {
                self.resident_for_scan(child)?
            } else {
                self.resident(child, level - 1)?
            };
        }
        self.check_leaf(range, frame)?;
        let p = self.cache.buf(frame);
        let from = page::search(p, &cur.next).unwrap_or_else(|i| i);
        let mut key = std::mem::take(&mut cur.key);
        for i in from..page::nslots(p) {
            page::key_into(p, i, &mut key);
            let k = key.as_slice();
            if cur.end.as_deref().is_some_and(|end| k >= end) {
                cur.done = true;
                cur.key = key;
                return Ok(ControlFlow::Continue(()));
            }
            if f(k, page::value(p, i)).is_break() {
                // go on after this key: the smallest key above it is the key plus a zero byte
                cur.next.clear();
                cur.next.extend_from_slice(k);
                cur.next.push(0);
                cur.key = key;
                return Ok(ControlFlow::Break(()));
            }
        }
        cur.key = key;
        if has_fence && cur.end.as_deref().is_none_or(|end| cur.fence.as_slice() < end) {
            std::mem::swap(&mut cur.next, &mut cur.fence);
        } else {
            cur.done = true;
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Where the greatest entry with a key of at most `key` is. `None`: every key is greater.
    pub fn find_le(&self, key: &[u8]) -> Try<Option<Pos>> {
        // most keys lie between two keys of their leaf: then it is the right one, as in `find`
        let frame = self.find_leaf(key)?;
        match page::search(self.cache.buf(frame), key) {
            Ok(index) => return Ok(Some(Pos { frame, index })),
            Err(i) if i > 0 && i < page::nslots(self.cache.buf(frame)) => return Ok(Some(Pos { frame, index: i - 1 })),
            Err(_) => {}
        }
        // descend, and note the nearest subtree to the left: the answer is its last key if this leaf has none
        let mut left = None;
        let mut range = Range::default();
        let mut frame = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.cache.buf(frame);
            let i = page::route(p, key);
            if i > 0 {
                left = Some((range, frame, i - 1, level));
            }
            range = self.narrow(range, frame, i)?;
            frame = self.resident(page::child(p, i), level - 1)?;
        }
        self.check_leaf(range, frame)?;
        let at = match page::search(self.cache.buf(frame), key) {
            Ok(i) => Some(i),
            Err(i) => i.checked_sub(1),
        };
        if let Some(index) = at {
            return Ok(Some(Pos { frame, index }));
        }
        let Some((mut range, mut frame, mut index, mut level)) = left else {
            return Ok(None);
        };
        loop {
            range = self.narrow(range, frame, index)?;
            level -= 1;
            frame = self.resident(page::child(self.cache.buf(frame), index), level)?;
            if level == 0 {
                self.check_leaf(range, frame)?;
            }
            let Some(last) = page::nslots(self.cache.buf(frame)).checked_sub(1) else {
                debug_assert!(false, "an empty page below the root");
                return Ok(None);
            };
            index = last;
            if level == 0 {
                return Ok(Some(Pos { frame, index }));
            }
        }
    }
}
