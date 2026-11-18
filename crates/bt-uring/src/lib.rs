//! A [`Device`] on a file or a block device, through io_uring.
//!
//! Many calls can be in flight: each one is a request in the ring, and the kernel completes them in any order.
//!
//! ```text
//! read_at / write_at / sync
//!     first poll:  put the request in the ring, keep its buffer in a slot of the device
//!     every poll:  submit what is new, take what completed, wake the tasks that own it
//!     done:        take the result and the buffer out of the slot
//! ```
//!
//! **Who drives the ring.** Every poll of a call takes completions, so an executor that polls its tasks in a loop needs
//! nothing more. An executor that sleeps until a waker fires must call [`UringDevice::wait`] when it has nothing to run:
//! it blocks until a request completes and wakes its task.
//!
//! **Buffers.** The kernel reads and writes the buffer while a request is in flight, so the device owns the buffer for
//! that time, not the future. A call that is dropped half-way leaves its buffer in the slot until the kernel is done.
//!
//! **Direct I/O.** [`Options::direct`] opens the file with `O_DIRECT`: no page cache, the drive is read and written
//! straight from the buffer. That needs buffers at aligned addresses, so the buffer type of this device is
//! [`AlignedBuf`] in every mode.
//!
//! **When is a write durable?** That depends on the drive, and the caller says which it has: see [`Durability`].

use bt_io::{Device, Error, Geometry, IoBuf, IoResult, Result};
use io_uring::{IoUring, opcode, types};
use std::alloc::Layout;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::future::poll_fn;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr::NonNull;
use std::task::{Poll, Waker};

/// The address every buffer is aligned to: a memory page, which is a multiple of every drive's sector.
const ALIGN: usize = 4096;

/// Zeroed memory at an aligned address, as direct I/O needs it.
///
/// With the feature `bytes` a buffer can also be a view of shared bytes ([`Device::view`]): it then reads that memory
/// and never writes it. Asking such a buffer for `&mut` makes it a buffer of its own first, with a copy.
pub struct AlignedBuf {
    ptr: NonNull<u8>,
    len: usize,
    /// The owner of the memory, if the buffer is a view. `None`: the buffer owns it.
    #[cfg(feature = "bytes")]
    shared: Option<bytes::Bytes>,
}

// SAFETY: a buffer is the only owner of its memory, or a view of `Bytes`, which is `Send` and never written through.
// Nothing in it is tied to a thread.
#[cfg(feature = "bytes")]
unsafe impl Send for AlignedBuf {}

impl AlignedBuf {
    fn from_raw(ptr: NonNull<u8>, len: usize) -> AlignedBuf {
        AlignedBuf {
            ptr,
            len,
            #[cfg(feature = "bytes")]
            shared: None,
        }
    }

    /// A buffer of `len` zero bytes.
    pub fn new(len: usize) -> AlignedBuf {
        if len == 0 {
            // nothing is allocated: an aligned address that is never read or written
            let ptr = NonNull::new(std::ptr::without_provenance_mut(ALIGN)).expect("not null");
            return AlignedBuf::from_raw(ptr, 0);
        }
        let layout = Layout::from_size_align(len, ALIGN).expect("a buffer length");
        // SAFETY: the layout has a size that is not zero.
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        #[cfg(test)]
        tests::LIVE.with(|live| live.set(live.get() + 1));
        match NonNull::new(ptr) {
            Some(ptr) => AlignedBuf::from_raw(ptr, len),
            None => std::alloc::handle_alloc_error(layout),
        }
    }

    /// A buffer with a copy of `bytes`.
    pub fn from_slice(bytes: &[u8]) -> AlignedBuf {
        let mut buf = AlignedBuf::new(bytes.len());
        buf.as_mut().copy_from_slice(bytes);
        buf
    }

    /// True if the memory belongs to this buffer alone.
    fn owned(&self) -> bool {
        #[cfg(feature = "bytes")]
        return self.shared.is_none();
        #[cfg(not(feature = "bytes"))]
        true
    }

    /// Make a view a buffer of its own, with a copy of the bytes: only then may the memory be written.
    fn unshare(&mut self) {
        if !self.owned() {
            *self = AlignedBuf::from_slice(self.as_ref());
        }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        if self.len > 0 && self.owned() {
            #[cfg(test)]
            tests::LIVE.with(|live| live.set(live.get() - 1));
            // SAFETY: the memory came from `alloc_zeroed` with this same layout, and nothing else frees it.
            unsafe { std::alloc::dealloc(self.ptr.as_ptr(), Layout::from_size_align_unchecked(self.len, ALIGN)) };
        }
    }
}

impl AsRef<[u8]> for AlignedBuf {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: `ptr` is valid for `len` initialised bytes: its own zeroed memory, or the memory of the `Bytes` it
        // holds. `self` is borrowed.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl AsMut<[u8]> for AlignedBuf {
    fn as_mut(&mut self) -> &mut [u8] {
        self.unshare();
        // SAFETY: the memory is the buffer's own now, and `self` is borrowed for writing: no other reference exists.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl std::fmt::Debug for AlignedBuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlignedBuf").field("len", &self.len).finish()
    }
}

impl IoBuf for AlignedBuf {
    /// No copy: the bytes own the buffer, and its memory is freed when their last owner drops them.
    #[cfg(feature = "bytes")]
    fn into_shared(mut self) -> bytes::Bytes {
        match self.shared.take() {
            // a view: hand its bytes back. The memory is theirs, so the buffer must not free it when it goes
            Some(bytes) => {
                self.len = 0;
                bytes
            }
            None => bytes::Bytes::from_owner(self),
        }
    }
}

/// What makes a write durable on the drive behind the device. The engine calls `sync` at its durability points in
/// every mode; the mode says what `sync` and a write then do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Durability {
    /// `sync` is an `fdatasync`. Right for any file and any drive; the only right mode without direct I/O.
    #[default]
    Sync,
    /// The drive keeps completed writes through a power loss (power-loss protection, or its write cache is off):
    /// `sync` does nothing. Only with direct I/O, and only on a block device or a file whose blocks are all
    /// allocated: a file system may still hold metadata of a file back.
    WriteThrough,
    /// The drive has a volatile write cache: every write asks for it to be durable when it completes (the kernel
    /// sends it with FUA), and `sync` does nothing. Only with direct I/O, as above.
    Fua,
}

/// How to open a device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Open with `O_DIRECT`.
    pub direct: bool,
    pub durability: Durability,
}

/// A request in flight.
#[derive(Debug)]
struct Slot {
    /// The buffer the kernel uses. It stays here until the request is complete.
    buf: AlignedBuf,
    /// The result, once the kernel is done.
    result: Option<i32>,
    waker: Option<Waker>,
    /// The call was dropped: free the slot when the request completes.
    orphan: bool,
}

/// A file or a block device behind an io_uring.
pub struct UringDevice {
    file: File,
    geo: Geometry,
    opts: Options,
    ring: RefCell<IoUring>,
    slots: RefCell<HashMap<u64, Slot>>,
    next_id: Cell<u64>,
}

impl std::fmt::Debug for UringDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UringDevice")
            .field("geo", &self.geo)
            .finish_non_exhaustive()
    }
}

fn io(e: std::io::Error) -> Error {
    Error::Io(e.to_string())
}

/// What a request does with its buffer.
#[derive(Clone, Copy)]
enum Op {
    Read(u64),
    Write(u64),
    Sync,
}

impl UringDevice {
    /// Create the file, `blocks` blocks long and reading as zeroes. It must not exist yet.
    pub fn create(path: &Path, block_size: u32, blocks: u64) -> Result<UringDevice> {
        UringDevice::create_with(path, block_size, blocks, Options::default())
    }

    /// Open an existing file or block device of `blocks` blocks.
    pub fn open(path: &Path, block_size: u32, blocks: u64) -> Result<UringDevice> {
        UringDevice::open_with(path, block_size, blocks, Options::default())
    }

    /// [`UringDevice::create`] with options.
    pub fn create_with(path: &Path, block_size: u32, blocks: u64, opts: Options) -> Result<UringDevice> {
        let file = Self::options(block_size, opts)?
            .create_new(true)
            .open(path)
            .map_err(io)?;
        file.set_len(u64::from(block_size) * blocks).map_err(io)?;
        UringDevice::with(file, block_size, blocks, opts)
    }

    /// [`UringDevice::open`] with options.
    ///
    /// With direct I/O the block size must be a multiple of the sector size of the drive. The engine's 4 KiB block
    /// is that for every drive: on one with 512-byte sectors a block is eight sectors. Such a block can tear in a
    /// power loss; the checksums of pages and log units find it.
    pub fn open_with(path: &Path, block_size: u32, blocks: u64, opts: Options) -> Result<UringDevice> {
        let file = Self::options(block_size, opts)?.open(path).map_err(io)?;
        UringDevice::with(file, block_size, blocks, opts)
    }

    fn options(block_size: u32, opts: Options) -> Result<OpenOptions> {
        let mut open = OpenOptions::new();
        open.read(true).write(true);
        if opts.direct {
            if !block_size.is_multiple_of(512) {
                return Err(Error::Io("direct I/O needs blocks of whole 512-byte sectors".into()));
            }
            open.custom_flags(libc::O_DIRECT);
        } else if opts.durability != Durability::Sync {
            // through the page cache a completed write is in memory only
            return Err(Error::Io(
                "without direct I/O only `Durability::Sync` keeps writes".into(),
            ));
        }
        Ok(open)
    }

    fn with(file: File, block_size: u32, blocks: u64, opts: Options) -> Result<UringDevice> {
        let geo = Geometry {
            block_size,
            blocks,
            max_transfer: 256,
        };
        Ok(UringDevice {
            file,
            geo,
            opts,
            ring: RefCell::new(IoUring::new(256).map_err(io)?),
            slots: RefCell::default(),
            next_id: Cell::new(1),
        })
    }

    /// Put a request in the ring. `None`: the ring is full right now; the caller tries again at its next poll.
    fn start(&self, op: Op, buf: AlignedBuf) -> std::result::Result<u64, AlignedBuf> {
        let id = self.next_id.get();
        let fd = types::Fd(self.file.as_raw_fd());
        let bs = u64::from(self.geo.block_size);
        let entry = match op {
            Op::Read(block) => opcode::Read::new(fd, buf.ptr.as_ptr(), buf.len as u32)
                .offset(block * bs)
                .build(),
            Op::Write(block) => {
                // with `Fua` the write itself is durable when it completes
                let flags = if self.opts.durability == Durability::Fua {
                    libc::RWF_DSYNC
                } else {
                    0
                };
                opcode::Write::new(fd, buf.ptr.as_ptr(), buf.len as u32)
                    .offset(block * bs)
                    .rw_flags(flags)
                    .build()
            }
            Op::Sync => opcode::Fsync::new(fd).flags(types::FsyncFlags::DATASYNC).build(),
        };
        // SAFETY: the entry points into the memory of `buf`. The buffer is moved into the slot below and its memory
        // stays where it is until the completion of this request has been taken: a slot is removed only then.
        let pushed = unsafe { self.ring.borrow_mut().submission().push(&entry.user_data(id)) };
        if pushed.is_err() {
            return Err(buf);
        }
        self.next_id.set(id + 1);
        let slot = Slot {
            buf,
            result: None,
            waker: None,
            orphan: false,
        };
        self.slots.borrow_mut().insert(id, slot);
        Ok(id)
    }

    /// Hand new requests to the kernel and take the completions that are there. `wait`: block until at least one
    /// request completes, if any is in flight.
    fn drive(&self, wait: bool) -> Result<()> {
        let mut ring = self.ring.borrow_mut();
        let in_flight = self.slots.borrow().values().any(|s| s.result.is_none());
        if wait && in_flight {
            ring.submit_and_wait(1).map_err(io)?;
        } else {
            ring.submit().map_err(io)?;
        }
        let mut slots = self.slots.borrow_mut();
        let mut wake = Vec::new();
        for cqe in ring.completion() {
            let id = cqe.user_data();
            let Some(slot) = slots.get_mut(&id) else {
                continue;
            };
            if slot.orphan {
                slots.remove(&id);
                continue;
            }
            slot.result = Some(cqe.result());
            wake.extend(slot.waker.take());
        }
        drop((slots, ring));
        for w in wake {
            w.wake();
        }
        Ok(())
    }

    /// Block until a request completes, and wake the task that waits for it. For an executor that sleeps until a
    /// waker fires: call this when no task is ready to run. It returns at once if nothing is in flight.
    pub fn wait(&self) -> Result<()> {
        self.drive(true)
    }

    /// Run one request to its end. `expect`: the byte count that means success.
    async fn request(&self, op: Op, buf: AlignedBuf, expect: usize) -> IoResult<AlignedBuf> {
        let mut pending = Some(buf);
        let mut guard = Orphan { dev: self, id: None };
        poll_fn(|cx| {
            if guard.id.is_none() {
                match self.start(op, pending.take().expect("the buffer")) {
                    Ok(id) => guard.id = Some(id),
                    Err(buf) => pending = Some(buf),
                }
            }
            // a ring error before the request started ends the call; afterwards the request must still complete
            if let Err(e) = self.drive(false)
                && let Some(buf) = pending.take()
            {
                return Poll::Ready((Err(e), buf));
            }
            let Some(id) = guard.id else {
                // the ring was full: completions were taken just now, so try again
                cx.waker().wake_by_ref();
                return Poll::Pending;
            };
            let mut slots = self.slots.borrow_mut();
            let slot = slots.get_mut(&id).expect("the slot of a request in flight");
            let Some(result) = slot.result else {
                slot.waker = Some(cx.waker().clone());
                // an executor that only polls: make sure this task is polled again
                cx.waker().wake_by_ref();
                return Poll::Pending;
            };
            let slot = slots.remove(&id).expect("the slot");
            guard.id = None;
            let r = match result {
                n if n < 0 => Err(io(std::io::Error::from_raw_os_error(-n))),
                n if n as usize != expect => Err(Error::Io(format!("{n} of {expect} bytes transferred"))),
                _ => Ok(()),
            };
            Poll::Ready((r, slot.buf))
        })
        .await
    }
}

/// If a call is dropped while its request is in flight, the slot must keep the buffer until the kernel is done.
struct Orphan<'a> {
    dev: &'a UringDevice,
    id: Option<u64>,
}

impl Drop for Orphan<'_> {
    fn drop(&mut self) {
        let Some(id) = self.id else {
            return;
        };
        let mut slots = self.dev.slots.borrow_mut();
        match slots.get_mut(&id) {
            // the kernel is done already: nothing uses the buffer
            Some(slot) if slot.result.is_some() => drop(slots.remove(&id)),
            Some(slot) => slot.orphan = true,
            None => {}
        }
    }
}

impl Device for UringDevice {
    type Buf = AlignedBuf;

    fn geometry(&self) -> Geometry {
        self.geo
    }

    fn alloc(&self, len: usize) -> AlignedBuf {
        AlignedBuf::new(len)
    }

    async fn read_at(&self, block: u64, mut buf: AlignedBuf) -> IoResult<AlignedBuf> {
        if let Err(e) = self.geo.check(block, buf.len) {
            return (Err(e), buf);
        }
        // the kernel writes into the buffer: never into bytes that others share
        buf.unshare();
        let len = buf.len;
        self.request(Op::Read(block), buf, len).await
    }

    async fn write_at(&self, block: u64, buf: AlignedBuf) -> IoResult<AlignedBuf> {
        if let Err(e) = self.geo.check(block, buf.len) {
            return (Err(e), buf);
        }
        let len = buf.len;
        self.request(Op::Write(block), buf, len).await
    }

    async fn sync(&self) -> Result<()> {
        match self.opts.durability {
            Durability::Sync => self.request(Op::Sync, AlignedBuf::new(0), 0).await.0,
            // every completed write is durable already
            Durability::WriteThrough | Durability::Fua => Ok(()),
        }
    }

    /// The bytes as a write buffer with no copy, if they lie at an aligned address and are whole blocks.
    #[cfg(feature = "bytes")]
    fn view(&self, bytes: &bytes::Bytes) -> Option<AlignedBuf> {
        let ptr = NonNull::new(bytes.as_ptr().cast_mut())?;
        let fits = !bytes.is_empty()
            && bytes.len().is_multiple_of(self.geo.block_size as usize)
            && (ptr.as_ptr() as usize).is_multiple_of(ALIGN);
        fits.then(|| AlignedBuf {
            ptr,
            len: bytes.len(),
            shared: Some(bytes.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_io::sim::{Executor, Rng, block_on};
    use bt_kv::{Config, Store};
    use std::collections::BTreeMap;
    use std::ops::ControlFlow;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::Duration;

    /// A fresh path in the temp directory, removed when dropped.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Temp {
            let path = std::env::temp_dir().join(format!("bt-uring-{name}-{}", std::process::id()));
            let _ = std::fs::remove_file(&path);
            Temp(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    thread_local! {
        /// Aligned allocations alive in this thread: a test runs in a thread of its own.
        pub(super) static LIVE: Cell<isize> = const { Cell::new(0) };
    }

    #[cfg(feature = "bytes")]
    #[test]
    fn a_buffer_becomes_shared_bytes_without_a_copy_and_is_freed_with_the_last_owner() {
        let live = || LIVE.with(Cell::get);
        let buf = filled(5, 8192);
        let at = buf.as_ref().as_ptr();
        assert_eq!(live(), 1);
        let shared = buf.into_shared();
        assert_eq!(
            (shared.as_ptr(), &shared[..]),
            (at, &[5u8; 8192][..]),
            "the same memory"
        );
        let (first, second) = (shared.slice(..4096), shared.clone());
        drop(shared);
        drop(first);
        assert_eq!(live(), 1, "an owner is left");
        drop(second);
        assert_eq!(live(), 0, "freed with the last owner");
    }

    #[cfg(feature = "bytes")]
    #[test]
    fn a_write_can_borrow_shared_bytes_and_never_changes_them() {
        let live = || LIVE.with(Cell::get);
        for (m, opts) in MODES.into_iter().enumerate() {
            let tmp = Temp::new(&format!("view{m}"));
            let d = UringDevice::create_with(&tmp.0, 4096, 64, opts).unwrap();
            let bytes = filled(6, 8192).into_shared();
            // whole blocks at an aligned address: no copy
            let view = d.view(&bytes).expect("aligned bytes");
            assert_eq!((view.as_ref().as_ptr(), live()), (bytes.as_ptr(), 1));
            let (r, view) = block_on(d.write_at(2, view));
            r.unwrap();
            let (r, back) = block_on(d.read_at(2, d.alloc(8192)));
            assert_eq!((r, back.as_ref()), (Ok(()), &bytes[..]));
            drop(back);
            // a read into the view, and a change of it, go to a copy: the shared bytes stay as they are
            block_on(d.write_at(9, filled(1, 8192))).0.unwrap();
            let (r, mut read) = block_on(d.read_at(9, view));
            assert_eq!((r, read.as_ref()), (Ok(()), &[1u8; 8192][..]));
            read.as_mut().fill(2);
            let mut view = d.view(&bytes).unwrap();
            view.as_mut()[0] = 3;
            assert_eq!(bytes[..], [6u8; 8192]);
            // a view that comes back as bytes is the same bytes
            assert_eq!(d.view(&bytes).unwrap().into_shared().as_ptr(), bytes.as_ptr());
            // not aligned, or not whole blocks: the caller copies
            assert!(d.view(&bytes.slice(1..4097)).is_none());
            assert!(d.view(&bytes.slice(..100)).is_none());
            assert!(d.view(&bytes::Bytes::new()).is_none());
            drop((read, view, bytes));
            assert_eq!(live(), 0);
        }
    }

    fn filled(byte: u8, len: usize) -> AlignedBuf {
        AlignedBuf::from_slice(&vec![byte; len])
    }

    /// The modes to test: through the page cache, and direct with each way to be durable.
    const MODES: [Options; 4] = [
        Options {
            direct: false,
            durability: Durability::Sync,
        },
        Options {
            direct: true,
            durability: Durability::Sync,
        },
        Options {
            direct: true,
            durability: Durability::WriteThrough,
        },
        Options {
            direct: true,
            durability: Durability::Fua,
        },
    ];

    #[test]
    fn a_buffer_is_aligned_zeroed_and_keeps_what_is_written_to_it() {
        for len in [0, 512, 4096, 8192, 1 << 20] {
            let mut b = AlignedBuf::new(len);
            assert_eq!(b.as_ref().len(), len);
            assert!(b.as_ref().iter().all(|&x| x == 0));
            assert_eq!(b.as_ref().as_ptr() as usize % ALIGN, 0);
            b.as_mut().fill(9);
            assert!(b.as_ref().iter().all(|&x| x == 9));
        }
        assert_eq!(AlignedBuf::from_slice(b"abc").as_ref(), b"abc");
    }

    #[test]
    fn modes_that_would_lose_writes_are_refused() {
        let tmp = Temp::new("refuse");
        for durability in [Durability::WriteThrough, Durability::Fua] {
            let opts = Options {
                direct: false,
                durability,
            };
            assert!(UringDevice::create_with(&tmp.0, 4096, 8, opts).is_err());
            assert!(!tmp.0.exists(), "nothing was made");
        }
        let opts = Options {
            direct: true,
            durability: Durability::Sync,
        };
        assert!(
            UringDevice::create_with(&tmp.0, 1000, 8, opts).is_err(),
            "not whole sectors"
        );
    }

    #[test]
    fn a_write_is_read_back_and_survives_reopen() {
        for (n, opts) in MODES.into_iter().enumerate() {
            let tmp = Temp::new(&format!("rw{n}"));
            {
                let d = UringDevice::create_with(&tmp.0, 4096, 64, opts).unwrap();
                block_on(d.write_at(3, filled(7, 8192))).0.unwrap();
                block_on(d.sync()).unwrap();
                let (r, buf) = block_on(d.read_at(3, d.alloc(8192)));
                assert_eq!((r, buf.as_ref()), (Ok(()), &[7; 8192][..]), "{opts:?}");
                let (r, buf) = block_on(d.read_at(63, d.alloc(8192)));
                assert!(matches!(r, Err(Error::OutOfRange { .. })) && buf.as_ref().len() == 8192);
            }
            let d = UringDevice::open_with(&tmp.0, 4096, 64, opts).unwrap();
            let (r, buf) = block_on(d.read_at(4, d.alloc(4096)));
            assert_eq!((r, buf.as_ref()), (Ok(()), &[7; 4096][..]));
            let (r, buf) = block_on(d.read_at(0, d.alloc(4096)));
            assert_eq!((r, buf.as_ref()), (Ok(()), &[0; 4096][..]));
        }
    }

    #[test]
    fn many_requests_in_flight_complete_with_their_own_data() {
        for (m, opts) in MODES.into_iter().enumerate() {
            let tmp = Temp::new(&format!("many{m}"));
            let d = UringDevice::create_with(&tmp.0, 4096, 1024, opts).unwrap();
            let mut ex = Executor::new(1);
            // more tasks than the ring has entries, so some find it full and try again
            for n in 0..600u64 {
                let d = &d;
                ex.spawn(async move {
                    d.write_at(n, filled(n as u8, 4096)).await.0.unwrap();
                    let (r, buf) = d.read_at(n, d.alloc(4096)).await;
                    assert_eq!((r, buf.as_ref()), (Ok(()), &[n as u8; 4096][..]));
                });
            }
            ex.run();
        }
    }

    #[test]
    fn a_dropped_call_leaves_no_slot_behind() {
        let tmp = Temp::new("drop");
        let d = UringDevice::create(&tmp.0, 4096, 64).unwrap();
        {
            let mut w = std::pin::pin!(d.write_at(0, filled(1, 4096)));
            assert!(bt_io::sim::poll_once(w.as_mut()).is_none() || d.slots.borrow().is_empty());
        }
        // the request is in the kernel; its buffer stays with the device until it completes
        while !d.slots.borrow().is_empty() {
            d.wait().unwrap();
        }
        let (r, buf) = block_on(d.read_at(0, d.alloc(4096)));
        assert_eq!((r, buf.as_ref()), (Ok(()), &[1; 4096][..]));
    }

    #[test]
    fn the_store_runs_on_it() {
        for (m, opts) in MODES.into_iter().enumerate() {
            the_store_runs(&format!("store{m}"), opts);
        }
    }

    fn the_store_runs(name: &str, opts: Options) {
        let tmp = Temp::new(name);
        let cfg = Config {
            page_size: 4096,
            cache_pages: 256,
            delta_cap: 16 << 20,
            log_blocks: 1024,
            id: 9,
            checkpoint_interval: Duration::from_secs(5),
        };
        let mut model = BTreeMap::new();
        {
            let dev = Rc::new(UringDevice::create_with(&tmp.0, 4096, 1 << 14, opts).unwrap());
            let s = block_on(Store::create(dev, cfg)).unwrap();
            let mut rng = Rng::new(1);
            for _ in 0..3000 {
                let mut b = s.batch(&[]);
                let k = format!("key{:05}", rng.below(4000)).into_bytes();
                if rng.below(4) == 0 {
                    b.del(&k);
                    model.remove(&k);
                } else {
                    let v = rng.bytes_below(500);
                    b.put(&k, &v);
                    model.insert(k, v);
                }
                block_on(s.commit(b)).unwrap();
            }
            assert!(s.checkpointed_lsn() > 0, "the log wrapped and checkpoints ran");
        }
        // a new process would do this: open the file and recover
        let dev = Rc::new(UringDevice::open_with(&tmp.0, 4096, 1 << 14, opts).unwrap());
        let s = block_on(Store::open(dev, cfg, |_, _| {})).unwrap();
        let mut got = BTreeMap::new();
        let all = |k: &[u8], v: &[u8]| {
            got.insert(k.to_vec(), v.to_vec());
            ControlFlow::Continue(())
        };
        block_on(s.scan(&mut bt_tree::Cursor::new(b"", None), all)).unwrap();
        assert_eq!(got, model);
        assert_eq!(block_on(s.check()), Ok(model.len()));
    }
}
