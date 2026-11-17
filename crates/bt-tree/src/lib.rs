//! A B+tree over a `bt-io` device.
//!
//! See `docs/design.md`.

mod batch;
mod error;
pub mod page;
mod tree;

pub use batch::{Batch, Op, Ops, decode};
pub use error::{Error, Result};
pub use tree::{Config, Cursor, Tree};
