//! Write cost of the store, in the shape of the runs of the requirement note: create, then overwrite with uniform
//! and skewed keys, with a cache larger than the tree and with a cache a quarter of it.
//!
//! It runs on the simulated device, which is memory: updates per second show CPU cost only. The bytes and the page
//! reads per update do not depend on the device. The same benchmark on a real drive: the example `bench_uring`, with
//! the feature `uring`.
//!
//! `cargo run --release -p btree-kv --example bench`

#![forbid(unsafe_code)]

mod common;

use btree_kv::sim::{Executor, SimClock, SimDevice};
use common::{Runner, Task};
use std::future::Future;
use std::rc::Rc;

struct Sim;

impl Runner for Sim {
    type Clock = SimClock;

    fn clock(&self) -> SimClock {
        let clock = SimClock::new();
        clock.set_auto_advance(true);
        clock
    }

    fn run(&self, tasks: Vec<Task<'_>>) {
        let mut ex = Executor::new(1);
        for task in tasks {
            ex.spawn(task);
        }
        ex.run();
    }

    fn block_on<T>(&self, f: impl Future<Output = T>) -> T {
        btree_kv::sim::block_on(f)
    }
}

fn main() {
    common::bench("Updates/s (CPU only)", || {
        (Rc::new(SimDevice::new(common::BLOCK, common::blocks(), 0)), Sim)
    });
}
