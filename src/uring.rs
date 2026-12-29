//! A [`Device`] on a file or a block device, through io_uring.
//!
//! Many calls can be in flight: each one is a request in the ring, and the kernel completes them in any order.
//!
//! ```text
//! read_at / write_at / sync
//!     first poll:  put the request in the ring, keep its buffer in a slot of the device
//!     later polls: submit what is new, take what completed, wake the tasks that own it
//!     done:        take the result and the buffer out of the slot
//! ```
//!
//! **Who drives the ring.** The first poll of a call only puts its request in the ring, so that the requests of one
//! round of tasks go to the kernel in one call. Every later poll of any call submits what is new and takes completions,
//! so an executor that polls its tasks in a loop needs nothing more. A call that is dropped after one poll reaches the
//! kernel when something drives the ring again. An executor that sleeps until a waker fires must call [`UringDevice::wait`] when it has nothing to run:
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

#![deny(unsafe_op_in_unsafe_fn)]

use crate::io::{Device, Error, Geometry, IoBuf, IoResult, Result};
use io_uring::{IoUring, opcode, types};
use std::alloc::Layout;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::future::poll_fn;
use std::io::ErrorKind::{Interrupted, ResourceBusy, WouldBlock};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};

/// The address every buffer is aligned to: a memory page, which is a multiple of every drive's sector.
const ALIGN: usize = 4096;

/// Where the memory of a buffer comes from, which says what happens to it when the buffer goes.
enum Origin {
    /// An allocation of its own: freed.
    Heap,
    /// A piece of the arena of a device: given back to the arena.
    Arena(Arc<Arena>),
    /// A view of shared bytes ([`Device::view`]): nothing; the bytes own the memory. Never written.
    #[cfg(feature = "bytes")]
    Shared(bytes::Bytes),
}

/// Zeroed memory at an aligned address, as direct I/O needs it.
///
/// A buffer from [`Device::alloc`] is a piece of the device's registered arena when the device has one and it has
/// room; then the kernel reads and writes it without pinning its pages for every request.
///
/// With the feature `bytes` a buffer can also be a view of shared bytes ([`Device::view`]): it then reads that memory
/// and never writes it. Asking such a buffer for `&mut` makes it a buffer of its own first, with a copy.
pub struct AlignedBuf {
    ptr: NonNull<u8>,
    len: usize,
    origin: Origin,
}

// SAFETY: a buffer is the only user of its memory (its own allocation, or its piece of an arena, which is `Sync`), or
// a view of `Bytes`, which is `Send` and never written through. Nothing in it is tied to a thread.
#[cfg(feature = "bytes")]
unsafe impl Send for AlignedBuf {}

impl AlignedBuf {
    /// A buffer of `len` zero bytes.
    pub fn new(len: usize) -> AlignedBuf {
        if len == 0 {
            // nothing is allocated: an aligned address that is never read or written
            let ptr = NonNull::new(std::ptr::without_provenance_mut(ALIGN)).expect("not null");
            return AlignedBuf {
                ptr,
                len: 0,
                origin: Origin::Heap,
            };
        }
        let layout = Layout::from_size_align(len, ALIGN).expect("a buffer length");
        // SAFETY: the layout has a size that is not zero.
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        #[cfg(test)]
        tests::LIVE.with(|live| live.set(live.get() + 1));
        match NonNull::new(ptr) {
            Some(ptr) => AlignedBuf {
                ptr,
                len,
                origin: Origin::Heap,
            },
            None => std::alloc::handle_alloc_error(layout),
        }
    }

    /// A buffer with a copy of `bytes`.
    pub fn from_slice(bytes: &[u8]) -> AlignedBuf {
        let mut buf = AlignedBuf::new(bytes.len());
        buf.as_mut().copy_from_slice(bytes);
        buf
    }

    /// True if the buffer is a view of bytes that others share.
    fn shared(&self) -> bool {
        #[cfg(feature = "bytes")]
        return matches!(self.origin, Origin::Shared(_));
        #[cfg(not(feature = "bytes"))]
        false
    }

    /// Make a view a buffer of its own, with a copy of the bytes: only then may the memory be written.
    fn unshare(&mut self) {
        if self.shared() {
            *self = AlignedBuf::from_slice(self.as_ref());
        }
    }

    /// True if the buffer is a piece of `arena`.
    fn is_in(&self, arena: &Arc<Arena>) -> bool {
        matches!(&self.origin, Origin::Arena(mine) if Arc::ptr_eq(mine, arena))
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        match &self.origin {
            Origin::Heap if self.len > 0 => {
                #[cfg(test)]
                tests::LIVE.with(|live| live.set(live.get() - 1));
                // SAFETY: the memory came from `alloc_zeroed` with this same layout, and nothing else frees it.
                unsafe { std::alloc::dealloc(self.ptr.as_ptr(), Layout::from_size_align_unchecked(self.len, ALIGN)) };
            }
            Origin::Heap => {}
            Origin::Arena(arena) => arena.give(self.ptr, self.len),
            #[cfg(feature = "bytes")]
            Origin::Shared(_) => {}
        }
    }
}

impl AsRef<[u8]> for AlignedBuf {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: `ptr` is valid for `len` initialised bytes: its own zeroed memory, its piece of an arena (zeroed
        // when it was taken), or the memory of the `Bytes` it holds. `self` is borrowed.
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
    /// No copy: the bytes own the buffer, and its memory is freed, or given back to its arena, when their last owner
    /// drops them.
    #[cfg(feature = "bytes")]
    fn into_shared(mut self) -> bytes::Bytes {
        match std::mem::replace(&mut self.origin, Origin::Heap) {
            // a view: hand its bytes back. The memory is theirs, so the buffer must not free it when it goes
            Origin::Shared(bytes) => {
                self.len = 0;
                bytes
            }
            origin => {
                self.origin = origin;
                bytes::Bytes::from_owner(self)
            }
        }
    }
}

/// One region of memory that a device registers with its ring once, as fixed buffer 0. Buffers are pieces of it.
///
/// A piece is a whole number of 4 KiB units. A piece that comes back is kept for the next request of the same length;
/// pieces are never joined. The engine asks for few lengths (a page, a block, log units), so little is lost, and a
/// request the arena cannot serve gets memory of its own instead.
struct Arena {
    ptr: NonNull<u8>,
    len: usize,
    state: Mutex<ArenaState>,
}

#[derive(Default)]
struct ArenaState {
    /// Everything from here on was never handed out.
    next: usize,
    /// Pieces that came back, by their length.
    free: HashMap<usize, Vec<usize>>,
}

// SAFETY: the region is handed out in pieces that do not overlap, each to one buffer; the bookkeeping is behind a
// mutex. So it can be shared and sent like the buffers themselves.
unsafe impl Send for Arena {}
// SAFETY: as above.
unsafe impl Sync for Arena {}

impl Arena {
    fn new(len: usize) -> Arc<Arena> {
        let len = len.next_multiple_of(ALIGN);
        let layout = Layout::from_size_align(len, ALIGN).expect("an arena length");
        // SAFETY: the layout has a size that is not zero: the caller makes no arena of 0 bytes.
        let Some(ptr) = NonNull::new(unsafe { std::alloc::alloc_zeroed(layout) }) else {
            std::alloc::handle_alloc_error(layout)
        };
        Arc::new(Arena {
            ptr,
            len,
            state: Mutex::default(),
        })
    }

    /// A piece of `len` bytes. `None`: the arena has no such piece left. `zeroed`: clear a piece that was used
    /// before; without it such a piece holds what its last user left.
    fn take(self: &Arc<Self>, len: usize, zeroed: bool) -> Option<AlignedBuf> {
        let size = len.next_multiple_of(ALIGN);
        if len == 0 {
            return None;
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (at, used) = match state.free.get_mut(&size).and_then(Vec::pop) {
            Some(at) => (at, true),
            None if self.len - state.next >= size => {
                state.next += size;
                (state.next - size, false)
            }
            None => return None,
        };
        drop(state);
        // SAFETY: `at + size` lies inside the region, and this piece belongs to nobody else: it was just taken from
        // the free list or from the part never handed out.
        let ptr = unsafe {
            let ptr = self.ptr.add(at);
            if used && zeroed {
                ptr.write_bytes(0, len);
            }
            ptr
        };
        Some(AlignedBuf {
            ptr,
            len,
            origin: Origin::Arena(self.clone()),
        })
    }

    /// Take back the piece at `ptr`, which was handed out for `len` bytes.
    fn give(&self, ptr: NonNull<u8>, len: usize) {
        let at = ptr.as_ptr() as usize - self.ptr.as_ptr() as usize;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.free.entry(len.next_multiple_of(ALIGN)).or_default().push(at);
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // SAFETY: the region came from `alloc_zeroed` with this layout. Every buffer holds the arena, so none is left.
        // A ring that registered the region holds its pages by itself until it is closed.
        unsafe { std::alloc::dealloc(self.ptr.as_ptr(), Layout::from_size_align_unchecked(self.len, ALIGN)) };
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
    /// Bytes of memory to register with the ring, once, for the buffers of [`Device::alloc`]; 0: none. The kernel
    /// then reads and writes those buffers without pinning their pages for every request, which pays with direct
    /// I/O. A buffer the arena has no room for gets memory of its own and works as without an arena. The memory is
    /// locked: it counts against `RLIMIT_MEMLOCK` for a process without `CAP_IPC_LOCK`. If the kernel refuses to
    /// register it, the device works without; see [`UringDevice::arena_registered`].
    pub arena: usize,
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
    /// The registered arena, if there is one: fixed buffer 0 of the ring.
    arena: Option<Arc<Arena>>,
    /// Requests that went as fixed-buffer reads and writes.
    fixed: Cell<u64>,
    /// Calls into the kernel that handed it requests.
    enters: Cell<u64>,
    ring: RefCell<IoUring>,
    slots: RefCell<HashMap<u64, Slot>>,
    next_id: Cell<u64>,
    /// The tasks in [`Device::quiesce`], each under an id of its own: woken when a request completes.
    quiescing: RefCell<HashMap<u64, Waker>>,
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

/// Hand new requests to the kernel, and wait for `want` completions. Returns how many requests it took.
fn enter(ring: &IoUring, want: usize) -> std::io::Result<usize> {
    #[cfg(test)]
    {
        if let Some(errno) = tests::ENTER_ERROR.take() {
            return Err(std::io::Error::from_raw_os_error(errno));
        }
    }
    ring.submit_and_wait(want)
}

/// What a request does with its buffer.
#[derive(Clone, Copy)]
enum Op {
    Read(u64),
    Write(u64),
    Sync,
}

impl UringDevice {
    /// Create the file, `blocks` blocks long and reading as zeroes, with all its blocks on the drive. It must not
    /// exist yet.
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
        // Every block is written once: see `crate::io::file::fill`. Through a second handle, since a handle for direct
        // I/O takes only aligned buffers; what that leaves in the page cache is dropped again.
        let plain = OpenOptions::new().write(true).open(path).map_err(io)?;
        crate::io::file::fill(&plain, u64::from(block_size) * blocks).map_err(io)?;
        // SAFETY: a call on a file descriptor that is open; it gives advice and touches no memory of this process.
        unsafe { libc::posix_fadvise(plain.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        UringDevice::with(file, block_size, blocks, opts)
    }

    /// [`UringDevice::open`] with options.
    ///
    /// With direct I/O the block size must be a multiple of the sector size of the drive. The engine's 4 KiB block
    /// is that for every drive: on one with 512-byte sectors a block is eight sectors. Such a block can tear in a
    /// power loss; the checksums of pages and log units find it.
    ///
    /// In the modes where `sync` does nothing, the file is synced once here: a run before in the mode
    /// [`Durability::Sync`] may have left writes that no sync covered.
    pub fn open_with(path: &Path, block_size: u32, blocks: u64, opts: Options) -> Result<UringDevice> {
        let file = Self::options(block_size, opts)?.open(path).map_err(io)?;
        if opts.durability != Durability::Sync {
            // a run before in the mode `Sync` may have died before its sync, and `sync` does nothing in this mode
            file.sync_data().map_err(io)?;
        }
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
        let ring = IoUring::new(256).map_err(io)?;
        let arena = (opts.arena > 0).then(|| Arena::new(opts.arena)).filter(|arena| {
            let region = libc::iovec {
                iov_base: arena.ptr.as_ptr().cast(),
                iov_len: arena.len,
            };
            // SAFETY: the region is valid memory of that length, and it lives as long as the device and every buffer
            // from it; the kernel keeps its pages by itself until the ring is closed.
            unsafe { ring.submitter().register_buffers(&[region]) }.is_ok()
        });
        Ok(UringDevice {
            file,
            geo,
            opts,
            arena,
            fixed: Cell::new(0),
            enters: Cell::new(0),
            ring: RefCell::new(ring),
            slots: RefCell::default(),
            next_id: Cell::new(1),
            quiescing: RefCell::default(),
        })
    }

    /// True if the device has an arena that the kernel accepted (see [`Options::arena`]).
    pub fn arena_registered(&self) -> bool {
        self.arena.is_some()
    }

    /// Number of requests that went as fixed-buffer reads and writes so far.
    pub fn fixed_requests(&self) -> u64 {
        self.fixed.get()
    }

    /// Calls into the kernel so far that handed it new requests. Requests that were started before the executor
    /// waited share one call.
    pub fn kernel_calls(&self) -> u64 {
        self.enters.get()
    }

    /// Put a request in the ring. `None`: the ring is full right now; the caller tries again at its next poll.
    fn start(&self, op: Op, buf: AlignedBuf) -> std::result::Result<u64, AlignedBuf> {
        let id = self.next_id.get();
        let fd = types::Fd(self.file.as_raw_fd());
        let bs = u64::from(self.geo.block_size);
        // a piece of this device's arena lies in fixed buffer 0 of this ring: no pinning of its pages
        let fixed = self.arena.as_ref().is_some_and(|arena| buf.is_in(arena));
        // with `Fua` the write itself is durable when it completes
        let flags = if self.opts.durability == Durability::Fua {
            libc::RWF_DSYNC
        } else {
            0
        };
        let (ptr, len) = (buf.ptr.as_ptr(), buf.len as u32);
        let entry = match op {
            Op::Read(block) if fixed => opcode::ReadFixed::new(fd, ptr, len, 0).offset(block * bs).build(),
            Op::Read(block) => opcode::Read::new(fd, ptr, len).offset(block * bs).build(),
            Op::Write(block) if fixed => opcode::WriteFixed::new(fd, ptr, len, 0)
                .offset(block * bs)
                .rw_flags(flags)
                .build(),
            Op::Write(block) => opcode::Write::new(fd, ptr, len)
                .offset(block * bs)
                .rw_flags(flags)
                .build(),
            Op::Sync => opcode::Fsync::new(fd).flags(types::FsyncFlags::DATASYNC).build(),
        };
        // SAFETY: the entry points into the memory of `buf`. The buffer is moved into the slot below and its memory
        // stays where it is until the completion of this request has been taken: a slot is removed only then.
        let pushed = unsafe { self.ring.borrow_mut().submission().push(&entry.user_data(id)) };
        if pushed.is_err() {
            return Err(buf);
        }
        self.next_id.set(id + 1);
        self.fixed.set(self.fixed.get() + u64::from(fixed));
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
        let new = !ring.submission().is_empty();
        let want = usize::from(wait && in_flight);
        // Completions are read from memory the ring shares with the kernel. So without a wait only new requests need a
        // call, and completions that had no room there: the kernel keeps them until it is called.
        if want > 0 || new || ring.submission().cq_overflow() {
            match enter(&ring, want) {
                Ok(handed) => self.enters.set(self.enters.get() + u64::from(handed > 0)),
                // A signal, no memory for a new request right now, or completions that must be taken first: none of
                // them ends a request. What the kernel did not take stays in the ring for the next call.
                Err(e) if matches!(e.kind(), Interrupted | WouldBlock | ResourceBusy) => {}
                Err(e) => return Err(io(e)),
            }
        }
        let mut slots = self.slots.borrow_mut();
        let mut wake = Vec::new();
        // looked at once: a completion that comes after `is_empty` must not be taken without the wake-ups
        let completions = ring.completion();
        if !completions.is_empty() {
            // a request ended: every task in `quiesce` looks again
            wake.extend(self.quiescing.borrow_mut().drain().map(|(_, waker)| waker));
        }
        for cqe in completions {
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
    /// waker fires: call this when no task is ready to run. It returns at once if nothing is in flight, and early if a
    /// signal arrives or the kernel has no memory for a new request at that moment: call it again then.
    pub fn wait(&self) -> Result<()> {
        self.drive(true)
    }

    /// Take the completions that are there, and wake the tasks that wait for them, without blocking. For an executor
    /// that never sleeps and looks at the device in a loop. That costs a whole core, and saves the sleep and the
    /// wake-up of [`UringDevice::wait`].
    pub fn poll(&self) -> Result<()> {
        self.drive(false)
    }

    /// Run one request to its end. `expect`: the byte count that means success.
    async fn request(&self, op: Op, buf: AlignedBuf, expect: usize) -> IoResult<AlignedBuf> {
        let mut pending = Some(buf);
        let mut guard = Orphan { dev: self, id: None };
        poll_fn(|cx| {
            let mut fresh = false;
            if guard.id.is_none() {
                match self.start(op, pending.take().expect("the buffer")) {
                    Ok(id) => (guard.id, fresh) = (Some(id), true),
                    Err(buf) => pending = Some(buf),
                }
            }
            // The poll that puts a request in the ring does not call the kernel: the requests of the other tasks
            // that run before the executor waits then go to the kernel together, in one call ([`UringDevice::wait`],
            // [`UringDevice::poll`], or the next poll of any request).
            // A ring error before the request started ends the call; afterwards the request must still complete.
            if !fresh
                && let Err(e) = self.drive(false)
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
                // the completion wakes the task; an executor that only polls comes back by itself
                slot.waker = Some(cx.waker().clone());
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

/// A request of a dropped call may still be in flight. Closing a ring does not wait for it: a write could land after
/// the file is opened again, and the kernel would use a buffer that is freed. So the drop blocks until every request has
/// ended. Only if the ring fails it does not, and then a write can still land later.
impl Drop for UringDevice {
    fn drop(&mut self) {
        while self.slots.get_mut().values().any(|slot| slot.result.is_none()) {
            if self.drive(true).is_err() {
                // the ring cannot say when the kernel is done with the buffers: they are never freed
                std::mem::forget(std::mem::take(self.slots.get_mut()));
                return;
            }
        }
    }
}

impl Device for UringDevice {
    type Buf = AlignedBuf;

    fn geometry(&self) -> Geometry {
        self.geo
    }

    fn alloc(&self, len: usize) -> AlignedBuf {
        let piece = self.arena.as_ref().and_then(|arena| arena.take(len, true));
        piece.unwrap_or_else(|| AlignedBuf::new(len))
    }

    fn alloc_for_read(&self, len: usize) -> AlignedBuf {
        // a piece of the arena that was used before is not cleared: the read fills it
        let piece = self.arena.as_ref().and_then(|arena| arena.take(len, false));
        piece.unwrap_or_else(|| AlignedBuf::new(len))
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

    /// Requests of dropped calls too: such a request stays in the ring, and one that the kernel does not have yet is
    /// handed to it here. A ring error ends the wait with that error, and requests may then still be in flight.
    async fn quiesce(&self) -> Result<()> {
        // only what was started before: other tasks may go on using the device
        let before = self.next_id.get();
        self.next_id.set(before + 1);
        poll_fn(|cx| {
            self.drive(false)?;
            let slots = self.slots.borrow();
            if !slots.iter().any(|(id, slot)| *id < before && slot.result.is_none()) {
                return Poll::Ready(Ok(()));
            }
            // a completion wakes the task; an executor that sleeps then calls `wait`, which takes it
            self.quiescing.borrow_mut().insert(before, cx.waker().clone());
            Poll::Pending
        })
        .await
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
            origin: Origin::Shared(bytes.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::sim::{Executor, block_on};
    use std::path::{Path, PathBuf};

    /// A fresh path in the temp directory, removed when dropped.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Temp {
            let path = std::env::temp_dir().join(format!("btree-kv-uring-{name}-{}", std::process::id()));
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
        /// The next call into the kernel in this thread fails with this error, and hands nothing over.
        pub(super) static ENTER_ERROR: Cell<Option<i32>> = const { Cell::new(None) };
    }

    /// A device on `path` with an arena the kernel accepted, for a test of the arena.
    ///
    /// The memory of an arena is locked, and all tests of this process share one `RLIMIT_MEMLOCK`. While other tests
    /// hold arenas, or the kernel has not yet given back the memory of rings they closed, a registration can be
    /// refused. So it is tried again for up to a second. If it is still refused, the caller skips its test: the device
    /// then works without an arena, which other tests cover.
    fn with_arena(path: &Path, opts: Options) -> Option<UringDevice> {
        for _ in 0..50 {
            let d = UringDevice::create_with(path, 4096, 64, opts).unwrap();
            if d.arena_registered() {
                return Some(d);
            }
            // `create_with` makes a new file
            drop(d);
            std::fs::remove_file(path).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        eprintln!("skipped: the kernel does not register an arena of {} bytes", opts.arena);
        None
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
        for (m, opts) in modes().into_iter().enumerate() {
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

    /// The modes to test: through the page cache, and direct with each way to be durable; each without and with a
    /// registered arena of 1 MiB.
    fn modes() -> Vec<Options> {
        let mut modes = Vec::new();
        for arena in [0, 1 << 20] {
            let mode = |direct, durability| Options {
                direct,
                durability,
                arena,
            };
            modes.push(mode(false, Durability::Sync));
            modes.push(mode(true, Durability::Sync));
            modes.push(mode(true, Durability::WriteThrough));
            modes.push(mode(true, Durability::Fua));
        }
        modes
    }

    #[test]
    fn buffers_come_from_the_arena_and_go_back_to_it() {
        let tmp = Temp::new("arena");
        let opts = Options {
            direct: true,
            arena: 64 << 10,
            ..Options::default()
        };
        let Some(d) = with_arena(&tmp.0, opts) else {
            return;
        };
        let live = || LIVE.with(Cell::get);
        // 64 KiB: seven pieces of 8 KiB and one of 4 KiB fit; nothing of its own is allocated
        let mut pieces: Vec<AlignedBuf> = (0..7).map(|_| d.alloc(8192)).collect();
        pieces.push(d.alloc(4096));
        assert_eq!(live(), 0);
        let mut at: Vec<usize> = pieces.iter().map(|b| b.as_ref().as_ptr() as usize).collect();
        at.sort_unstable();
        assert!(at.windows(2).all(|w| w[1] - w[0] >= 4096) && at.iter().all(|a| a % ALIGN == 0));
        // the arena is full: the next buffer has memory of its own, and works the same
        let own = d.alloc(8192);
        assert_eq!(live(), 1);
        // a piece that comes back is used again for the same length, and is zero again
        let mut first = pieces.remove(0);
        first.as_mut().fill(0xee);
        let was = first.as_ref().as_ptr();
        drop(first);
        let again = d.alloc(8192);
        assert_eq!(again.as_ref().as_ptr(), was);
        assert!(again.as_ref().iter().all(|&b| b == 0));
        // both kinds of buffer read and write; only the pieces go as fixed requests
        let mut piece = again;
        piece.as_mut().fill(3);
        let mut plain = own;
        plain.as_mut().fill(4);
        block_on(d.write_at(0, piece)).0.unwrap();
        assert_eq!(d.fixed_requests(), 1);
        block_on(d.write_at(2, plain)).0.unwrap();
        assert_eq!(d.fixed_requests(), 1);
        drop(pieces);
        for (block, byte) in [(0, 3), (2, 4)] {
            let (r, buf) = block_on(d.read_at(block, d.alloc(8192)));
            assert_eq!((r, buf.as_ref()), (Ok(()), &[byte; 8192][..]));
        }
        assert_eq!(d.fixed_requests(), 3);
        // pieces are never joined: a length the arena has no piece for gets memory of its own
        let (r, buf) = block_on(d.read_at(0, d.alloc(16384)));
        assert_eq!(
            (r, &buf.as_ref()[..8192], d.fixed_requests()),
            (Ok(()), &[3; 8192][..], 3)
        );
        drop(buf);
        // a piece of another device's arena is not in this ring's fixed buffer: it goes as a plain request
        let tmp2 = Temp::new("arena2");
        let other = UringDevice::create_with(&tmp2.0, 4096, 64, opts).unwrap();
        let mut foreign = other.alloc(4096);
        foreign.as_mut().fill(5);
        block_on(d.write_at(9, foreign)).0.unwrap();
        assert_eq!((d.fixed_requests(), other.fixed_requests()), (3, 0));
        let (r, buf) = block_on(d.read_at(9, d.alloc(4096)));
        assert_eq!((r, buf.as_ref()), (Ok(()), &[5; 4096][..]));
        // a buffer may live longer than its device
        let late = d.alloc(4096);
        drop(d);
        assert!(late.as_ref().iter().all(|&b| b == 0));
    }

    #[cfg(feature = "bytes")]
    #[test]
    fn shared_bytes_of_an_arena_piece_give_it_back_with_their_last_owner() {
        let tmp = Temp::new("arena-bytes");
        let opts = Options {
            direct: true,
            arena: 8192,
            ..Options::default()
        };
        let Some(d) = with_arena(&tmp.0, opts) else {
            return;
        };
        let piece = d.alloc(8192);
        let was = piece.as_ref().as_ptr();
        let shared = piece.into_shared();
        let second = shared.clone();
        drop(shared);
        // the arena has one piece, and an owner still holds it
        assert_ne!(d.alloc(8192).as_ref().as_ptr(), was);
        // bytes of a piece are aligned whole blocks: a write can borrow them, but as a plain request
        let view = d.view(&second).unwrap();
        block_on(d.write_at(0, view)).0.unwrap();
        assert_eq!(d.fixed_requests(), 0);
        drop(second);
        assert_eq!(d.alloc(8192).as_ref().as_ptr(), was);
    }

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
                arena: 0,
            };
            assert!(UringDevice::create_with(&tmp.0, 4096, 8, opts).is_err());
            assert!(!tmp.0.exists(), "nothing was made");
        }
        let opts = Options {
            direct: true,
            durability: Durability::Sync,
            arena: 0,
        };
        assert!(
            UringDevice::create_with(&tmp.0, 1000, 8, opts).is_err(),
            "not whole sectors"
        );
    }

    #[test]
    fn a_write_is_read_back_and_survives_reopen() {
        for (n, opts) in modes().into_iter().enumerate() {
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

    /// Bytes 0 to 4096 of the file wait in the page cache for a sync. `None`: the kernel cannot say (before Linux 6.5).
    fn unsynced(file: &File) -> Option<bool> {
        const CACHESTAT: libc::c_long = 451; // `libc` does not name it for every target
        let range = [0u64, 4096];
        let mut stat = [0u64; 5]; // cached, dirty, in writeback, evicted, recently evicted
        // SAFETY: the kernel reads `range` and writes `stat`; both have the size of its structs and outlive the call.
        let r = unsafe { libc::syscall(CACHESTAT, file.as_raw_fd(), range.as_ptr(), stat.as_mut_ptr(), 0) };
        (r == 0).then_some(stat[1] + stat[2] > 0)
    }

    #[test]
    fn open_syncs_what_a_run_before_left_if_sync_does_nothing() {
        for durability in [Durability::WriteThrough, Durability::Fua] {
            let tmp = Temp::new(&format!("left{durability:?}"));
            drop(UringDevice::create(&tmp.0, 4096, 8).unwrap());
            // the run before: a write in the page cache, and no sync
            let before = UringDevice::open(&tmp.0, 4096, 8).unwrap();
            block_on(before.write_at(0, filled(1, 4096))).0.unwrap();
            if unsynced(&before.file) != Some(true) {
                eprintln!("skipped: an old kernel, or a file system in memory");
                return;
            }
            let opts = Options {
                direct: true,
                durability,
                arena: 0,
            };
            let _now = UringDevice::open_with(&tmp.0, 4096, 8, opts).unwrap();
            assert_eq!(unsynced(&before.file), Some(false), "{durability:?}");
        }
    }

    #[test]
    fn many_requests_in_flight_complete_with_their_own_data() {
        for (m, opts) in modes().into_iter().enumerate() {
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
    fn a_new_file_has_all_its_blocks_on_the_drive() {
        use std::os::unix::fs::MetadataExt;
        let tmp = Temp::new("fill");
        drop(UringDevice::create(&tmp.0, 4096, 256).unwrap());
        let meta = std::fs::metadata(&tmp.0).unwrap();
        // a file with a length and no blocks would say 0 here
        assert_eq!(meta.len(), 256 * 4096);
        assert!(
            meta.blocks() * 512 >= meta.len(),
            "{} blocks of 512 bytes",
            meta.blocks()
        );
    }

    #[test]
    fn requests_started_together_go_to_the_kernel_in_one_call() {
        let tmp = Temp::new("batch");
        let d = UringDevice::create(&tmp.0, 4096, 64).unwrap();
        let before = d.kernel_calls();
        let mut writes: Vec<_> = (0..16u8)
            .map(|i| Box::pin(d.write_at(u64::from(i), filled(i, 4096))))
            .collect();
        for w in &mut writes {
            assert!(
                crate::io::sim::poll_once(w.as_mut()).is_none(),
                "a request waits for the kernel"
            );
        }
        // the poll that starts a request does not call the kernel: all sixteen wait in the ring
        assert_eq!(d.kernel_calls(), before);
        d.wait().unwrap();
        assert_eq!(d.kernel_calls(), before + 1, "one call for all of them");
        for w in writes {
            assert_eq!(block_on(w).0, Ok(()));
        }
        for i in 0..16u8 {
            let (r, buf) = block_on(d.read_at(u64::from(i), d.alloc_for_read(4096)));
            assert_eq!((r, buf.as_ref()), (Ok(()), &[i; 4096][..]));
        }
        // an executor that only polls gets there too: the second poll of a request hands it over
        let before = d.kernel_calls();
        assert_eq!(block_on(d.write_at(20, filled(9, 4096))).0, Ok(()));
        assert_eq!(d.kernel_calls(), before + 1);
    }

    #[test]
    fn a_signal_does_not_fail_a_wait() {
        extern "C" fn ignore(_: libc::c_int) {}
        // a read from an empty pipe stays in flight until the test writes to it
        let tmp = Temp::new("signal");
        let made = std::process::Command::new("mkfifo").arg(&tmp.0).status().unwrap();
        assert!(made.success());
        let d = UringDevice::open(&tmp.0, 4096, 64).unwrap();
        let mut read = std::pin::pin!(d.read_at(0, d.alloc(4096)));
        // the second poll hands the request over: with nothing to submit, the kernel reports the signal
        for _ in 0..2 {
            assert!(crate::io::sim::poll_once(read.as_mut()).is_none());
        }
        let mut pipe = &d.file;
        // SAFETY: the handler does nothing, and no other test uses this signal.
        unsafe { libc::signal(libc::SIGUSR1, ignore as *const () as libc::sighandler_t) };
        // SAFETY: a call without arguments that cannot fail. As a number, because on musl it is a pointer, not `Send`.
        let waiting = unsafe { libc::pthread_self() } as usize;
        std::thread::scope(|s| {
            s.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                // SAFETY: the scope keeps the thread alive until this one has ended.
                assert_eq!(
                    unsafe { libc::pthread_kill(waiting as libc::pthread_t, libc::SIGUSR1) },
                    0
                );
                std::thread::sleep(std::time::Duration::from_millis(100));
                std::io::Write::write_all(&mut pipe, &[7; 4096]).unwrap();
            });
            let (r, buf) = loop {
                if let Some(done) = crate::io::sim::poll_once(read.as_mut()) {
                    break done;
                }
                d.wait().unwrap();
            };
            assert_eq!((r, buf.as_ref()), (Ok(()), &[7; 4096][..]));
        });
    }

    /// A device on a new pipe, with a second handle to write to it: a read stays in flight until the test writes.
    fn on_a_pipe(tmp: &Temp) -> (UringDevice, File) {
        let made = std::process::Command::new("mkfifo").arg(&tmp.0).status().unwrap();
        assert!(made.success());
        let d = UringDevice::open(&tmp.0, 4096, 64).unwrap();
        let pipe = d.file.try_clone().unwrap();
        (d, pipe)
    }

    #[test]
    fn quiesce_hands_the_request_of_a_dropped_call_to_the_kernel_and_waits_for_it() {
        let tmp = Temp::new("quiesce");
        let d = UringDevice::create(&tmp.0, 4096, 64).unwrap();
        let before = d.kernel_calls();
        {
            let mut w = std::pin::pin!(d.write_at(0, filled(1, 4096)));
            assert!(crate::io::sim::poll_once(w.as_mut()).is_none());
        }
        // dropped after the poll that put it in the ring: the kernel does not have it yet
        assert_eq!((d.slots.borrow().len(), d.kernel_calls()), (1, before));
        block_on(d.quiesce()).unwrap();
        assert!(d.slots.borrow().is_empty() && d.quiescing.borrow().is_empty());
        let (r, buf) = block_on(d.read_at(0, d.alloc(4096)));
        assert_eq!((r, buf.as_ref()), (Ok(()), &[1; 4096][..]));
    }

    #[test]
    fn quiesce_sleeps_until_a_dropped_request_has_ended_and_no_later_one() {
        let tmp = Temp::new("quiesce-pipe");
        let (d, mut pipe) = on_a_pipe(&tmp);
        {
            let mut read = std::pin::pin!(d.read_at(0, d.alloc(4096)));
            assert!(crate::io::sim::poll_once(read.as_mut()).is_none());
        }
        struct Woken(std::sync::atomic::AtomicBool);
        impl std::task::Wake for Woken {
            fn wake(self: Arc<Self>) {
                self.0.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let woken = Arc::new(Woken(false.into()));
        let waker = Waker::from(woken.clone());
        let mut cx = std::task::Context::from_waker(&waker);
        let mut quiesce = std::pin::pin!(d.quiesce());
        let early = [(); 3].map(|()| quiesce.as_mut().poll(&mut cx).is_ready());
        let wakers = d.quiescing.borrow().len();
        // a request that is started now, and never ends
        let later = d.next_id.replace(d.next_id.get() + 1);
        let slot = Slot {
            buf: AlignedBuf::new(0),
            result: None,
            waker: None,
            orphan: false,
        };
        d.slots.borrow_mut().insert(later, slot);
        std::thread::scope(|s| {
            s.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                std::io::Write::write_all(&mut pipe, &[7; 4096]).unwrap();
            });
            // an executor that sleeps: `wait` returns when the read has ended
            let waited = d.wait();
            let woken = woken.0.load(std::sync::atomic::Ordering::Relaxed);
            let done = quiesce.as_mut().poll(&mut cx);
            // before a check can fail: a device that is dropped waits for it
            d.slots.borrow_mut().remove(&later);
            waited.unwrap();
            assert_eq!(early, [false; 3], "the pipe was empty");
            assert_eq!(wakers, 1, "one waker for one task");
            assert!(woken, "the task was woken");
            assert_eq!(done, Poll::Ready(Ok(())), "it does not wait for the later one");
        });
        assert!(d.slots.borrow().is_empty() && d.quiescing.borrow().is_empty());
    }

    #[test]
    fn a_device_that_is_dropped_waits_for_the_request_of_a_dropped_call() {
        use std::sync::atomic::{AtomicBool, Ordering};
        // also if the kernel has no memory for the request at first
        for error in [None, Some(libc::EAGAIN)] {
            let tmp = Temp::new("drop-pipe");
            let (d, mut pipe) = on_a_pipe(&tmp);
            {
                let mut read = std::pin::pin!(d.read_at(0, d.alloc(4096)));
                assert!(crate::io::sim::poll_once(read.as_mut()).is_none());
            }
            let written = AtomicBool::new(false);
            std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    written.store(true, Ordering::Relaxed);
                    std::io::Write::write_all(&mut pipe, &[7; 4096]).unwrap();
                });
                ENTER_ERROR.set(error);
                drop(d);
                assert!(written.load(Ordering::Relaxed), "the read was still in flight");
            });
            assert_eq!(LIVE.with(Cell::get), 0, "its buffer is freed");
        }
    }

    #[test]
    fn a_device_whose_ring_fails_in_the_drop_leaks_the_buffers_in_flight() {
        let tmp = Temp::new("drop-fails");
        let (d, _pipe) = on_a_pipe(&tmp);
        {
            let mut read = std::pin::pin!(d.read_at(0, d.alloc(4096)));
            assert!(crate::io::sim::poll_once(read.as_mut()).is_none());
        }
        ENTER_ERROR.set(Some(libc::EBADF));
        drop(d);
        assert_eq!(LIVE.with(Cell::get), 1, "the kernel may still use it");
    }

    #[test]
    fn a_read_buffer_is_not_cleared_and_a_read_fills_all_of_it() {
        let tmp = Temp::new("readbuf");
        let opts = Options {
            direct: true,
            durability: Durability::Sync,
            arena: 1 << 20,
        };
        let d = UringDevice::create_with(&tmp.0, 4096, 64, opts).unwrap();
        block_on(d.write_at(3, filled(3, 8192))).0.unwrap();
        // a piece of the arena that held other bytes
        let at = {
            let mut used = d.alloc(8192);
            used.as_mut().fill(7);
            used.as_ref().as_ptr()
        };
        let buf = d.alloc_for_read(8192);
        if d.arena_registered() {
            assert_eq!(buf.as_ref().as_ptr(), at, "the piece that was just given back");
            assert_eq!(buf.as_ref(), &[7; 8192][..], "it was not cleared");
        }
        let (r, buf) = block_on(d.read_at(3, buf));
        assert_eq!((r, buf.as_ref()), (Ok(()), &[3; 8192][..]));
        drop(buf);
        // a buffer for anything else is zeroed, as before
        assert_eq!(d.alloc(8192).as_ref(), &[0; 8192][..]);
    }

    #[test]
    fn a_poll_takes_completions_that_had_no_room_in_the_ring() {
        let tmp = Temp::new("overflow");
        let d = UringDevice::create(&tmp.0, 4096, 64).unwrap();
        // three times the 256 requests that the ring takes at once: it has room for 512 completions
        for _ in 0..3 {
            for _ in 0..256 {
                let mut read = std::pin::pin!(d.read_at(0, d.alloc(4096)));
                assert!(crate::io::sim::poll_once(read.as_mut()).is_none());
            }
            // to the kernel, and no completion is taken
            assert_eq!(d.ring.borrow().submit().unwrap(), 256);
        }
        let start = std::time::Instant::now();
        let in_time = || assert!(start.elapsed().as_secs() < 60, "completions are left");
        while !d.ring.borrow_mut().submission().cq_overflow() {
            in_time();
            std::thread::yield_now();
        }
        while !d.slots.borrow().is_empty() {
            in_time();
            d.poll().unwrap();
        }
    }

    #[test]
    fn a_kernel_that_says_try_again_is_asked_again() {
        let tmp = Temp::new("again");
        let d = UringDevice::create(&tmp.0, 4096, 64).unwrap();
        for errno in [libc::EINTR, libc::EAGAIN, libc::EBUSY] {
            for drive in [UringDevice::poll, UringDevice::wait] {
                // this one has completed, and nothing took the completion yet
                let mut done = std::pin::pin!(d.read_at(0, d.alloc(4096)));
                assert!(crate::io::sim::poll_once(done.as_mut()).is_none());
                d.ring.borrow().submit_and_wait(1).unwrap();
                let mut read = std::pin::pin!(d.read_at(0, d.alloc(4096)));
                assert!(crate::io::sim::poll_once(read.as_mut()).is_none());
                ENTER_ERROR.set(Some(errno));
                let calls = d.kernel_calls();
                drive(&d).unwrap();
                assert_eq!(ENTER_ERROR.get(), None, "the kernel was called");
                assert_eq!(d.kernel_calls(), calls, "it took no request");
                let ended = d.slots.borrow().values().filter(|slot| slot.result.is_some()).count();
                assert_eq!(ended, 1, "the completion that was there is taken");
                block_on(done).0.unwrap();
                block_on(read).0.unwrap();
            }
        }
        // any other error is one of the ring
        let mut read = std::pin::pin!(d.read_at(0, d.alloc(4096)));
        assert!(crate::io::sim::poll_once(read.as_mut()).is_none());
        ENTER_ERROR.set(Some(libc::EBADF));
        assert!(matches!(d.wait(), Err(Error::Io(_))));
        block_on(read).0.unwrap();
    }

    #[test]
    fn a_dropped_call_leaves_no_slot_behind() {
        let tmp = Temp::new("drop");
        let d = UringDevice::create(&tmp.0, 4096, 64).unwrap();
        {
            let mut w = std::pin::pin!(d.write_at(0, filled(1, 4096)));
            assert!(crate::io::sim::poll_once(w.as_mut()).is_none() || d.slots.borrow().is_empty());
        }
        // the request is in the kernel; its buffer stays with the device until it completes
        while !d.slots.borrow().is_empty() {
            d.wait().unwrap();
        }
        let (r, buf) = block_on(d.read_at(0, d.alloc(4096)));
        assert_eq!((r, buf.as_ref()), (Ok(()), &[1; 4096][..]));
    }
}
