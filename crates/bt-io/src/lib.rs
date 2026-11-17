//! I/O traits of the btree engine.
//!
//! The engine never talks to a file or a drive directly. It talks to a [`Device`] and a [`Clock`], and the caller
//! chooses what stands behind them: a plain file, a block device, or the simulated device of [`sim`].
//!
//! Three rules shape these traits (see `docs/design.md`):
//!
//! * **The device owns its buffers.** [`Device::Buf`] is the device's own type, so a backend can use memory it must
//!   allocate itself (registered or DMA memory). A buffer goes into a call by value and comes back with the result.
//! * **Many calls may be in flight.** Every method takes `&self`.
//! * **No runtime.** The futures need not be `Send`, and nothing here spawns a task or a thread.

mod clock;
mod crc;
mod device;
mod event;
pub mod file;
pub mod sim;
mod slice;

pub use clock::Clock;
pub use crc::crc32c;
pub use device::{Device, Error, Geometry, IoBuf, IoResult, Result};
pub use event::{Event, Wait};
pub use slice::Slice;
