//! The write-cost benchmark of `bt-kv` on a real file or block device, through io_uring.
//!
//! ```text
//! cargo run --release -p bt-uring --example bench_uring -- <path> [buffered|sync|write-through|fua]
//! ```
//!
//! `<path>` is created if it is not there, and **overwritten** if it is: 2 GiB from its start. The second argument
//! says how writes become durable (see `bt_uring::Durability`); all but `buffered` use direct I/O. The default is
//! `sync`: direct I/O with an `fdatasync` at every durability point, which is right for any drive.

#[path = "../../bt-kv/examples/common/mod.rs"]
mod common;

use bt_io::Clock;
use bt_uring::{Durability, Options, UringDevice};
use common::{Runner, Task};
use std::future::{Future, poll_fn};
use std::path::PathBuf;
use std::pin::pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

/// Time as the machine has it. A sleep is looked at whenever its task is polled, which the executor below does at
/// every completion of the device.
#[derive(Clone, Copy)]
struct WallClock(Instant);

impl Clock for WallClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    async fn sleep(&self, d: Duration) {
        let until = Instant::now() + d;
        poll_fn(|_| {
            if Instant::now() >= until {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }
}

/// Set when a task was woken: there is something to do before waiting for the device.
struct Woken(AtomicBool);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Polls every task, and when none of them was woken meanwhile, sleeps until the device completes a request.
struct Waiting(Rc<UringDevice>);

impl Runner for Waiting {
    type Clock = WallClock;

    fn clock(&self) -> WallClock {
        WallClock(Instant::now())
    }

    fn run(&self, mut tasks: Vec<Task<'_>>) {
        let woken = Arc::new(Woken(AtomicBool::new(false)));
        let waker = Waker::from(woken.clone());
        let mut cx = Context::from_waker(&waker);
        while !tasks.is_empty() {
            tasks.retain_mut(|task| task.as_mut().poll(&mut cx).is_pending());
            if !woken.0.swap(false, Ordering::Relaxed) {
                self.0.wait().unwrap();
            }
        }
    }

    fn block_on<T>(&self, f: impl Future<Output = T>) -> T {
        let mut f = pin!(f);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(out) = f.as_mut().poll(&mut cx) {
                return out;
            }
            self.0.wait().unwrap();
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next().map(PathBuf::from) else {
        eprintln!("usage: bench_uring <path> [buffered|sync|write-through|fua]   (the path is overwritten)");
        std::process::exit(2);
    };
    // megabytes to register with the ring for the buffers of the engine: `BT_ARENA_MB=0` registers nothing
    let arena = std::env::var("BT_ARENA_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0)
        << 20;
    let opts = match args.next().as_deref().unwrap_or("sync") {
        "buffered" => Options {
            arena,
            ..Options::default()
        },
        "sync" => Options {
            direct: true,
            durability: Durability::Sync,
            arena,
        },
        "write-through" => Options {
            direct: true,
            durability: Durability::WriteThrough,
            arena,
        },
        "fua" => Options {
            direct: true,
            durability: Durability::Fua,
            arena,
        },
        other => panic!("unknown mode {other}"),
    };
    eprintln!("{} with {opts:?}", path.display());
    common::bench("Updates/s", || {
        if !path.exists() {
            drop(UringDevice::create_with(&path, common::BLOCK, common::BLOCKS, opts).unwrap());
        }
        let dev = Rc::new(UringDevice::open_with(&path, common::BLOCK, common::BLOCKS, opts).unwrap());
        eprintln!("  arena registered: {}", dev.arena_registered());
        (dev.clone(), Waiting(dev))
    });
}
