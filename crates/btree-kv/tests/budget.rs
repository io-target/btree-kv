//! The allocation budget of the engine, enforced by counting.
//!
//! A read of a page that is in memory must not allocate at all. A commit may allocate only a small, fixed number of
//! times, however large the store is.
//!
//! The one file of the crate with `unsafe` outside `uring`: `GlobalAlloc` is an unsafe trait. The counting allocator
//! counts only this test. Each file in `tests/` is a program of its own, and this one has one test function.

// The workspace denies `unsafe`; a global allocator cannot be written without it.
#![allow(unsafe_code)]

use btree_kv::sim::{SimDevice, block_on};
use btree_kv::{Config, ScanCursor, Store};
use std::alloc::{GlobalAlloc, Layout, System};
use std::ops::ControlFlow;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

struct Counting;

static ALLOCS: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call is passed to the system allocator unchanged; the counter has no effect on memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller upholds the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System.alloc` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller upholds the contract of `realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Allocations made while `f` runs. The tests of this file must not run at the same time: see `main`.
fn allocations<R>(f: impl FnOnce() -> R) -> (u64, R) {
    let before = ALLOCS.load(Ordering::Relaxed);
    let r = f();
    (ALLOCS.load(Ordering::Relaxed) - before, r)
}

fn key(n: u64) -> Vec<u8> {
    format!("key{n:08}").into_bytes()
}

fn store(keys: u64) -> Store<Rc<SimDevice>> {
    let mut cfg = Config::default();
    cfg.page_size = 4096;
    cfg.cache_pages = 1 << 14;
    cfg.log_blocks = 4096;
    let s = block_on(Store::create(Rc::new(SimDevice::new(4096, 1 << 15, 0)), cfg)).unwrap();
    for n in 0..keys {
        let mut b = s.batch(&[]);
        b.put(&key(n), &[n as u8; 200]);
        block_on(s.commit(b)).unwrap();
    }
    s
}

fn reads_of_pages_in_memory_do_not_allocate() {
    let s = store(20_000);
    let keys: Vec<_> = (0..20_000).step_by(37).map(key).collect();
    let (n, sum) = allocations(|| {
        let mut sum = 0u64;
        for k in &keys {
            sum += block_on(s.get_with(k, |v| u64::from(v[0]))).unwrap().unwrap();
            block_on(s.get_le_with(k, |_, v| sum += v.len() as u64)).unwrap();
        }
        sum
    });
    assert!(sum > 0);
    assert_eq!(
        n,
        0,
        "{n} allocations for {} point reads and predecessor reads",
        keys.len()
    );

    // a scan allocates only inside its cursor, and reuses that
    let mut cur = ScanCursor::new(b"", None);
    block_on(s.scan(&mut cur, |_, _| ControlFlow::Break(()))).unwrap();
    let (n, seen) = allocations(|| {
        let mut seen = 0u64;
        let count = |_: &[u8], _: &[u8]| {
            seen += 1;
            ControlFlow::Continue(())
        };
        block_on(s.scan(&mut cur, count)).unwrap();
        seen
    });
    assert_eq!(seen, 19_999);
    assert!(n <= 8, "{n} allocations for a scan of {seen} entries");
}

fn a_commit_allocates_a_small_fixed_number_of_times() {
    let per_commit = |keys: u64| {
        let s = store(keys);
        // warm up, so that one-time growth of buffers is not counted
        for round in 0..50u64 {
            let mut b = s.batch(&[]);
            b.put(&key(round * 7 % keys), &[1; 200]);
            block_on(s.commit(b)).unwrap();
        }
        let (n, ()) = allocations(|| {
            for round in 0..200u64 {
                let mut b = s.batch(&[]);
                b.put(&key(round * 13 % keys), &[2; 200]);
                block_on(s.commit(b)).unwrap();
            }
        });
        n as f64 / 200.0
    };
    let (small, large) = (per_commit(2_000), per_commit(40_000));
    assert!(
        small <= 12.0 && large <= 12.0,
        "allocations per commit: {small} and {large}"
    );
    assert!(
        (large - small).abs() <= 2.0,
        "it does not grow with the store: {small} and {large}"
    );
}

/// One test function: the counter is global, so the parts must not run at the same time.
#[test]
fn allocation_budget() {
    reads_of_pages_in_memory_do_not_allocate();
    a_commit_allocates_a_small_fixed_number_of_times();
}
