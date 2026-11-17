//! Ordered reads: a forward scan that can stop and resume, and the predecessor lookup.

use super::{Tree, Want};
use crate::page;
use bt_io::Device;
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
}

impl Cursor {
    /// A scan of the keys from `start` (included) to `end` (excluded; `None`: to the last key).
    pub fn new(start: &[u8], end: Option<&[u8]>) -> Cursor {
        Cursor {
            next: start.to_vec(),
            end: end.map(<[u8]>::to_vec),
            done: end.is_some_and(|end| end <= start),
            fence: Vec::new(),
        }
    }

    /// True once the scan has delivered its last key.
    pub fn is_done(&self) -> bool {
        self.done
    }
}

impl<D: Device> Tree<D> {
    /// Deliver the entries from the cursor on, in key order, until the range ends or `f` breaks. The slices lie in a
    /// page of the tree. After a break the scan can go on with the same cursor.
    pub fn scan(&self, cur: &mut Cursor, mut f: impl FnMut(&[u8], &[u8]) -> ControlFlow<()>) {
        while !cur.done {
            let more = self.scan_leaf(cur, &mut f);
            if more.expect("every page is in memory").is_break() {
                return;
            }
        }
    }

    /// One step of a scan: the entries of one leaf. `Break`: `f` asked to stop.
    fn scan_leaf(
        &self,
        cur: &mut Cursor,
        f: &mut impl FnMut(&[u8], &[u8]) -> ControlFlow<()>,
    ) -> Result<ControlFlow<()>, Want> {
        // descend, and note the lowest key of the next leaf on the way: the nearest separator to the right
        let mut has_fence = false;
        let mut frame = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.buf(frame);
            let i = page::route(p, &cur.next);
            if i + 1 < page::nslots(p) {
                cur.fence.clear();
                cur.fence.extend_from_slice(page::key(p, i + 1));
                has_fence = true;
            }
            frame = self.resident(page::child(p, i), level - 1)?;
        }
        let p = self.buf(frame);
        let from = page::search(p, &cur.next).unwrap_or_else(|i| i);
        for i in from..page::nslots(p) {
            let k = page::key(p, i);
            if cur.end.as_deref().is_some_and(|end| k >= end) {
                cur.done = true;
                return Ok(ControlFlow::Continue(()));
            }
            if f(k, page::value(p, i)).is_break() {
                // go on after this key: the smallest key above it is the key plus a zero byte
                cur.next.clear();
                cur.next.extend_from_slice(k);
                cur.next.push(0);
                return Ok(ControlFlow::Break(()));
            }
        }
        if has_fence
            && cur
                .end
                .as_deref()
                .is_none_or(|end| cur.fence.as_slice() < end)
        {
            std::mem::swap(&mut cur.next, &mut cur.fence);
        } else {
            cur.done = true;
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Call `f` with the greatest entry whose key is at most `key`. `None`: every key is greater.
    pub fn get_le_with<R>(&self, key: &[u8], f: impl FnOnce(&[u8], &[u8]) -> R) -> Option<R> {
        self.find_le(key, f).expect("every page is in memory")
    }

    fn find_le<R>(&self, key: &[u8], f: impl FnOnce(&[u8], &[u8]) -> R) -> Result<Option<R>, Want> {
        // descend, and note the nearest subtree to the left: the answer is its last key if this leaf has none
        let mut left = None;
        let mut frame = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.buf(frame);
            let i = page::route(p, key);
            if i > 0 {
                left = Some((page::child(p, i - 1), level - 1));
            }
            frame = self.resident(page::child(p, i), level - 1)?;
        }
        let p = self.buf(frame);
        let at = match page::search(p, key) {
            Ok(i) => Some(i),
            Err(i) => i.checked_sub(1),
        };
        if let Some(i) = at {
            return Ok(Some(f(page::key(p, i), page::value(p, i))));
        }
        let Some((mut child, mut level)) = left else {
            return Ok(None);
        };
        loop {
            let frame = self.resident(child, level)?;
            let p = self.buf(frame);
            let Some(last) = page::nslots(p).checked_sub(1) else {
                debug_assert!(false, "an empty page below the root");
                return Ok(None);
            };
            if level == 0 {
                return Ok(Some(f(page::key(p, last), page::value(p, last))));
            }
            (child, level) = (page::child(p, last), level - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{key, tree};
    use super::*;
    use bt_io::sim::{Rng, SimDevice};
    use std::collections::BTreeMap;

    type Model = BTreeMap<Vec<u8>, Vec<u8>>;

    fn filled(n: u64, rng: &mut Rng) -> (Tree<SimDevice>, Model) {
        let mut t = tree();
        let mut model = Model::new();
        for _ in 0..n {
            let (k, v) = (key(rng.below(5000), 8), rng.bytes_below(700));
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        (t, model)
    }

    fn collect(t: &Tree<SimDevice>, cur: &mut Cursor, max: usize) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut out = Vec::new();
        t.scan(cur, |k, v| {
            out.push((k.to_vec(), v.to_vec()));
            if out.len() == max {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        out
    }

    fn range(model: &Model, start: &[u8], end: Option<&[u8]>) -> Vec<(Vec<u8>, Vec<u8>)> {
        model
            .iter()
            .filter(|(k, _)| k.as_slice() >= start && end.is_none_or(|e| k.as_slice() < e))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    #[test]
    fn a_scan_of_an_empty_tree_delivers_nothing() {
        let t = tree();
        let mut cur = Cursor::new(b"", None);
        assert!(collect(&t, &mut cur, usize::MAX).is_empty());
        assert!(cur.is_done());
    }

    #[test]
    fn a_full_scan_delivers_every_entry_in_order() {
        let (t, model) = filled(3000, &mut Rng::new(1));
        assert!(t.height() >= 3);
        let got = collect(&t, &mut Cursor::new(b"", None), usize::MAX);
        assert_eq!(got, range(&model, b"", None));
    }

    #[test]
    fn a_scan_respects_both_bounds() {
        let mut rng = Rng::new(2);
        let (t, model) = filled(3000, &mut rng);
        for _ in 0..300 {
            let (a, b) = (key(rng.below(5200), 8), key(rng.below(5200), 8));
            let end = (rng.below(4) > 0).then_some(b.as_slice());
            let mut cur = Cursor::new(&a, end);
            assert_eq!(collect(&t, &mut cur, usize::MAX), range(&model, &a, end));
            assert!(cur.is_done());
        }
    }

    #[test]
    fn a_stopped_scan_goes_on_where_it_stopped() {
        let (t, model) = filled(2000, &mut Rng::new(3));
        for chunk in [1, 2, 7, 100] {
            let mut cur = Cursor::new(b"", None);
            let mut got = Vec::new();
            while !cur.is_done() {
                let part = collect(&t, &mut cur, chunk);
                assert!(part.len() <= chunk);
                got.extend(part);
            }
            assert_eq!(got, range(&model, b"", None), "chunk {chunk}");
        }
    }

    #[test]
    fn a_scan_stays_correct_when_the_tree_changes_between_steps() {
        let mut rng = Rng::new(4);
        let (mut t, mut model) = filled(2000, &mut rng);
        let mut cur = Cursor::new(b"", None);
        let mut got = Vec::new();
        while !cur.is_done() {
            let part = collect(&t, &mut cur, 50);
            let Some((last, _)) = part.last().cloned() else {
                break;
            };
            got.extend(part);
            // change only keys above the last one delivered, so the model can say what the scan must still deliver
            for _ in 0..40 {
                let k = key(rng.below(5000), 8);
                if k <= last {
                    continue;
                }
                if rng.below(2) == 0 {
                    t.del(&k);
                    model.remove(&k);
                } else {
                    let v = rng.bytes_below(700);
                    t.put(&k, &v).unwrap();
                    model.insert(k, v);
                }
            }
        }
        assert_eq!(got, range(&model, b"", None));
        assert_eq!(t.check(), Ok(model.len()));
    }

    #[test]
    fn get_le_finds_the_greatest_entry_at_or_below_a_key() {
        let mut rng = Rng::new(5);
        let (t, model) = filled(3000, &mut rng);
        let probes = (0..2000).map(|_| key(rng.below(5200), 8));
        for k in probes.chain([Vec::new(), b"zzzz".to_vec()]) {
            let want = model.range(..=k.clone()).next_back();
            let got = t.get_le_with(&k, |k, v| (k.to_vec(), v.to_vec()));
            assert_eq!(got.as_ref().map(|(k, v)| (k, v)), want);
        }
    }

    #[test]
    fn get_le_looks_into_the_leaf_before() {
        let mut t = tree();
        for n in 0..2000 {
            t.put(&key(2 * n, 8), &[0; 300]).unwrap();
        }
        // every odd key lies between two entries; some of them just before the first key of a leaf
        for n in 0..1999 {
            let got = t.get_le_with(&key(2 * n + 1, 8), |k, _| k.to_vec());
            assert_eq!(got, Some(key(2 * n, 8)));
        }
        assert_eq!(t.get_le_with(b"", |_, _| ()), None);
    }
}
