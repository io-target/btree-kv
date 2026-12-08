//! An embedded, async key-value store: a copy-on-write B+tree plus a write-ahead log.
//!
//! The engine is generic over a [`io::Device`] and an [`io::Clock`], never spawns a task or a thread, and leaves the
//! runtime to the caller. See `docs/architecture.md` for the shape and `docs/design.md` for every decision.
//!
//! The modules are layers. A lower layer never names a higher one:
//!
//! | Module | Job | Uses |
//! |---|---|---|
//! | [`io`] | `Device` and `Clock` traits, the buffer trait, device-slice adapter, simulated device | nothing |
//! | [`wal`] | A ring of opaque records on a device region | `io` |
//! | [`tree`] | Pages, page cache, the seven operations, checkpoint images | `io` |
//! | [`kv`] | Batches, commit, recovery, checkpoint driver, caller hooks | all three |
//!
//! With the feature `uring` (Linux), `uring` adds a [`io::Device`] on io_uring. It names only [`io`], and no layer
//! names it.
//!
//! **No `unsafe` code.** Without the feature `uring` the crate forbids it. With `uring` it is denied everywhere but in
//! that one module, which hands buffer pointers to the kernel.

#![cfg_attr(not(feature = "uring"), forbid(unsafe_code))]

pub mod io;
pub mod kv;
pub mod tree;
#[cfg(all(feature = "uring", target_os = "linux"))]
#[allow(unsafe_code)] // the one module that needs it: see the crate docs
pub mod uring;
pub mod wal;
