//! The write-cost benchmark of `btree-kv` on a real file or block device, through io_uring.
//!
//! ```text
//! cargo run --release -p btree-kv --features uring --example bench_uring -- <path> [buffered|sync|write-through|fua]
//! ```
//!
//! `<path>` is created if it is not there, and **overwritten** if it is: 2 GiB from its start, or `BT_STORE_GB` gibibytes. The second argument
//! says how writes become durable (see `btree_kv::uring::Durability`); all but `buffered` use direct I/O. The default is
//! `sync`: direct I/O with an `fdatasync` at every durability point, which is right for any drive.

#![forbid(unsafe_code)]

// io_uring is a Linux interface; elsewhere this example only says so
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("bench_uring needs Linux: io_uring is a Linux interface");
}

#[cfg(target_os = "linux")]
mod common;

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use crate::common::{self, Runner, Task};
    use btree_kv::io::Clock;
    use btree_kv::uring::{Durability, Options, UringDevice};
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
    /// With `BT_POLL=1` it does not sleep: it looks at the device in a loop until a task is woken.
    struct Waiting(Rc<UringDevice>, bool);

    impl Waiting {
        /// Let the device complete something: by sleeping until it does, or by looking at it a number of times. Either
        /// way the caller polls its tasks again afterwards, which is also what makes a sleep of [`WallClock`] end.
        fn idle(&self, woken: &Woken) {
            if !self.1 {
                return self.0.wait().unwrap();
            }
            for _ in 0..256 {
                self.0.poll().unwrap();
                if woken.0.load(Ordering::Relaxed) {
                    break;
                }
                std::hint::spin_loop();
            }
        }
    }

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
                    self.idle(&woken);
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
                self.idle(&Woken(AtomicBool::new(false)));
            }
        }
    }

    pub fn main() {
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
                drop(UringDevice::create_with(&path, common::BLOCK, common::blocks(), opts).unwrap());
            }
            let dev = Rc::new(UringDevice::open_with(&path, common::BLOCK, common::blocks(), opts).unwrap());
            eprintln!("  arena registered: {}", dev.arena_registered());
            (dev.clone(), Waiting(dev, std::env::var_os("BT_POLL").is_some()))
        });
    }
}
