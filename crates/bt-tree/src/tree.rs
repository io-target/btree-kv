//! The tree a caller uses: every call is `async` and loads the pages it needs.
//!
//! Each call is a loop around a step of the core: run the step; if it wants a page, read that page from the device,
//! hand it to the core, and run the step again. A step that wants a page has changed nothing, so running it again is
//! safe.

use crate::batch::Batch;
use crate::core::{Core, Cursor, PageState, Stop, Want};
use crate::event::Event;
use crate::page::ChildRef;
use crate::{Error, Result};
use bt_io::Device;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::ControlFlow;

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

/// Where a flushed tree starts: what [`Tree::open`] needs to find it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Root {
    /// The root page.
    pub page: ChildRef,
    /// Levels of the tree: 1 when the root is a leaf.
    pub height: u8,
    /// The first page address that was never used.
    pub end: u64,
}

/// A B+tree on a device.
///
/// Every call takes `&self`, and many calls may be in flight: while one waits for the device, others run. The rule
/// that keeps this correct is that **no change spans an `.await`**: the core is borrowed only for a step that does not
/// wait, so at every `.await` the tree is whole.
pub struct Tree<D: Device> {
    dev: D,
    core: RefCell<Core<D>>,
    /// Addresses being read from the device, so that no page is read twice at the same time.
    loading: RefCell<HashSet<u64>>,
    /// True while a flush writes pages. Changes wait, so that the flushed tree is the tree of one moment.
    flushing: Cell<bool>,
    /// Notified when a page arrived, a write ended or a flush ended.
    changed: Event,
}

impl<D: Device> std::fmt::Debug for Tree<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.core.borrow().fmt(f)
    }
}

impl<D: Device + Clone> Tree<D> {
    fn with(dev: D, core: Core<D>) -> Self {
        Tree {
            dev,
            core: RefCell::new(core),
            loading: RefCell::default(),
            flushing: Cell::new(false),
            changed: Event::default(),
        }
    }

    /// A new, empty tree on `dev`. Nothing is written before [`Tree::flush`].
    pub fn create(dev: D, cfg: Config) -> Result<Self> {
        Ok(Tree::with(dev.clone(), Core::create(dev, cfg)?))
    }

    /// The tree that [`Tree::flush`] left on `dev`.
    pub fn open(dev: D, cfg: Config, root: Root) -> Result<Self> {
        Ok(Tree::with(dev.clone(), Core::open(dev, cfg, root)?))
    }

    /// Wait until the page a step wants may be usable: read it, or wait for the task that reads or writes it.
    ///
    /// The caller runs its step again afterwards, and comes back here if the page is still not usable.
    async fn make_available(&self, want: Want) -> Result<()> {
        let addr = want.child.addr;
        let (state, psz, block) = {
            let core = self.core.borrow();
            (core.state_of(addr), core.page_size(), core.block_of(addr))
        };
        match state {
            PageState::Ready => return Ok(()),
            PageState::Busy => {
                self.changed.wait().await;
                return Ok(());
            }
            PageState::Absent => {}
        }
        if !self.loading.borrow_mut().insert(addr) {
            // another task reads this page
            self.changed.wait().await;
            return Ok(());
        }
        let (r, buf) = self.dev.read_at(block, self.dev.alloc(psz)).await;
        self.loading.borrow_mut().remove(&addr);
        let r = r
            .map_err(Error::Io)
            .and_then(|()| self.core.borrow_mut().install(want, buf));
        self.changed.notify();
        r
    }

    /// Call `f` with the value of `key`, which lies in a page of the tree. `None`: there is no such key.
    ///
    /// `f` runs while the tree is borrowed: it must not call the tree.
    pub async fn get_with<R>(&self, key: &[u8], f: impl FnOnce(&[u8]) -> R) -> Result<Option<R>> {
        loop {
            let want = {
                let core = self.core.borrow();
                match core.find(key) {
                    Ok(pos) => return Ok(pos.map(|pos| f(core.entry(pos).1))),
                    Err(want) => want,
                }
            };
            self.make_available(want).await?;
        }
    }

    /// A copy of the value of `key`.
    pub async fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.get_with(key, <[u8]>::to_vec).await
    }

    /// Call `f` with the greatest entry whose key is at most `key`. `None`: every key is greater.
    ///
    /// `f` runs while the tree is borrowed: it must not call the tree.
    pub async fn get_le_with<R>(&self, key: &[u8], f: impl FnOnce(&[u8], &[u8]) -> R) -> Result<Option<R>> {
        loop {
            let want = {
                let core = self.core.borrow();
                match core.find_le(key) {
                    Ok(pos) => {
                        return Ok(pos.map(|pos| {
                            let (k, v) = core.entry(pos);
                            f(k, v)
                        }));
                    }
                    Err(want) => want,
                }
            };
            self.make_available(want).await?;
        }
    }

    /// Deliver the entries from the cursor on, in key order, until the range ends or `f` breaks. The slices lie in a
    /// page of the tree. After a break the scan can go on with the same cursor.
    ///
    /// There are no snapshots: other calls run between the leaves of a scan, and the scan sees the tree as it is when
    /// it reaches each leaf. `f` runs while the tree is borrowed: it must not call the tree.
    pub async fn scan(&self, cur: &mut Cursor, mut f: impl FnMut(&[u8], &[u8]) -> ControlFlow<()>) -> Result<()> {
        while !cur.is_done() {
            let step = self.core.borrow().scan_leaf(cur, &mut f);
            match step {
                Ok(ControlFlow::Break(())) => break,
                Ok(ControlFlow::Continue(())) => {}
                Err(want) => self.make_available(want).await?,
            }
        }
        Ok(())
    }

    /// Apply the operations of `batch` in order, all or nothing.
    ///
    /// Other calls see either none or all of the batch: it is applied in one step that does not wait.
    pub async fn apply(&self, batch: &Batch) -> Result<()> {
        loop {
            if self.flushing.get() {
                self.changed.wait().await;
                continue;
            }
            let step = self.core.borrow_mut().apply(batch.ops());
            match step {
                Ok(()) => return Ok(()),
                Err(Stop::Err(e)) => return Err(e),
                Err(Stop::Want(want)) => self.make_available(want).await?,
            }
        }
    }

    /// Set `key` to `val`.
    pub async fn put(&self, key: &[u8], val: &[u8]) -> Result<()> {
        let mut b = Batch::new();
        b.put(key, val);
        self.apply(&b).await
    }

    /// Remove `key`.
    pub async fn del(&self, key: &[u8]) -> Result<()> {
        let mut b = Batch::new();
        b.del(key);
        self.apply(&b).await
    }

    /// Write every changed page to the device and return where the tree now starts.
    ///
    /// The flushed tree is the tree at the moment the flush starts: changes wait until it is done, reads go on. Each
    /// page goes to an address that held no page of the previous flush, a child before its parent, the root last. So
    /// until the caller stores the returned root, the tree of the previous flush is still whole.
    pub async fn flush(&self) -> Result<Root> {
        while self.flushing.replace(true) {
            self.changed.wait().await;
        }
        let r = self.write_dirty().await;
        self.flushing.set(false);
        self.changed.notify();
        r
    }

    async fn write_dirty(&self) -> Result<Root> {
        let order = self.core.borrow().dirty_order();
        for d in order {
            let (block, buf) = {
                let mut core = self.core.borrow_mut();
                let (addr, buf) = core.begin_write(d);
                (core.block_of(addr), buf)
            };
            let (r, buf) = self.dev.write_at(block, buf).await;
            self.core.borrow_mut().end_write(d, buf, r.is_ok());
            self.changed.notify();
            r.map_err(Error::Io)?;
        }
        self.dev.sync().await.map_err(Error::Io)?;
        Ok(self.core.borrow().root())
    }

    /// Walk the whole tree, loading what is not in memory, and check its shape. Returns the number of keys.
    pub async fn check(&self) -> Result<usize> {
        loop {
            let step = self.core.borrow().check();
            match step {
                Ok(keys) => return Ok(keys),
                Err(Stop::Err(e)) => return Err(e),
                Err(Stop::Want(want)) => self.make_available(want).await?,
            }
        }
    }

    /// Levels of the tree: 1 when the root is a leaf.
    pub fn height(&self) -> u8 {
        self.core.borrow().root().height
    }

    /// Number of pages in memory.
    pub fn pages_in_memory(&self) -> usize {
        self.core.borrow().pages_in_memory()
    }

    /// Forget every clean page, so that the next use loads it again.
    pub fn evict_clean(&self) {
        self.core.borrow_mut().evict_clean();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::page;
    use bt_io::sim::{Rng, SimDevice, block_on};
    use std::collections::BTreeMap;
    use std::rc::Rc;

    pub const PSZ: usize = 4096;
    const CFG: Config = Config { page_size: PSZ };

    /// The tree with blocking calls, for tests.
    pub struct T(pub Tree<Rc<SimDevice>>);

    pub fn tree() -> T {
        T(Tree::create(Rc::new(SimDevice::new(4096, 1 << 16, 0)), CFG).unwrap())
    }

    impl T {
        pub fn put(&mut self, k: &[u8], v: &[u8]) -> Result<()> {
            block_on(self.0.put(k, v))
        }
        pub fn get(&mut self, k: &[u8]) -> Option<Vec<u8>> {
            block_on(self.0.get(k)).unwrap()
        }
        pub fn get_with<R>(&mut self, k: &[u8], f: impl FnOnce(&[u8]) -> R) -> Option<R> {
            block_on(self.0.get_with(k, f)).unwrap()
        }
        pub fn get_le_with<R>(&mut self, k: &[u8], f: impl FnOnce(&[u8], &[u8]) -> R) -> Option<R> {
            block_on(self.0.get_le_with(k, f)).unwrap()
        }
        /// Remove `k` and say whether it was there.
        pub fn del(&mut self, k: &[u8]) -> bool {
            let found = self.get(k).is_some();
            block_on(self.0.del(k)).unwrap();
            found
        }
        pub fn apply(&mut self, b: &Batch) -> Result<()> {
            block_on(self.0.apply(b))
        }
        pub fn scan(&mut self, cur: &mut Cursor, f: impl FnMut(&[u8], &[u8]) -> ControlFlow<()>) {
            block_on(self.0.scan(cur, f)).unwrap()
        }
        pub fn check(&mut self) -> Result<usize> {
            block_on(self.0.check())
        }
        pub fn height(&self) -> u8 {
            self.0.height()
        }
        pub fn flush(&mut self) -> Root {
            block_on(self.0.flush()).unwrap()
        }
        fn dev(&self) -> Rc<SimDevice> {
            self.0.dev.clone()
        }
        /// The tree as a restart finds it: a new tree on the same device, from the latest flush.
        pub fn reopen(&mut self) -> T {
            let root = self.flush();
            T(Tree::open(self.dev(), CFG, root).unwrap())
        }
    }

    /// A key that sorts like `n` and is `len` bytes long.
    pub fn key(n: u64, len: usize) -> Vec<u8> {
        let mut k = format!("{n:08}").into_bytes();
        k.resize(len.max(8), b'.');
        k
    }

    fn assert_same(t: &mut T, model: &BTreeMap<Vec<u8>, Vec<u8>>) {
        assert_eq!(t.check(), Ok(model.len()));
        for (k, v) in model {
            assert_eq!(t.get(k).as_deref(), Some(v.as_slice()));
        }
    }

    #[test]
    fn an_empty_tree_finds_nothing() {
        let mut t = tree();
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
        assert!(matches!(t.put(&long_key, b""), Err(Error::KeyTooLong { .. })));
        let big = vec![0; page::max_entry(PSZ)];
        assert!(matches!(t.put(b"k", &big), Err(Error::EntryTooLarge { .. })));
        assert_eq!(t.put(b"", &big), Ok(()), "exactly the limit fits");
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_bad_page_size_is_refused() {
        for page_size in [1000, 2048, 5000, 65536] {
            let r = Tree::create(Rc::new(SimDevice::new(4096, 16, 0)), Config { page_size });
            assert!(matches!(r, Err(Error::BadConfig(_))), "{page_size}");
        }
        let r = Tree::create(Rc::new(SimDevice::new(8192, 16, 0)), Config { page_size: 4096 });
        assert!(matches!(r, Err(Error::BadConfig(_))), "smaller than a block");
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
        assert_same(&mut t, &model);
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
        assert_eq!(t.0.pages_in_memory(), 1, "every other page was dropped");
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
                assert_same(&mut t, &model);
            }
        }
    }
    #[test]
    fn a_batch_applies_its_operations_in_order() {
        let mut t = tree();
        t.put(b"old", b"1").unwrap();
        let mut b = Batch::new();
        b.put(b"a", b"1")
            .put(b"a", b"2")
            .del(b"old")
            .put(b"b", b"1")
            .del(b"b")
            .del(b"none");
        t.apply(&b).unwrap();
        assert_eq!(t.get(b"a").as_deref(), Some(&b"2"[..]), "the later put wins");
        assert_eq!(t.get(b"old"), None);
        assert_eq!(t.get(b"b"), None, "put then del leaves nothing");
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_batch_with_a_bad_operation_changes_nothing() {
        let mut t = tree();
        t.put(b"keep", b"1").unwrap();
        let mut b = Batch::new();
        b.put(b"new", b"1").del(b"keep").put(b"big", &vec![0; PSZ]);
        assert!(matches!(t.apply(&b), Err(Error::EntryTooLarge { .. })));
        assert_eq!(t.get(b"new"), None);
        assert_eq!(t.get(b"keep").as_deref(), Some(&b"1"[..]));
        let mut b = Batch::new();
        b.put(b"new", b"1").del(&vec![0; PSZ]);
        assert!(matches!(t.apply(&b), Err(Error::KeyTooLong { .. })));
        assert_eq!(t.check(), Ok(1));
    }

    #[test]
    fn a_batch_may_empty_a_leaf_and_fill_it_again() {
        let mut t = tree();
        for n in 0..2000 {
            t.put(&key(n, 8), &[0; 300]).unwrap();
        }
        // delete a run of keys that covers whole leaves, then put some of them back, all in one batch
        let mut b = Batch::new();
        for n in 500..900 {
            b.del(&key(n, 8));
        }
        for n in (500..900).step_by(7) {
            b.put(&key(n, 8), b"back");
        }
        t.apply(&b).unwrap();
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
            let mut b = Batch::new();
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
                t.apply(&b).unwrap();
                if round % 100 == 99 {
                    assert_same(&mut t, &model);
                }
            }
        }
    }

    // ---------------------------------------------------------------- ordered reads

    type Model = BTreeMap<Vec<u8>, Vec<u8>>;

    fn filled(n: u64, rng: &mut Rng) -> (T, Model) {
        let mut t = tree();
        let mut model = Model::new();
        for _ in 0..n {
            let (k, v) = (key(rng.below(5000), 8), rng.bytes_below(700));
            t.put(&k, &v).unwrap();
            model.insert(k, v);
        }
        (t, model)
    }

    fn collect(t: &mut T, cur: &mut Cursor, max: usize) -> Vec<(Vec<u8>, Vec<u8>)> {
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
        let mut t = tree();
        let mut cur = Cursor::new(b"", None);
        assert!(collect(&mut t, &mut cur, usize::MAX).is_empty());
        assert!(cur.is_done());
    }

    #[test]
    fn a_full_scan_delivers_every_entry_in_order() {
        let (mut t, model) = filled(3000, &mut Rng::new(1));
        assert!(t.height() >= 3);
        let got = collect(&mut t, &mut Cursor::new(b"", None), usize::MAX);
        assert_eq!(got, range(&model, b"", None));
    }

    #[test]
    fn a_scan_respects_both_bounds() {
        let mut rng = Rng::new(2);
        let (mut t, model) = filled(3000, &mut rng);
        for _ in 0..300 {
            let (a, b) = (key(rng.below(5200), 8), key(rng.below(5200), 8));
            let end = (rng.below(4) > 0).then_some(b.as_slice());
            let mut cur = Cursor::new(&a, end);
            assert_eq!(collect(&mut t, &mut cur, usize::MAX), range(&model, &a, end));
            assert!(cur.is_done());
        }
    }

    #[test]
    fn a_stopped_scan_goes_on_where_it_stopped() {
        let (mut t, model) = filled(2000, &mut Rng::new(3));
        for chunk in [1, 2, 7, 100] {
            let mut cur = Cursor::new(b"", None);
            let mut got = Vec::new();
            while !cur.is_done() {
                let part = collect(&mut t, &mut cur, chunk);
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
            let part = collect(&mut t, &mut cur, 50);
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
        let (mut t, model) = filled(3000, &mut rng);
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

    // ---------------------------------------------------------------- on the device

    #[test]
    fn a_flushed_tree_is_found_again_by_a_new_tree() {
        let mut rng = Rng::new(9);
        let (mut t, model) = filled(4000, &mut rng);
        let mut again = t.reopen();
        assert_eq!(again.0.pages_in_memory(), 0, "nothing is loaded before it is needed");
        assert_same(&mut again, &model);
        let got = collect(&mut again, &mut Cursor::new(b"", None), usize::MAX);
        assert_eq!(got, range(&model, b"", None));
    }

    #[test]
    fn a_point_read_loads_one_page_per_level() {
        let (mut t, model) = filled(4000, &mut Rng::new(10));
        let mut again = t.reopen();
        let (k, v) = model.iter().next().unwrap();
        assert_eq!(again.get(k).as_ref(), Some(v));
        assert_eq!(again.0.pages_in_memory(), again.height() as usize);
    }

    #[test]
    fn changes_after_a_flush_are_flushed_too() {
        let mut rng = Rng::new(11);
        let (mut t, mut model) = filled(3000, &mut rng);
        for round in 0..5 {
            t.flush();
            if round % 2 == 0 {
                t.0.evict_clean();
            }
            for _ in 0..400 {
                let k = key(rng.below(5000), 8);
                if rng.below(3) == 0 {
                    t.del(&k);
                    model.remove(&k);
                } else {
                    let v = rng.bytes_below(700);
                    t.put(&k, &v).unwrap();
                    model.insert(k, v);
                }
            }
            assert_same(&mut t, &model);
            assert_same(&mut t.reopen(), &model);
        }
    }

    #[test]
    fn a_flush_writes_only_what_changed_and_never_in_place() {
        let (mut t, _) = filled(4000, &mut Rng::new(12));
        let before = t.flush();
        let dev = t.dev();
        let writes = dev.stats().writes;
        t.flush();
        assert_eq!(dev.stats().writes, writes, "nothing changed, nothing written");

        t.put(&key(77, 8), b"new").unwrap();
        let after = t.flush();
        let written = dev.stats().writes - writes;
        assert_eq!(
            written,
            u64::from(t.height()),
            "one page per level: the path to the key"
        );
        assert_ne!(after.page.addr, before.page.addr, "the root moved");

        // the tree of the earlier flush is still whole on the device
        let mut old = T(Tree::open(dev, CFG, before).unwrap());
        assert!(old.check().is_ok());
        assert_ne!(old.get(&key(77, 8)).as_deref(), Some(&b"new"[..]));
    }

    #[test]
    fn a_damaged_page_is_an_error_for_the_reads_that_need_it() {
        let (mut t, model) = filled(4000, &mut Rng::new(13));
        let root = t.flush();
        let dev = t.dev();
        // damage one leaf: the page that holds the first key
        let mut probe = T(Tree::open(dev.clone(), CFG, root).unwrap());
        let (first, _) = model.iter().next().unwrap();
        probe.get(first);
        let leaf = probe.0.core.borrow().loaded_leaves()[0];
        dev.flip_byte(leaf * (PSZ as u64 / 4096), 100);

        let mut t = T(Tree::open(dev, CFG, root).unwrap());
        let bad = block_on(t.0.get(first));
        assert!(matches!(bad, Err(Error::Corrupt(_))), "{bad:?}");
        let (last, v) = model.iter().next_back().unwrap();
        assert_eq!(t.get(last).as_ref(), Some(v), "other pages still work");
    }

    #[test]
    fn a_lost_write_is_found_by_the_checksum_in_the_parent() {
        let (mut t, model) = filled(4000, &mut Rng::new(14));
        t.flush();
        let (k, _) = model.iter().next().unwrap();
        t.put(k, b"changed").unwrap();
        // the first page of the next flush is the leaf: lose that write
        t.dev().lose_write(1);
        let again = t.reopen();
        let got = block_on(again.0.get(k));
        assert!(matches!(got, Err(Error::Corrupt(_))), "{got:?}");
    }

    #[test]
    fn a_full_device_refuses_a_batch_and_changes_nothing() {
        let dev = Rc::new(SimDevice::new(4096, 40, 0));
        let mut t = T(Tree::create(dev, CFG).unwrap());
        let mut n = 0;
        let full = loop {
            match t.put(&key(n, 8), &[0; 900]) {
                Ok(()) => n += 1,
                Err(e) => break e,
            }
        };
        assert_eq!(full, Error::NoSpace);
        assert_eq!(t.check(), Ok(n as usize));
        assert_eq!(t.get(&key(n, 8)), None);
    }

    // ---------------------------------------------------------------- many calls in flight

    use bt_io::sim::Executor;
    use std::cell::RefCell;

    #[test]
    fn readers_in_flight_read_each_page_from_the_device_once() {
        for seed in 0..10 {
            let (mut t, model) = filled(3000, &mut Rng::new(20));
            let again = t.reopen();
            let dev = again.dev();
            let before = dev.stats().reads;
            let mut ex = Executor::new(seed);
            for (k, v) in model.iter().step_by(5) {
                let tree = &again.0;
                ex.spawn(async move {
                    assert_eq!(tree.get(k).await.unwrap().as_ref(), Some(v));
                });
            }
            ex.run();
            drop(ex);
            let read = dev.stats().reads - before;
            assert_eq!(read, again.0.pages_in_memory() as u64, "no page was read twice");
        }
    }

    #[test]
    fn a_batch_is_seen_whole_or_not_at_all() {
        for seed in 0..20 {
            let t = tree();
            block_on(t.0.put(b"a", b"0")).unwrap();
            block_on(t.0.put(b"b", b"0")).unwrap();
            let mut ex = Executor::new(seed);
            for i in 1..20u8 {
                let tree = &t.0;
                ex.spawn(async move {
                    let mut b = Batch::new();
                    b.put(b"a", &[i]).put(b"b", &[i]);
                    tree.apply(&b).await.unwrap();
                });
                ex.spawn(async move {
                    // both keys are in one leaf, so one step of a scan sees them at one moment
                    let mut seen = Vec::new();
                    let mut cur = Cursor::new(b"a", None);
                    let all = |_: &[u8], v: &[u8]| {
                        seen.push(v.to_vec());
                        ControlFlow::Continue(())
                    };
                    tree.scan(&mut cur, all).await.unwrap();
                    assert_eq!(seen[0], seen[1], "half a batch was visible");
                });
            }
            ex.run();
        }
    }

    /// Writers, readers and a flusher in flight. Every flush leaves the tree of one moment on the device.
    #[test]
    fn calls_in_flight_keep_the_tree_and_every_flush_whole() {
        for seed in 0..12 {
            let (mut t, model) = filled(1500, &mut Rng::new(30 + seed));
            // start cold, so that calls wait for pages while others run
            let t = t.reopen();
            let dev = t.dev();
            let tree = &t.0;
            // the batches in the order they were applied, and after how many of them each flush started
            let applied = RefCell::new(Vec::<Batch>::new());
            let flushes = RefCell::new(Vec::<(Root, usize)>::new());
            let mut ex = Executor::new(seed);
            for w in 0..6u64 {
                let applied = &applied;
                ex.spawn(async move {
                    let mut rng = Rng::new(1000 * seed + w);
                    for _ in 0..40 {
                        let mut b = Batch::new();
                        for _ in 0..1 + rng.below(8) {
                            let k = key(rng.below(5000), 8);
                            if rng.below(3) == 0 {
                                b.del(&k);
                            } else {
                                b.put(&k, &rng.bytes_below(700));
                            }
                        }
                        tree.apply(&b).await.unwrap();
                        // no await since the batch was applied: this is the order of application
                        applied.borrow_mut().push(b);
                    }
                });
            }
            for r in 0..3u64 {
                ex.spawn(async move {
                    let mut rng = Rng::new(2000 * seed + r);
                    for _ in 0..150 {
                        tree.get(&key(rng.below(5000), 8)).await.unwrap();
                    }
                });
            }
            let (applied_ref, flushes_ref) = (&applied, &flushes);
            ex.spawn(async move {
                for _ in 0..6 {
                    // one flusher, so the flush starts in this step: after exactly these batches
                    let before = applied_ref.borrow().len();
                    let root = tree.flush().await.unwrap();
                    flushes_ref.borrow_mut().push((root, before));
                    for _ in 0..30 {
                        tree.get(b"x").await.unwrap();
                    }
                }
            });
            ex.run();
            drop(ex);

            let state_after = |n: usize| {
                let mut m = model.clone();
                for b in &applied.borrow()[..n] {
                    for op in b.ops() {
                        match op {
                            crate::Op::Put { key, val } => m.insert(key.to_vec(), val.to_vec()),
                            crate::Op::Del { key } => m.remove(key),
                        };
                    }
                }
                m
            };
            let total = applied.borrow().len();
            assert_eq!(total, 240);
            assert_same(
                &mut T(Tree::open(dev.clone(), CFG, block_on(tree.flush()).unwrap()).unwrap()),
                &state_after(total),
            );
            for &(root, n) in flushes.borrow().iter() {
                let mut old = T(Tree::open(dev.clone(), CFG, root).unwrap());
                assert_same(&mut old, &state_after(n));
            }
        }
    }
}
