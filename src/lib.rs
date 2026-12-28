#![doc = include_str!("../README.md")]
//!
//! ## Where things are
//!
//! | Path | What is there |
//! |---|---|
//! | `btree_kv::{Store, Config, ...}` | [`Store`] and the types of its calls: [`Config`], [`WriteBatch`], [`ScanCursor`], [`Stats`], [`Lsn`], and the one [`Error`] |
//! | [`io`] | The [`io::Device`] and [`io::Clock`] traits a caller implements to bring its own I/O, and [`io::file::FileDevice`] |
//! | [`sim`] | A simulated device and clock, in memory, with faults and crashes, and `block_on` for tests |
//! | `uring` | With the feature `uring` (Linux): a [`io::Device`] on io_uring |
//!
//! ## Inside
//!
//! The crate is four layers, one module each. A lower layer never names a higher one:
//!
//! | Module | Job | Uses |
//! |---|---|---|
//! | `io` | `Device` and `Clock` traits, the buffer trait, device-slice adapter, simulated device | nothing |
//! | `wal` | A ring of opaque records on a device region | `io` |
//! | `tree` | Pages, page cache, the seven operations, checkpoint images | `io` |
//! | `kv` | Batches, commit, recovery, checkpoint driver, caller hooks | all three |
//!
//! `uring` names only `io`, and no layer names it. Only `io` (with `sim`) and `uring` are public; the store's types
//! come from `kv` and sit at the crate root. Without the feature `uring` the crate forbids `unsafe`; with it,
//! `unsafe` is denied everywhere but in that one module.

#![cfg_attr(not(feature = "uring"), forbid(unsafe_code))]
// `cargo verus` sets `verus_only`. Stable Rust takes no macro attribute on a loop, which is where an invariant goes.
#![cfg_attr(verus_only, feature(proc_macro_hygiene))]
// And `AsRef` is declared to Verus with the bound that `std` gives it, which stable Rust cannot name yet.
#![cfg_attr(verus_only, feature(sized_hierarchy))]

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
