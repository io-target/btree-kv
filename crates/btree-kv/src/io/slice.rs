use crate::io::{Device, Error, Geometry, IoResult, Result};

/// A range of blocks of a device, seen as a device of its own.
///
/// It lets one device hold several regions (a log and a page area) while each user sees block 0 as its first block
/// and cannot reach outside its range.
#[derive(Clone, Debug)]
pub struct Slice<D> {
    dev: D,
    start: u64,
    blocks: u64,
}

impl<D: Device> Slice<D> {
    /// The `blocks` blocks of `dev` that start at `start`.
    pub fn new(dev: D, start: u64, blocks: u64) -> Result<Self> {
        match start.checked_add(blocks) {
            Some(end) if end <= dev.geometry().blocks => Ok(Slice { dev, start, blocks }),
            _ => Err(Error::OutOfRange {
                block: start,
                blocks: u32::try_from(blocks).unwrap_or(u32::MAX),
            }),
        }
    }
}

impl<D: Device> Device for Slice<D> {
    type Buf = D::Buf;

    fn geometry(&self) -> Geometry {
        Geometry {
            blocks: self.blocks,
            ..self.dev.geometry()
        }
    }

    fn alloc(&self, len: usize) -> Self::Buf {
        self.dev.alloc(len)
    }

    fn alloc_for_read(&self, len: usize) -> Self::Buf {
        self.dev.alloc_for_read(len)
    }

    async fn read_at(&self, block: u64, buf: Self::Buf) -> IoResult<Self::Buf> {
        if let Err(e) = self.geometry().check(block, buf.as_ref().len()) {
            return (Err(e), buf);
        }
        self.dev.read_at(self.start + block, buf).await
    }

    async fn write_at(&self, block: u64, buf: Self::Buf) -> IoResult<Self::Buf> {
        if let Err(e) = self.geometry().check(block, buf.as_ref().len()) {
            return (Err(e), buf);
        }
        self.dev.write_at(self.start + block, buf).await
    }

    async fn sync(&self) -> Result<()> {
        self.dev.sync().await
    }
}
