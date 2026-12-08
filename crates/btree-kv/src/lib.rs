//! An embedded, async key-value store: a copy-on-write B+tree plus a write-ahead log.
//!
//! The engine is generic over a [`io::Device`] and an [`io::Clock`], never spawns a task or a thread, and leaves the
//! runtime to the caller. See [architecture.md][architecture] for the shape and [design.md][design] for every
//! decision.
//!
//! The store is [`Store`]: create or open one on a device with a [`Config`], put changes in a [`WriteBatch`] and
//! commit it, read with `get`, `get_with`, `get_le_with` and `scan`. Every call returns a [`Result`] with the one
//! [`Error`] type.
//!
//! | Path | What is there |
//! |---|---|
//! | `btree_kv::{Store, Config, ...}` | The store and the types of its calls |
//! | [`io`] | The [`io::Device`] and [`io::Clock`] traits a caller implements to bring its own I/O |
//! | [`sim`] | A simulated device and clock, in memory, with faults and crashes, and `block_on` for tests |
//! | `uring` | With the feature `uring` (Linux): a [`io::Device`] on io_uring |
//!
//! Inside, the crate is four layers, one module each. A lower layer never names a higher one:
//!
//! | Module | Job | Uses |
//! |---|---|---|
//! | `io` | `Device` and `Clock` traits, the buffer trait, device-slice adapter, simulated device | nothing |
//! | `wal` | A ring of opaque records on a device region | `io` |
//! | `tree` | Pages, page cache, the seven operations, checkpoint images | `io` |
//! | `kv` | Batches, commit, recovery, checkpoint driver, caller hooks | all three |
//!
//! `uring` names only `io`, and no layer names it. Only `io` (with `sim`) and `uring` are public; the store's types
//! come from `kv` and sit at the crate root.
//!
//! **No `unsafe` code.** Without the feature `uring` the crate forbids it. With `uring` it is denied everywhere but in
//! that one module, which hands buffer pointers to the kernel.
//!
//! [architecture]: https://github.com/io-target/btree/blob/main/docs/architecture.md
//! [design]: https://github.com/io-target/btree/blob/main/docs/design.md

#![cfg_attr(not(feature = "uring"), forbid(unsafe_code))]

pub mod io;
mod kv;
mod tree;
#[cfg(all(feature = "uring", target_os = "linux"))]
#[allow(unsafe_code)] // the one module that needs it: see the crate docs
pub mod uring;
mod wal;

pub use io::sim;
pub use kv::{Config, Error, Result, ScanCursor, Stats, Store, WriteBatch};
pub use wal::Lsn;
