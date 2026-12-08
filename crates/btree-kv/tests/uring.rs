//! The store on a real file, through io_uring: every mode, write, crash-free reopen and recover. Only the public API.

#![cfg(all(feature = "uring", target_os = "linux"))]

use btree_kv::io::sim::{Rng, block_on};
use btree_kv::kv::{Config, ScanCursor, Store};
use btree_kv::uring::{Durability, Options, UringDevice};
use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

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
    let cfg = Config {
        page_size: 4096,
        cache_pages: 256,
        delta_cap: 16 << 20,
        log_blocks: 1024,
        id: 9,
        checkpoint_interval: Duration::from_secs(5),
        checkpoint_log_percent: Config::LOG_SHARE,
        checkpoint_dirty_percent: Config::DIRTY_SHARE,
    };
    let mut model = BTreeMap::new();
    {
        let dev = Rc::new(UringDevice::create_with(&tmp.0, 4096, 1 << 14, opts).unwrap());
        let s = block_on(Store::create(dev.clone(), cfg)).unwrap();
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
            block_on(s.commit(b)).unwrap();
        }
        assert!(s.checkpointed_lsn() > 0, "the log wrapped and checkpoints ran");
        // with an arena the engine's own buffers are pieces of it: its requests go as fixed ones
        assert_eq!(dev.fixed_requests() > 0, opts.arena > 0, "{opts:?}");
    }
    // a new process would do this: open the file and recover
    let dev = Rc::new(UringDevice::open_with(&tmp.0, 4096, 1 << 14, opts).unwrap());
    let s = block_on(Store::open(dev, cfg, |_, _| {})).unwrap();
    let mut got = BTreeMap::new();
    let all = |k: &[u8], v: &[u8]| {
        got.insert(k.to_vec(), v.to_vec());
        ControlFlow::Continue(())
    };
    block_on(s.scan(&mut ScanCursor::new(b"", None), all)).unwrap();
    assert_eq!(got, model);
    assert_eq!(block_on(s.check()), Ok(model.len()));
}
