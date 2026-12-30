//! I/O traits of the btree engine.
//!
//! The engine never talks to a file or a drive directly. It talks to a [`Device`] and a [`Clock`], and the caller
//! chooses what stands behind them: a plain file, a block device, or the simulated device of [`sim`].
//!
//! Three rules shape these traits (see [design.md][design]):
//!
//! * **The device owns its buffers.** [`Device::Buf`] is the device's own type, so a backend can use memory it must
//!   allocate itself (registered or DMA memory). A buffer goes into a call by value and comes back with the result.
//! * **Many calls may be in flight.** Every method takes `&self`.
//! * **No runtime.** The futures need not be `Send`, and nothing here spawns a task or a thread.
//!
//! [design]: https://github.com/io-target/btree/blob/main/docs/design.md#1-io-the-device-and-the-clock

mod clock;
mod crc;
mod device;
mod event;
pub mod file;
pub mod sim;
mod slice;
#[cfg(feature = "verify")]
pub(crate) mod trusted;
#[cfg(verus_only)]
pub(crate) use device::proof::buf;

pub use clock::Clock;
pub use device::{Device, Error, Geometry, IoBuf, IoResult, Result};
// for the layers above, not for callers
pub(crate) use crc::crc32c;
pub(crate) use event::Event;
pub(crate) use slice::Slice;
