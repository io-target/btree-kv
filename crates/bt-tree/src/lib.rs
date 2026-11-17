//! A B+tree over a `bt-io` device.
//!
//! See `docs/design.md`.

mod batch;
mod core;
mod error;
mod event;
pub mod page;
mod tree;

pub use batch::{Batch, Op, Ops, decode};
pub use core::Cursor;
pub use error::{Error, Result};
pub use tree::{Config, Root, Tree};
