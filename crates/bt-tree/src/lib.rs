//! A B+tree over a `bt-io` device.
//!
//! See `docs/design.md`.

mod error;
pub mod page;
mod tree;

pub use error::{Error, Result};
pub use tree::{Config, Cursor, Tree};
