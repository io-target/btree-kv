//! The tree: pages linked by address.
//!
//! A parent names a child by its address. The pages that are in memory sit in `frames`, and `map` finds a frame by the
//! address of its page. A call that needs a page which is not in memory reports it as a [`Want`] and changes nothing.

use crate::batch::{Op, Ops};
use crate::page::{self, ChildRef, INTERIOR, LEAF};
use crate::{Error, Result};
use bt_io::Device;
use std::collections::HashMap;

mod scan;
pub use scan::Cursor;

/// How a tree is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Bytes per page: a power of two from 4 KiB to 32 KiB, and a whole number of device blocks.
    pub page_size: usize,
}

impl Default for Config {
    fn default() -> Self {
        Config { page_size: 8192 }
    }
}

/// A page that must be in memory before a call can go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Want {
    pub child: ChildRef,
    pub level: u8,
}

#[derive(Debug)]
struct Frame<B> {
    buf: B,
    addr: u64,
}

/// One step of a descent: the frame of an interior page and the entry that was followed.
#[derive(Clone, Copy, Debug)]
struct Hop {
    frame: u32,
    index: usize,
}

/// A B+tree. For now every page is in memory.
#[derive(Debug)]
pub struct Tree<D: Device> {
    dev: D,
    psz: usize,
    frames: Vec<Option<Frame<D::Buf>>>,
    free_frames: Vec<u32>,
    map: HashMap<u64, u32>,
    root: ChildRef,
    /// Levels of the tree: 1 when the root is a leaf.
    height: u8,
    next_addr: u64,
    /// The interior pages of the latest [`Tree::locate`], root first.
    path: Vec<Hop>,
    /// Keys whose delete left an empty leaf; [`Tree::finish`] removes those leaves.
    emptied: Vec<Vec<u8>>,
}

impl<D: Device> Tree<D> {
    /// A new, empty tree. `dev` supplies the page buffers.
    pub fn new(dev: D, cfg: Config) -> Result<Self> {
        let psz = cfg.page_size;
        let bs = dev.geometry().block_size as usize;
        if !psz.is_power_of_two() || !(page::MIN_PAGE..=page::MAX_PAGE).contains(&psz) {
            return Err(Error::BadConfig(
                "page size must be a power of two from 4 KiB to 32 KiB",
            ));
        }
        if !psz.is_multiple_of(bs) {
            return Err(Error::BadConfig(
                "page size must be a whole number of device blocks",
            ));
        }
        let mut t = Tree {
            dev,
            psz,
            frames: Vec::new(),
            free_frames: Vec::new(),
            map: HashMap::new(),
            root: ChildRef::default(),
            height: 1,
            next_addr: 1,
            path: Vec::new(),
            emptied: Vec::new(),
        };
        let root = t.new_page(LEAF, 0);
        t.root.addr = t.frame(root).addr;
        Ok(t)
    }

    // ------------------------------------------------------------ frames

    fn frame(&self, f: u32) -> &Frame<D::Buf> {
        self.frames[f as usize].as_ref().expect("a live frame")
    }

    fn buf(&self, f: u32) -> &[u8] {
        self.frame(f).buf.as_ref()
    }

    fn buf_mut(&mut self, f: u32) -> &mut [u8] {
        self.frames[f as usize]
            .as_mut()
            .expect("a live frame")
            .buf
            .as_mut()
    }

    fn child_ref(&self, f: u32) -> ChildRef {
        ChildRef {
            addr: self.frame(f).addr,
            crc: 0,
        }
    }

    /// A new empty page in memory, at a fresh address.
    fn new_page(&mut self, kind: u8, level: u8) -> u32 {
        let mut buf = self.dev.alloc(self.psz);
        page::init(buf.as_mut(), kind, level);
        let addr = self.next_addr;
        self.next_addr += 1;
        let frame = Some(Frame { buf, addr });
        let f = match self.free_frames.pop() {
            Some(f) => {
                self.frames[f as usize] = frame;
                f
            }
            None => {
                self.frames.push(frame);
                (self.frames.len() - 1) as u32
            }
        };
        self.map.insert(addr, f);
        f
    }

    fn drop_page(&mut self, f: u32) {
        let frame = self.frames[f as usize].take().expect("a live frame");
        self.map.remove(&frame.addr);
        self.free_frames.push(f);
    }

    /// The frame of the page `child` names, if it is in memory.
    fn resident(&self, child: ChildRef, level: u8) -> std::result::Result<u32, Want> {
        self.map
            .get(&child.addr)
            .copied()
            .ok_or(Want { child, level })
    }

    // ------------------------------------------------------------ descent

    /// The frame of the leaf that holds `key`.
    fn find_leaf(&self, key: &[u8]) -> std::result::Result<u32, Want> {
        let mut f = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.buf(f);
            f = self.resident(page::child(p, page::route(p, key)), level - 1)?;
        }
        Ok(f)
    }

    /// Like [`Tree::find_leaf`], and remember the way in `self.path`.
    fn locate(&mut self, key: &[u8]) -> std::result::Result<u32, Want> {
        self.path.clear();
        let mut f = self.resident(self.root, self.height - 1)?;
        for level in (1..self.height).rev() {
            let p = self.buf(f);
            let index = page::route(p, key);
            let child = page::child(p, index);
            self.path.push(Hop { frame: f, index });
            f = self.resident(child, level - 1)?;
        }
        Ok(f)
    }

    // ------------------------------------------------------------ reads

    /// Call `f` with the value of `key`, which lies in a page of the tree. `None`: there is no such key.
    pub fn get_with<R>(&self, key: &[u8], f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let leaf = self.find_leaf(key).expect("every page is in memory");
        let p = self.buf(leaf);
        page::search(p, key).ok().map(|i| f(page::value(p, i)))
    }

    /// A copy of the value of `key`.
    pub fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.get_with(key, <[u8]>::to_vec)
    }

    // ------------------------------------------------------------ writes

    fn check_entry(&self, key: &[u8], val: &[u8]) -> Result<()> {
        let max = page::max_key(self.psz);
        if key.len() > max {
            return Err(Error::KeyTooLong {
                len: key.len(),
                max,
            });
        }
        let (len, max) = (key.len() + val.len(), page::max_entry(self.psz));
        if len > max {
            return Err(Error::EntryTooLarge { len, max });
        }
        Ok(())
    }

    /// Apply the operations of a batch in order, all or nothing.
    ///
    /// Two phases. *Prepare* checks every operation and that every page it needs is in memory; if anything is wrong or
    /// missing, nothing has changed. *Apply* then makes all the changes in one step and cannot fail.
    pub fn apply(&mut self, ops: Ops<'_>) -> Result<()> {
        for op in ops.clone() {
            match op {
                Op::Put { key, val } => self.check_entry(key, val)?,
                Op::Del { key } => self.check_entry(key, &[])?,
            }
        }
        self.prepare(ops.clone()).expect("every page is in memory");
        for op in ops {
            match op {
                Op::Put { key, val } => {
                    let leaf = self.locate(key).expect("prepared");
                    self.put_in(leaf, key, val);
                }
                Op::Del { key } => {
                    let leaf = self.locate(key).expect("prepared");
                    self.del_in(leaf, key);
                }
            }
        }
        self.finish();
        Ok(())
    }

    /// Check that the pages on the way to every key of `ops` are in memory.
    ///
    /// That is enough for the apply phase: applying only splits pages that are in memory into pages that are in
    /// memory, and unlinks nothing before all operations are done, so no key is ever routed to another page.
    fn prepare(&self, ops: Ops<'_>) -> std::result::Result<(), Want> {
        for op in ops {
            let (Op::Put { key, .. } | Op::Del { key }) = op;
            self.find_leaf(key)?;
        }
        Ok(())
    }

    /// Set `key` to `val`.
    pub fn put(&mut self, key: &[u8], val: &[u8]) -> Result<()> {
        self.check_entry(key, val)?;
        let leaf = self.locate(key).expect("every page is in memory");
        self.put_in(leaf, key, val);
        Ok(())
    }

    fn put_in(&mut self, leaf: u32, key: &[u8], val: &[u8]) {
        let p = self.buf_mut(leaf);
        let at = match page::search(p, key) {
            Ok(i) => {
                page::remove(p, i);
                i
            }
            Err(i) => i,
        };
        if page::insert_leaf(p, at, key, val) {
            return;
        }
        let right = self.split_page(leaf);
        let sep = page::key(self.buf(right), 0).to_vec();
        let into = if key < sep.as_slice() { leaf } else { right };
        let p = self.buf_mut(into);
        let at = page::search(p, key).expect_err("the key was removed");
        assert!(
            page::insert_leaf(p, at, key, val),
            "an entry fits after one split"
        );
        self.add_child(self.path.len(), &sep, right);
    }

    /// Move the upper half of `left` to a new page and return that page.
    fn split_page(&mut self, left: u32) -> u32 {
        let (kind, level) = (page::kind(self.buf(left)), page::level(self.buf(left)));
        let right = self.new_page(kind, level);
        let [l, r] = self
            .frames
            .get_disjoint_mut([left as usize, right as usize])
            .expect("two different frames");
        page::split(
            l.as_mut().unwrap().buf.as_mut(),
            r.as_mut().unwrap().buf.as_mut(),
        );
        right
    }

    /// Link `right` into the tree as the next sibling of the page reached by the first `depth` hops of the path. `sep`
    /// is the lowest key of `right`.
    fn add_child(&mut self, depth: usize, sep: &[u8], right: u32) {
        let right_ref = self.child_ref(right);
        if depth == 0 {
            // the root was split: a new root above both halves
            let old = self.root;
            let root = self.new_page(INTERIOR, self.height);
            let p = self.buf_mut(root);
            assert!(page::insert_child(p, 0, b"", old) && page::insert_child(p, 1, sep, right_ref));
            self.root = self.child_ref(root);
            self.height += 1;
            return;
        }
        let Hop {
            frame: parent,
            index,
        } = self.path[depth - 1];
        if page::insert_child(self.buf_mut(parent), index + 1, sep, right_ref) {
            return;
        }
        let uncle = self.split_page(parent);
        let up = page::key(self.buf(uncle), 0).to_vec();
        let into = if sep < up.as_slice() { parent } else { uncle };
        let p = self.buf_mut(into);
        let at = page::search(p, sep).expect_err("a new separator");
        assert!(
            page::insert_child(p, at, sep, right_ref),
            "an entry fits after one split"
        );
        self.add_child(depth - 1, &up, uncle);
    }

    /// Remove `key`. Returns whether it was there.
    pub fn del(&mut self, key: &[u8]) -> bool {
        let leaf = self.locate(key).expect("every page is in memory");
        let found = self.del_in(leaf, key);
        self.finish();
        found
    }

    fn del_in(&mut self, leaf: u32, key: &[u8]) -> bool {
        let p = self.buf_mut(leaf);
        let Ok(i) = page::search(p, key) else {
            return false;
        };
        page::remove(p, i);
        if page::nslots(p) == 0 && self.height > 1 {
            self.emptied.push(key.to_vec());
        }
        true
    }

    /// Structural clean-up after a change: unlink the leaves a delete left empty.
    ///
    /// It runs after the change and not inside it, so that the way to a key does not move while a change is applied.
    fn finish(&mut self) {
        while let Some(key) = self.emptied.pop() {
            let leaf = self.locate(&key).expect("every page is in memory");
            // another key of the same leaf may have unlinked it already, or a put may have filled it again
            if page::nslots(self.buf(leaf)) == 0 && self.height > 1 {
                self.unlink(leaf);
            }
        }
    }

    /// Remove the empty page `f`, which the path leads to, from its parent; and the parent too if that empties it.
    fn unlink(&mut self, mut f: u32) {
        for depth in (0..self.path.len()).rev() {
            self.drop_page(f);
            let Hop {
                frame: parent,
                index,
            } = self.path[depth];
            let p = self.buf_mut(parent);
            page::remove(p, index);
            if page::nslots(p) > 0 {
                break;
            }
            f = parent;
            if depth == 0 {
                // the last leaf is gone: the tree is one empty leaf again
                self.drop_page(f);
                let root = self.new_page(LEAF, 0);
                self.root = self.child_ref(root);
                self.height = 1;
            }
        }
        // a root with one child is not needed
        while self.height > 1 {
            let Ok(root) = self.resident(self.root, self.height - 1) else {
                break;
            };
            if page::nslots(self.buf(root)) != 1 {
                break;
            }
            self.root = page::child(self.buf(root), 0);
            self.drop_page(root);
            self.height -= 1;
        }
    }

    // ------------------------------------------------------------ checks

    /// Walk the whole tree and check its shape. Returns the number of keys.
    ///
    /// Checked: levels count down to the leaves, keys are in order across the tree and inside the range their parent
    /// gives them, only the root may be an empty leaf, and every page in memory is reached exactly once.
    pub fn check(&self) -> std::result::Result<usize, String> {
        let mut seen = 0;
        let mut last: Option<Vec<u8>> = None;
        let keys = self.check_page(self.root, self.height - 1, None, &mut last, &mut seen)?;
        if seen != self.map.len() {
            return Err(format!(
                "{} pages in memory, {seen} reached",
                self.map.len()
            ));
        }
        Ok(keys)
    }

    fn check_page(
        &self,
        child: ChildRef,
        level: u8,
        low: Option<&[u8]>,
        last: &mut Option<Vec<u8>>,
        seen: &mut usize,
    ) -> std::result::Result<usize, String> {
        let f = self
            .resident(child, level)
            .map_err(|w| format!("page {} is not in memory", w.child.addr))?;
        *seen += 1;
        let p = self.buf(f);
        let n = page::nslots(p);
        if page::level(p) != level || page::is_leaf(p) != (level == 0) {
            return Err(format!("page {}: wrong level or kind", child.addr));
        }
        if n == 0 && (level > 0 || self.height > 1) {
            return Err(format!("page {}: empty", child.addr));
        }
        if level > 0 {
            let mut keys = 0;
            for i in 0..n {
                // entry 0 also takes the keys below its own key, so its range starts where the parent's does
                let from = if i == 0 { low } else { Some(page::key(p, i)) };
                if i > 0 && low.is_some_and(|low| page::key(p, i) <= low) {
                    return Err(format!("page {}: separator below its range", child.addr));
                }
                keys += self.check_page(page::child(p, i), level - 1, from, last, seen)?;
            }
            return Ok(keys);
        }
        for i in 0..n {
            let k = page::key(p, i);
            if low.is_some_and(|low| k < low) {
                return Err(format!("page {}: key below its range", child.addr));
            }
            if last.as_deref().is_some_and(|last| last >= k) {
                return Err(format!("page {}: keys out of order", child.addr));
            }
            *last = Some(k.to_vec());
        }
        Ok(n)
    }

    /// Levels of the tree: 1 when the root is a leaf.
    pub fn height(&self) -> u8 {
        self.height
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use bt_io::sim::{Rng, SimDevice};
    use std::collections::BTreeMap;

    pub const PSZ: usize = 4096;

    pub fn tree() -> Tree<SimDevice> {
        Tree::new(SimDevice::new(4096, 16, 0), Config { page_size: PSZ }).unwrap()
    }

    /// A key that sorts like `n` and is `len` bytes long.
    pub fn key(n: u64, len: usize) -> Vec<u8> {
        let mut k = format!("{n:08}").into_bytes();
        k.resize(len.max(8), b'.');
        k
    }

    fn assert_same(t: &Tree<SimDevice>, model: &BTreeMap<Vec<u8>, Vec<u8>>) {
        assert_eq!(t.check(), Ok(model.len()));
        for (k, v) in model {
            assert_eq!(t.get(k).as_deref(), Some(v.as_slice()));
        }
    }

    #[test]
    fn an_empty_tree_finds_nothing() {
        let t = tree();
        assert_eq!(t.get(b"k"), None);
        assert_eq!(t.check(), Ok(0));
        assert_eq!(t.height(), 1);
    }

    #[test]
    fn put_get_del_on_one_leaf() {
        let mut t = tree();
        t.put(b"b", b"2").unwrap();
        t.put(b"a", b"1").unwrap();
        assert_eq!(t.get(b"a").as_deref(), Some(&b"1"[..]));
        t.put(b"a", b"one").unwrap();
        assert_eq!(t.get(b"a").as_deref(), Some(&b"one"[..]));
        assert_eq!(t.get_with(b"b", |v| v.len()), Some(1));
        assert!(t.del(b"a"));
        assert!(!t.del(b"a"));
        assert_eq!(t.get(b"a"), None);
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn the_empty_key_is_a_key() {
        let mut t = tree();
        t.put(b"", b"empty").unwrap();
        t.put(b"a", b"1").unwrap();
        assert_eq!(t.get(b"").as_deref(), Some(&b"empty"[..]));
        assert!(t.del(b""));
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn entries_over_the_limits_are_refused() {
        let mut t = tree();
        let long_key = vec![0; page::max_key(PSZ) + 1];
        assert!(matches!(
            t.put(&long_key, b""),
            Err(Error::KeyTooLong { .. })
        ));
        let big = vec![0; page::max_entry(PSZ)];
        assert!(matches!(
            t.put(b"k", &big),
            Err(Error::EntryTooLarge { .. })
        ));
        assert_eq!(t.put(b"", &big), Ok(()), "exactly the limit fits");
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_bad_page_size_is_refused() {
        for page_size in [1000, 2048, 5000, 65536] {
            let r = Tree::new(SimDevice::new(4096, 16, 0), Config { page_size });
            assert!(matches!(r, Err(Error::BadConfig(_))), "{page_size}");
        }
        let r = Tree::new(SimDevice::new(8192, 16, 0), Config { page_size: 4096 });
        assert!(
            matches!(r, Err(Error::BadConfig(_))),
            "smaller than a block"
        );
    }

    #[test]
    fn the_tree_grows_by_splits_and_keeps_every_key() {
        let mut t = tree();
        let mut model = BTreeMap::new();
        // ascending, descending and the largest entries
        for n in (0..3000).chain((3000..6000).rev()) {
            let (k, v) = (key(n, 8), vec![n as u8; 300]);
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        for n in 6000..6200 {
            let k = key(n, page::max_key(PSZ));
            let v = vec![1; page::max_entry(PSZ) - k.len()];
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        assert!(t.height() >= 3, "height {}", t.height());
        assert_same(&t, &model);
    }

    #[test]
    fn deleting_everything_leaves_one_empty_leaf() {
        let mut t = tree();
        for n in 0..4000 {
            t.put(&key(n, 8), &[0; 200]).unwrap();
        }
        assert!(t.height() >= 3);
        // from the middle outwards, so pages empty in no simple order
        for n in (0..2000).flat_map(|i| [2000 + i, 1999 - i]) {
            assert!(t.del(&key(n, 8)));
        }
        assert_eq!(t.check(), Ok(0));
        assert_eq!(t.height(), 1);
        assert_eq!(t.map.len(), 1, "every other page was dropped");
    }

    #[test]
    fn random_operations_match_a_model() {
        for seed in 0..8 {
            let mut rng = Rng::new(seed);
            let mut t = tree();
            let mut model = BTreeMap::new();
            // phases that grow and phases that shrink, so the height goes up and down
            for phase in 0..6 {
                let del_weight = if phase % 2 == 0 { 2 } else { 7 };
                for _ in 0..3000 {
                    let k = key(rng.below(1500), 8 + rng.below(40) as usize);
                    if rng.below(10) < del_weight {
                        assert_eq!(t.del(&k), model.remove(&k).is_some());
                    } else {
                        let v = rng.bytes_below(900);
                        t.put(&k, &v).unwrap();
                        model.insert(k, v);
                    }
                }
                assert_same(&t, &model);
            }
        }
    }
    #[test]
    fn a_batch_applies_its_operations_in_order() {
        let mut t = tree();
        t.put(b"old", b"1").unwrap();
        let mut b = crate::Batch::new();
        b.put(b"a", b"1")
            .put(b"a", b"2")
            .del(b"old")
            .put(b"b", b"1")
            .del(b"b")
            .del(b"none");
        t.apply(b.ops()).unwrap();
        assert_eq!(
            t.get(b"a").as_deref(),
            Some(&b"2"[..]),
            "the later put wins"
        );
        assert_eq!(t.get(b"old"), None);
        assert_eq!(t.get(b"b"), None, "put then del leaves nothing");
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_batch_with_a_bad_operation_changes_nothing() {
        let mut t = tree();
        t.put(b"keep", b"1").unwrap();
        let mut b = crate::Batch::new();
        b.put(b"new", b"1").del(b"keep").put(b"big", &vec![0; PSZ]);
        assert!(matches!(t.apply(b.ops()), Err(Error::EntryTooLarge { .. })));
        assert_eq!(t.get(b"new"), None);
        assert_eq!(t.get(b"keep").as_deref(), Some(&b"1"[..]));
        let mut b = crate::Batch::new();
        b.put(b"new", b"1").del(&vec![0; PSZ]);
        assert!(matches!(t.apply(b.ops()), Err(Error::KeyTooLong { .. })));
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_batch_may_empty_a_leaf_and_fill_it_again() {
        let mut t = tree();
        for n in 0..2000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        // delete a run of keys that covers whole leaves, then put some of them back, all in one batch
        let mut b = crate::Batch::new();
        for n in 500..900 {
            b.del(&key(n, 8));
        }
        for n in (500..900).step_by(7) {
            b.put(&key(n, 8), b"back");
        }
        t.apply(b.ops()).unwrap();
        assert_eq!(t.check(), Ok(2000 - 400 + 58));
        assert_eq!(t.get(&key(507, 8)).as_deref(), Some(&b"back"[..]));
        assert_eq!(t.get(&key(508, 8)), None);
    }

    #[test]
    fn random_batches_match_a_model() {
        for seed in 0..6 {
            let mut rng = Rng::new(seed);
            let mut t = tree();
            let mut model = BTreeMap::new();
            let mut b = crate::Batch::new();
            for round in 0..1500 {
                b.clear();
                // some rounds mostly delete, so leaves empty inside a batch
                let del_weight = if (round / 100) % 2 == 0 { 3 } else { 8 };
                for _ in 0..1 + rng.below(25) {
                    let k = key(rng.below(1200), 8 + rng.below(30) as usize);
                    if rng.below(10) < del_weight {
                        b.del(&k);
                        model.remove(&k);
                    } else {
                        let v = rng.bytes_below(900);
                        b.put(&k, &v);
                        model.insert(k, v);
                    }
                }
                t.apply(b.ops()).unwrap();
                if round % 100 == 99 {
                    assert_same(&t, &model);
                }
            }
        }
    }
}
