//! A device in a plain file, using ordinary positional reads and writes.
//!
//! This is the reference example of a [`Device`]. Its calls block the thread, so it is meant for tests, tools and
//! small stores, not for a busy server: use an io_uring backend there.

use crate::io::{Device, Error, Geometry, IoResult, Result};
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::Path;

#[derive(Debug)]
pub struct FileDevice {
    file: File,
    geo: Geometry,
}

fn io(e: std::io::Error) -> Error {
    Error::Io(e.to_string())
}

/// Give a new file its length, and write every byte of it once, as zero.
///
/// A file that only has a length has no blocks on the drive yet. The file system then gives it blocks at the first
/// write to each part of it, and a sync after such a write waits for the journal of the file system. A store on a
/// file like that ran at a quarter of its speed, until every part had been written once. So the file is written
/// here, once: about a second for each gigabyte on a fast drive.
///
/// To make a file without this, make it yourself and open it.
pub(crate) fn fill(file: &File, len: u64) -> std::io::Result<()> {
    file.set_len(len)?;
    let zeros = vec![0u8; 1 << 20];
    let mut at = 0;
    while at < len {
        let n = zeros.len().min(usize::try_from(len - at).unwrap_or(usize::MAX));
        file.write_all_at(&zeros[..n], at)?;
        at += n as u64;
    }
    file.sync_all()
}

impl FileDevice {
    /// Create the file, `blocks` blocks long and reading as zeroes, with all its blocks on the drive. Every byte is
    /// written once, about a second for each gigabyte: a file that only has a length gets its blocks at the first
    /// write to each part, and a sync after such a write waits for the journal of the file system.
    /// It must not exist yet.
    pub fn create(path: &Path, block_size: u32, blocks: u64) -> Result<FileDevice> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(io)?;
        fill(&file, u64::from(block_size) * blocks).map_err(io)?;
        Ok(FileDevice::with(file, block_size, blocks))
    }

    /// Open an existing file. Its length gives the number of blocks.
    pub fn open(path: &Path, block_size: u32) -> Result<FileDevice> {
        let file = OpenOptions::new().read(true).write(true).open(path).map_err(io)?;
        let blocks = file.metadata().map_err(io)?.len() / u64::from(block_size);
        Ok(FileDevice::with(file, block_size, blocks))
    }

    fn with(file: File, block_size: u32, blocks: u64) -> FileDevice {
        let geo = Geometry {
            block_size,
            blocks,
            max_transfer: 256,
        };
        FileDevice { file, geo }
    }

    fn offset(&self, block: u64) -> u64 {
        block * u64::from(self.geo.block_size)
    }
}

impl Device for FileDevice {
    type Buf = Vec<u8>;

    fn geometry(&self) -> Geometry {
        self.geo
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        vec![0; len]
    }

    async fn read_at(&self, block: u64, mut buf: Vec<u8>) -> IoResult<Vec<u8>> {
        if let Err(e) = self.geo.check(block, buf.len()) {
            return (Err(e), buf);
        }
        let r = self.file.read_exact_at(&mut buf, self.offset(block));
        (r.map_err(io), buf)
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        if let Err(e) = self.geo.check(block, buf.len()) {
            return (Err(e), buf);
        }
        let r = self.file.write_all_at(&buf, self.offset(block));
        (r.map_err(io), buf)
    }

    /// A write to a plain file may sit in the page cache: this is where it reaches the media.
    async fn sync(&self) -> Result<()> {
        self.file.sync_data().map_err(io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::sim::block_on;

    #[test]
    fn a_new_file_has_all_its_blocks_on_the_drive() {
        use std::os::unix::fs::MetadataExt;
        let path = std::env::temp_dir().join(format!("btree-kv-file-fill-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let d = FileDevice::create(&path, 4096, 256).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        // a file with a length and no blocks would say 0 here
        assert_eq!(meta.len(), 256 * 4096);
        assert!(
            meta.blocks() * 512 >= meta.len(),
            "{} blocks of 512 bytes",
            meta.blocks()
        );
        let (r, buf) = block_on(d.read_at(255, vec![1; 4096]));
        r.unwrap();
        assert_eq!(buf, vec![0; 4096]);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_file_keeps_what_was_written_across_reopen() {
        let path = std::env::temp_dir().join(format!("btree-kv-file-test-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let d = FileDevice::create(&path, 4096, 8).unwrap();
            assert_eq!(d.geometry().blocks, 8);
            assert!(FileDevice::create(&path, 4096, 8).is_err(), "it exists now");
            block_on(d.write_at(3, vec![7; 8192])).0.unwrap();
            block_on(d.sync()).unwrap();
            let (r, _) = block_on(d.write_at(7, vec![1; 8192]));
            assert!(matches!(r, Err(Error::OutOfRange { .. })));
        }
        let d = FileDevice::open(&path, 4096).unwrap();
        assert_eq!(d.geometry().blocks, 8);
        let (r, buf) = block_on(d.read_at(3, d.alloc(8192)));
        assert_eq!((r, buf), (Ok(()), vec![7; 8192]));
        let (r, buf) = block_on(d.read_at(0, d.alloc(4096)));
        assert_eq!((r, buf), (Ok(()), vec![0; 4096]), "unwritten blocks read as zeroes");
        std::fs::remove_file(&path).unwrap();
    }
}
