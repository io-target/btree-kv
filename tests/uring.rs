//! The store on a real file, through io_uring: every mode, write, crash-free reopen and recover. Only the public API.

#![cfg(all(feature = "uring", target_os = "linux"))]
#![forbid(unsafe_code)]

use btree_kv::io::Device;
use btree_kv::sim::Rng;
use btree_kv::uring::{Durability, Options, UringDevice};
use btree_kv::{Config, ScanCursor, Store};
use std::collections::BTreeMap;
use std::future::Future;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::pin::pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

/// A fresh path in the temp directory, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let path = std::env::temp_dir().join(format!("btree-kv-uring-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Run one future to its end, and sleep while it waits for the device. `sim::block_on` gives up after a number of
/// polls, which a slow disk can outlast.
fn block_on<F: Future>(dev: &UringDevice, f: F) -> F::Output {
    let mut f = pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        dev.wait().unwrap();
    }
}

/// Through the page cache, and direct with each way to be durable; each without and with a registered arena of 1 MiB.
fn modes() -> Vec<Options> {
    let mut modes = Vec::new();
    for arena in [0, 1 << 20] {
        let mode = |direct, durability| Options {
            direct,
            durability,
            arena,
        };
        modes.push(mode(false, Durability::Sync));
        modes.push(mode(true, Durability::Sync));
        modes.push(mode(true, Durability::WriteThrough));
        modes.push(mode(true, Durability::Fua));
    }
    modes
}

#[test]
fn the_store_runs_on_it() {
    for (m, opts) in modes().into_iter().enumerate() {
        the_store_runs(&format!("store{m}"), opts);
    }
}

fn the_store_runs(name: &str, opts: Options) {
    let tmp = Temp::new(name);
    let mut cfg = Config::default();
    cfg.page_size = 4096;
    cfg.cache_pages = 256;
    cfg.id = 9;
    let mut model = BTreeMap::new();
    {
        let dev = Rc::new(UringDevice::create_with(&tmp.0, 4096, 1 << 14, opts).unwrap());
        let s = block_on(&dev, Store::create(dev.clone(), cfg)).unwrap();
        let mut rng = Rng::new(1);
        for _ in 0..3000 {
            let mut b = s.batch(&[]);
            let k = format!("key{:05}", rng.below(4000)).into_bytes();
            if rng.below(4) == 0 {
                b.del(&k);
                model.remove(&k);
            } else {
                let v = rng.bytes_below(500);
                b.put(&k, &v);
                model.insert(k, v);
            }
            block_on(&dev, s.commit(b)).unwrap();
        }
        assert!(s.checkpointed_lsn() > 0, "the log wrapped and checkpoints ran");
        // with an arena the engine's own buffers are pieces of it: its requests go as fixed ones
        assert_eq!(dev.fixed_requests() > 0, dev.arena_registered(), "{opts:?}");
    }
    // a new process would do this: open the file and recover
    let dev = Rc::new(UringDevice::open_with(&tmp.0, 4096, 1 << 14, opts).unwrap());
    let s = block_on(&dev, Store::open(dev.clone(), cfg, |_, _| {})).unwrap();
    let mut got = BTreeMap::new();
    let all = |k: &[u8], v: &[u8]| {
        got.insert(k.to_vec(), v.to_vec());
        ControlFlow::Continue(())
    };
    block_on(&dev, s.scan(&mut ScanCursor::new(b"", None), all)).unwrap();
    assert_eq!(got, model);
    assert_eq!(block_on(&dev, s.check()), Ok(model.len()));
}

#[test]
fn a_new_store_has_taken_one_log_unit_of_the_arena() {
    let tmp = Temp::new("create-arena");
    let opts = Options {
        arena: 1152 << 10,
        ..Options::default()
    };
    let dev = Rc::new(UringDevice::create_with(&tmp.0, 4096, 1 << 14, opts).unwrap());
    drop(block_on(&dev, Store::create(dev.clone(), Config::default())).unwrap());
    let before = dev.fixed_requests();
    // the largest unit, 64 blocks, uses that piece again, and most of the 288 blocks of the arena are still free
    for blocks in [64, 200] {
        block_on(&dev, dev.read_at(0, dev.alloc(blocks * 4096))).0.unwrap();
    }
    let fixed = if dev.arena_registered() { 2 } else { 0 };
    assert_eq!(dev.fixed_requests() - before, fixed);
}
