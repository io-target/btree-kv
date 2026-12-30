use std::fmt;
use std::rc::Rc;

#[cfg(feature = "verify")]
pub(super) mod proof;

/// A buffer a [`Device`] reads into and writes from. Its length is a whole number of blocks.
///
/// A rule for whoever implements it: `as_ref` and `as_mut` give the same bytes each time, until they are written
/// through `as_mut`. The tree checks a page once, when it comes from the device, and trusts its bytes after that.
pub trait IoBuf: AsRef<[u8]> + AsMut<[u8]> + 'static {
    /// The buffer as shared bytes that no longer change, for example a page that was read and goes out to a network.
    ///
    /// A buffer type that can hand its memory over does so without a copy, and the memory is freed when the last
    /// owner of the bytes drops them. The default copies.
    #[cfg(feature = "bytes")]
    fn into_shared(self) -> bytes::Bytes
    where
        Self: Sized,
    {
        bytes::Bytes::copy_from_slice(self.as_ref())
    }
}

impl IoBuf for Vec<u8> {
    #[cfg(feature = "bytes")]
    fn into_shared(self) -> bytes::Bytes {
        bytes::Bytes::from(self)
    }
}

/// The shape of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// Bytes per block. Every offset and length is in whole blocks.
    pub block_size: u32,
    /// Number of blocks.
    pub blocks: u64,
    /// Largest number of blocks one read or write may carry.
    pub max_transfer: u32,
}

impl Geometry {
    /// Number of blocks a buffer of `len` bytes covers at `block`, or why such a transfer is not allowed.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::check_post(*self, block, len, r)))]
    pub fn check(&self, block: u64, len: usize) -> Result<u32> {
        let bs = self.block_size as usize;
        if len == 0 || !len.is_multiple_of(bs) || len / bs > self.max_transfer as usize {
            return Err(Error::BadLength { len });
        }
        let n = (len / bs) as u32;
        match block.checked_add(u64::from(n)) {
            Some(end) if end <= self.blocks => Ok(n),
            _ => Err(Error::OutOfRange { block, blocks: n }),
        }
    }

    /// Whether the `blocks` blocks from `start` on lie inside the device, or why not.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures proof::region_post(*self, start, blocks, r)))]
    pub(crate) fn check_region(&self, start: u64, blocks: u64) -> Result<()> {
        match start.checked_add(blocks) {
            Some(end) if end <= self.blocks => Ok(()),
            _ => Err(Error::OutOfRange {
                block: start,
                blocks: u32::try_from(blocks).unwrap_or(u32::MAX),
            }),
        }
    }
}

/// Why a device call failed. New variants may come in a minor release.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The transfer does not lie inside the device.
    OutOfRange { block: u64, blocks: u32 },
    /// The buffer is empty, not a whole number of blocks, or longer than `max_transfer`.
    BadLength { len: usize },
    /// The device stopped working (a crash in the simulator, a failed drive).
    Dead,
    /// An error reported by the backend.
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::OutOfRange { block, blocks } => {
                write!(f, "{blocks} blocks at block {block} are outside the device")
            }
            Error::BadLength { len } => write!(f, "bad transfer length {len}"),
            Error::Dead => f.write_str("the device is dead"),
            Error::Io(m) => write!(f, "device error: {m}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// The outcome of a transfer together with the buffer that was passed in.
pub type IoResult<B> = (Result<()>, B);

/// A block device, or anything that can stand in for one.
///
/// A write that completed is expected to be durable only after [`Device::sync`] returns. A write-through backend makes
/// `sync` return at once; the engine calls it at its durability points either way. If the run before could leave writes
/// that are not durable yet, such a backend makes them durable when it is opened: the engine trusts what it reads.
#[expect(
    async_fn_in_trait,
    reason = "one thread owns a device handle: the futures need not be Send"
)]
pub trait Device {
    type Buf: IoBuf;

    fn geometry(&self) -> Geometry;

    /// A zeroed buffer of `len` bytes for this device.
    fn alloc(&self, len: usize) -> Self::Buf;

    /// A buffer of `len` bytes for a read. Its content is not defined, because [`Device::read_at`] fills all of it:
    /// a device that keeps its buffers may hand one out again without clearing it first.
    fn alloc_for_read(&self, len: usize) -> Self::Buf {
        self.alloc(len)
    }

    /// Fill `buf` from the blocks starting at `block`.
    async fn read_at(&self, block: u64, buf: Self::Buf) -> IoResult<Self::Buf>;

    /// Write `buf` to the blocks starting at `block`.
    async fn write_at(&self, block: u64, buf: Self::Buf) -> IoResult<Self::Buf>;

    /// Return when every completed write is on stable media.
    async fn sync(&self) -> Result<()>;

    /// Return when every request that was started before this call has ended, also one whose call was dropped before
    /// it completed. Then no write of an earlier user of the device can land later, on top of a newer one. The engine
    /// calls it before it reads or formats a device.
    ///
    /// The default returns at once. That is right for a device that ends a request inside its call, or that throws
    /// the request of a dropped call away. A device that wraps another one must pass the call on: with the default it
    /// would hide the requests of the device inside.
    async fn quiesce(&self) -> Result<()> {
        Ok(())
    }

    /// A buffer for [`Device::write_at`] that uses the memory of `bytes` with no copy. `None`: this device cannot do
    /// that for these bytes (it needs another buffer type, another alignment or length); the caller copies them into
    /// a buffer from [`Device::alloc`].
    #[cfg(feature = "bytes")]
    fn view(&self, bytes: &bytes::Bytes) -> Option<Self::Buf> {
        let _ = bytes;
        None
    }
}

macro_rules! forward_device {
    ($ty:ty) => {
        impl<D: Device + ?Sized> Device for $ty {
            type Buf = D::Buf;

            fn geometry(&self) -> Geometry {
                (**self).geometry()
            }
            fn alloc(&self, len: usize) -> Self::Buf {
                (**self).alloc(len)
            }
            fn alloc_for_read(&self, len: usize) -> Self::Buf {
                (**self).alloc_for_read(len)
            }
            async fn read_at(&self, block: u64, buf: Self::Buf) -> IoResult<Self::Buf> {
                (**self).read_at(block, buf).await
            }
            async fn write_at(&self, block: u64, buf: Self::Buf) -> IoResult<Self::Buf> {
                (**self).write_at(block, buf).await
            }
            async fn sync(&self) -> Result<()> {
                (**self).sync().await
            }
            async fn quiesce(&self) -> Result<()> {
                (**self).quiesce().await
            }
            #[cfg(feature = "bytes")]
            fn view(&self, bytes: &bytes::Bytes) -> Option<Self::Buf> {
                (**self).view(bytes)
            }
        }
    };
}

// Verus panics on these two impls (verus-lang/verus#3455), so it does not see them. No body differs for it, and the
// library does not use them. The `cfg` goes away when Verus is fixed.
#[cfg(not(verus_only))]
forward_device!(&D);
#[cfg(not(verus_only))]
forward_device!(Rc<D>);

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "bytes")]
    #[test]
    fn a_vec_becomes_shared_bytes_without_a_copy_and_other_buffers_by_one() {
        struct Plain(Vec<u8>);
        impl AsRef<[u8]> for Plain {
            fn as_ref(&self) -> &[u8] {
                &self.0
            }
        }
        impl AsMut<[u8]> for Plain {
            fn as_mut(&mut self) -> &mut [u8] {
                &mut self.0
            }
        }
        impl IoBuf for Plain {}

        let v = vec![7u8; 4096];
        let at = v.as_ptr();
        let shared = v.into_shared();
        assert_eq!(
            (shared.as_ptr(), &shared[..]),
            (at, &[7u8; 4096][..]),
            "the same memory"
        );
        let p = Plain(vec![8; 16]);
        let at = p.0.as_ptr();
        let shared = p.into_shared();
        assert!(shared.as_ptr() != at && shared[..] == [8; 16], "a copy");
    }

    #[cfg(feature = "bytes")]
    #[test]
    fn a_device_that_cannot_borrow_bytes_says_so() {
        let dev = crate::io::sim::SimDevice::new(4096, 8, 0);
        let bytes = bytes::Bytes::from(vec![1u8; 4096]);
        assert!(dev.view(&bytes).is_none());
        assert!(Rc::new(dev).view(&bytes).is_none(), "through a handle too");
    }

    const GEO: Geometry = Geometry {
        block_size: 4096,
        blocks: 100,
        max_transfer: 8,
    };

    #[test]
    fn check_accepts_whole_blocks_inside_the_device() {
        assert_eq!(GEO.check(0, 4096), Ok(1));
        assert_eq!(GEO.check(92, 8 * 4096), Ok(8));
    }

    #[test]
    fn check_rejects_bad_lengths() {
        for len in [0, 1, 4095, 4097, 9 * 4096] {
            assert_eq!(GEO.check(0, len), Err(Error::BadLength { len }));
        }
    }

    #[test]
    fn check_rejects_transfers_past_the_end() {
        let past = Error::OutOfRange { block: 99, blocks: 2 };
        assert_eq!(GEO.check(99, 2 * 4096), Err(past));
        assert!(GEO.check(u64::MAX, 4096).is_err());
    }

    #[test]
    fn check_region_accepts_regions_up_to_the_end_and_names_the_others() {
        assert_eq!(GEO.check_region(0, 100), Ok(()));
        assert_eq!(GEO.check_region(100, 0), Ok(()));
        let past = Error::OutOfRange { block: 99, blocks: 2 };
        assert_eq!(GEO.check_region(99, 2), Err(past));
        let huge = Error::OutOfRange {
            block: 1,
            blocks: u32::MAX,
        };
        assert_eq!(GEO.check_region(1, u64::MAX), Err(huge));
    }
}
