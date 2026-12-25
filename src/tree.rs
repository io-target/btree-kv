//! A B+tree over an [`io`](crate::io) device.
//!
//! See `docs/design.md`.

mod addr;
mod alloc;
mod batch;
mod core;
mod delta;
mod error;
mod meta;
pub mod page;
#[allow(clippy::module_inception)] // the async layer; docs/design.md calls it tree.rs
mod tree;
#[cfg(feature = "verify")]
mod trusted;

#[cfg(test)]
pub use batch::Op;
pub use batch::{Batch, decode};
pub use core::Cursor;
pub use error::{Error, Result};
pub use tree::{Config, Tree};
