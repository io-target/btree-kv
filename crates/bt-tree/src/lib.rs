//! A B+tree over a `bt-io` device.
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
mod tree;

pub use batch::{Batch, Op, Ops, decode};
pub use core::Cursor;
pub use error::{Error, Result};
pub use tree::{Config, Tree};
