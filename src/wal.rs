//! A write-ahead log: a ring of opaque records on a device.
//!
//! The log knows nothing about what a record means. A caller appends bytes and gets an LSN, waits until an LSN is
//! durable, and after a restart gets the records back in order.
//!
//! ```text
//! the ring:     | unit | unit | unit | ......free...... | unit | unit |
//!                               head ^            tail ^
//!
//! a unit:       header (40 bytes) | record | record | ... | padding to a whole block
//! header:       0 crc u32 | 4 magic u32 | 8 log id u64 | 16 first lsn u64 | 24 records u32 | 28 bytes u32
//!               32 crc of the unit before u32 | 36 flags u32
//! a record:     length u32 | bytes
//! ```
//!
//! * A unit is one device write. Its checksum covers the header and the records, so a torn unit is not a unit. The
//!   first write after a replay that ended at one clears its header: the next unit must not make it whole.
//! * Units are chained: each holds the checksum of the unit before it and the LSN it starts at. Replay follows the
//!   chain and stops at the first block that is not the next unit. Old bytes in the ring can never be taken for it.
//! * A unit never wraps around the end of the ring. If it does not fit there, a pad unit fills the rest and the unit
//!   goes to block 0, once the pad unit is durable.
//! * **Group commit.** One unit is written at a time. Records appended meanwhile wait and go out together in the next
//!   unit.

use crate::io::{Device, Event};
use std::cell::{Cell, RefCell};
use std::fmt;

mod ring;
#[cfg(feature = "verify")]
mod trusted;

pub use ring::MAX_UNIT_BLOCKS;
use ring::{Shape, State, Unit, behind, deliver, header_at, same_header};
#[cfg(test)]
use {
    crate::io::crc32c,
    ring::{HDR, PAD, encode, put_u32, u32_at, u64_at},
};

/// The number of a record: 1 for the first record ever appended, then counting up.
pub type Lsn = u64;

/// Why a log call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The device failed, or a write of the log was dropped before it ended. The log accepts nothing more.
    Io(crate::io::Error),
    /// The ring has no room: release old units first.
    Full,
    /// The record is larger than one unit can hold.
    TooLarge { len: usize, max: usize },
    /// The device is too small or its blocks are too small for a log.
    BadDevice(&'static str),
    /// Two reads of the same blocks do not agree on what is there.
    Corrupt(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Full => f.write_str("the log is full"),
            Error::TooLarge { len, max } => write!(f, "record of {len} bytes, at most {max}"),
            Error::BadDevice(m) => write!(f, "bad log device: {m}"),
            Error::Corrupt(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// A place in the log where replay can start: the start of a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "verify", vstd::prelude::verus_verify)]
pub struct Position {
    /// The block where the unit starts.
    pub block: u64,
    /// The LSN of its first record.
    pub lsn: Lsn,
    /// The checksum of the unit before it.
    pub prev_crc: u32,
}

impl Position {
    /// The start of a new log.
    pub const START: Position = Position {
        block: 0,
        lsn: 1,
        prev_crc: 0,
    };
}

/// The block and the bytes of a pad unit still to write.
type Pad<B> = (u64, B);

/// A write-ahead log on the device `D`.
pub struct Wal<D: Device> {
    dev: D,
    id: u64,
    shape: Shape,
    st: RefCell<State>,
    /// The block of a torn unit, or of one that the ring has no room for, where the replay ended, until it
    /// is cleared: by the first write, or by [`Wal::clear_left_out`].
    torn: Cell<Option<u64>>,
    /// The ring has no room for the unit at `torn`.
    no_room: Cell<bool>,
    changed: Event,
}

/// A unit is being written. The `Drop` ends the write with its result and wakes the calls that wait for it.
///
/// The write may be dropped at its `.await`, and then there is no result. Nobody knows how much of the unit is on the
/// device, and a device may still write a request whose call was dropped, at any later time. Another write to these
/// blocks could land before that one. So the log fails.
struct Writing<'a, D: Device> {
    wal: &'a Wal<D>,
    unit: Unit,
    result: Option<crate::io::Result<()>>,
}

impl<D: Device> Drop for Writing<'_, D> {
    fn drop(&mut self) {
        let dropped = || {
            Err(crate::io::Error::Io(
                "a write of the log was dropped before it ended".into(),
            ))
        };
        let r = self.result.take().unwrap_or_else(dropped);
        self.wal.st.borrow_mut().end_write(&self.unit, r);
        self.wal.changed.notify();
    }
}

impl<D: Device> fmt::Debug for Wal<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let st = self.st.borrow();
        f.debug_struct("Wal")
            .field("head", &st.head)
            .field("durable", &st.durable)
            .finish_non_exhaustive()
    }
}

impl<D: Device> Wal<D> {
    fn with(dev: D, id: u64, at: Position) -> Result<Self> {
        Ok(Wal {
            shape: Shape::of(dev.geometry())?,
            dev,
            id,
            st: RefCell::new(State::new(at)),
            torn: Cell::new(None),
            no_room: Cell::new(false),
            changed: Event::default(),
        })
    }

    /// Whether [`Wal::create`] would take `dev`. Writes nothing.
    pub fn check_create(dev: D) -> Result<()> {
        Shape::of(dev.geometry()).map(drop)
    }

    /// A new, empty log on `dev`. `id` tells this log from any older log on the same device: units with another id
    /// are not part of it.
    ///
    /// The first block is written with zeroes, and made durable before this returns. A unit of an older log with the
    /// same id that started there would be read as the first unit of this one; every later unit must chain to the
    /// checksum of the one before it, so the first block is the only one to clear.
    pub async fn create(dev: D, id: u64) -> Result<Self> {
        let wal = Wal::with(dev, id, Position::START)?;
        wal.clear(0).await.map_err(Error::Io)?;
        Ok(wal)
    }

    /// Write `block` with zeroes and make that durable.
    async fn clear(&self, block: u64) -> crate::io::Result<()> {
        self.dev.write_at(block, self.dev.alloc(self.shape.bs)).await.0?;
        self.dev.sync().await
    }

    /// If the ring had no room for the unit where the replay ended, clear it and make that durable.
    ///
    /// That unit is whole. Without this, the caller can release units with no write to the log, and the next replay
    /// has the room and gives records that this one left out. [`Wal::open`] itself writes nothing, so the caller does
    /// this once it has accepted the log. A torn unit is left to the first write: it is no unit in the next replay
    /// either, and if it was only read wrong, that one can still find it.
    pub async fn clear_left_out(&self) -> crate::io::Result<()> {
        if self.no_room.get()
            && let Some(block) = self.torn.take()
        {
            self.clear(block).await?;
        }
        Ok(())
    }

    /// Open the log `id` and replay it from `start`: `f` gets every record from there on, in order, with its LSN.
    /// The slices lie in the buffer that was read. New records are appended after the last one found.
    pub async fn open(dev: D, id: u64, start: Position, mut f: impl FnMut(Lsn, &[u8])) -> Result<Self> {
        let wal = Wal::with(dev, id, start)?;
        // a ring of n blocks holds at most n units
        for _ in 0..wal.shape.blocks {
            let at = wal.st.borrow().head;
            let Some((unit, buf)) = wal.read_unit(at).await? else {
                break;
            };
            if !wal.st.borrow_mut().replayed(&wal.shape, unit, buf.as_ref()) {
                // Only the first block of a pad is written. So if replay starts at units that were released, the last
                // pad can reach over them. No unit behind it is durable: that one goes to block 0, in the place of one
                // that was just read. The log ends here, and this unit is cleared as a torn one is.
                wal.torn.set(Some(at.block));
                wal.no_room.set(true);
                break;
            }
            // `check_unit` took the unit in this buffer, so its records fill these bytes: that is proved
            deliver(buf.as_ref(), &unit, &mut f);
        }
        Ok(wal)
    }

    /// Read the unit that should start at `at`. `None`: what is there is not that unit, so the log ends here.
    ///
    /// The next append writes over the place where the log ends. So one bad read must not end it: what is not a whole
    /// unit is read again. It is an error if the header or the whole unit fits only the second time, or if
    /// a header that fits differs.
    async fn read_unit(&self, at: Position) -> Result<Option<(Unit, D::Buf)>> {
        let mut buf = self.read(at.block, self.shape.bs).await?;
        let differ = || Error::Corrupt(format!("two reads of the log unit at block {} differ", at.block));
        let Some(blocks) = self.shape.check_header(self.id, buf.as_ref(), at) else {
            // not compared byte by byte: a block that was never written may give other bytes each time
            let again = self.read(at.block, self.shape.bs).await?;
            let fits = self.shape.check_header(self.id, again.as_ref(), at).is_some();
            return if fits { Err(differ()) } else { Ok(None) };
        };
        let mut same = true;
        if behind(buf.as_ref(), blocks) > 0 {
            let whole = self.read(at.block, blocks as usize * self.shape.bs).await?;
            same = same_header(whole.as_ref(), buf.as_ref());
            buf = whole;
        }
        if let Some(unit) = self.shape.check_unit(self.id, buf.as_ref(), at, blocks) {
            return Ok(Some((unit, buf)));
        }
        if same {
            // only the header is compared: what is behind it in a torn unit may never have been written, and may give
            // other bytes each time
            let again = self.read(at.block, buf.as_ref().len()).await?;
            let same = same_header(again.as_ref(), buf.as_ref());
            if same && self.shape.check_unit(self.id, again.as_ref(), at, blocks).is_none() {
                self.torn.set(Some(at.block));
                return Ok(None);
            }
        }
        Err(differ())
    }

    /// Look for a unit of this log that is later than the end of the replay. Call it right after [`Wal::open`].
    /// Returns the LSN such a unit starts at.
    ///
    /// Units are written one after the other, so a crash leaves none behind the place where the log ends. If there is
    /// one, the replay did not reach the end: a part of the log was released and written over.
    ///
    /// The chain cannot tell here what is a unit. So the ring must hold no unit of an older log with this id, and in
    /// a unit that was partly written over or that a crash tore, a value with the bytes of a whole unit is taken for
    /// one.
    pub async fn later_unit(&self) -> Result<Option<Lsn>> {
        // The replay went once round the ring, and the unit it left out reaches over the start. A later unit would have
        // written over one that was just read.
        if self.no_room.get() {
            return Ok(None);
        }
        let head = self.st.borrow().head;
        let (free, mut next) = (self.free_blocks(), 0);
        while next < free {
            let block = (head.block + next) % self.shape.blocks;
            next += 1;
            let mut buf = self.read(block, self.shape.bs).await?;
            let b = buf.as_ref();
            let at = header_at(b, block);
            let Some(blocks) = self.shape.check_header(self.id, b, at) else {
                continue;
            };
            let more = behind(b, blocks);
            if more > 0 {
                buf = self.read(block, blocks as usize * self.shape.bs).await?;
            }
            let Some(unit) = self.shape.check_unit(self.id, buf.as_ref(), at, blocks) else {
                continue;
            };
            // `last`: an old pad unit can start at the LSN of the head and hold nothing
            if unit.last >= head.lsn {
                return Ok(Some(at.lsn));
            }
            // not into its records: a value can look like a unit
            next += more;
        }
        Ok(None)
    }

    /// Read `len` bytes from `block` on.
    async fn read(&self, block: u64, len: usize) -> Result<D::Buf> {
        let (r, buf) = self.dev.read_at(block, self.dev.alloc(len)).await;
        r.map_err(Error::Io)?;
        Ok(buf)
    }

    // ------------------------------------------------------------ append

    /// Largest record this log takes.
    #[cfg(test)]
    pub fn max_record(&self) -> usize {
        self.shape.max_record()
    }

    /// Blocks of the ring that are free.
    pub fn free_blocks(&self) -> u64 {
        self.st.borrow().free_blocks(&self.shape)
    }

    /// Whether the log has failed: it accepts nothing more.
    pub fn failed(&self) -> bool {
        self.st.borrow().failed.is_some()
    }

    /// Would [`Wal::append`] take a record of `len` bytes right now?
    pub fn check_room(&self, len: usize) -> Result<()> {
        let st = self.st.borrow();
        if let Some(e) = &st.failed {
            return Err(e.clone());
        }
        st.check_room(&self.shape, len)
    }

    /// Add a record and return its LSN. Nothing waits: the record goes to the device when [`Wal::durable`] is called.
    ///
    /// The log takes the buffer as it is and copies it once, into the device buffer of its unit.
    pub fn append(&self, record: Vec<u8>) -> Result<Lsn> {
        self.check_room(record.len())?;
        Ok(self.st.borrow_mut().append(&self.shape, record))
    }

    /// Bytes written to the device so far.
    pub fn bytes_written(&self) -> u64 {
        self.st.borrow().bytes_written(&self.shape)
    }

    /// The LSN of the latest record appended; 0 if there is none.
    pub fn last_lsn(&self) -> Lsn {
        self.st.borrow().last_lsn()
    }

    /// The latest LSN that is durable.
    #[cfg(test)]
    pub fn durable_lsn(&self) -> Lsn {
        self.st.borrow().durable
    }

    // ------------------------------------------------------------ write

    /// Return when the record `lsn` is on the device.
    ///
    /// One unit is written at a time. A caller that finds a write in flight waits for it; the records appended
    /// meanwhile go out together in the next unit.
    ///
    /// If the call that writes is dropped before the write ends, the log fails: see [`Writing`].
    pub async fn durable(&self, lsn: Lsn) -> Result<()> {
        // a record that was never appended cannot become durable: wait for the latest one
        let lsn = lsn.min(self.last_lsn());
        loop {
            let job = {
                let mut st = self.st.borrow_mut();
                if let Some(e) = &st.failed {
                    return Err(e.clone());
                }
                if st.durable >= lsn {
                    return Ok(());
                }
                if st.writing {
                    None
                } else {
                    Some(self.next_unit(&mut st))
                }
            };
            let Some((pad, unit, buf)) = job else {
                self.changed.wait().await;
                continue;
            };
            let mut write = Writing {
                wal: self,
                unit,
                result: None,
            };
            write.result = Some(self.write_unit(pad, unit, buf).await);
        }
    }

    /// Take the oldest waiting group and build its unit: where it goes, an optional pad unit before it, its bytes.
    fn next_unit(&self, st: &mut State) -> (Option<Pad<D::Buf>>, Unit, D::Buf) {
        let (group, blocks, wraps) = st.next_group(&self.shape);
        let mut pad = None;
        if wraps {
            let mut buf = self.dev.alloc(self.shape.bs);
            let at = st.head.block;
            st.put_pad(&self.shape, self.id, buf.as_mut());
            pad = Some((at, buf));
        }
        let mut buf = self.dev.alloc(blocks as usize * self.shape.bs);
        let unit = st.put_unit(&self.shape, self.id, buf.as_mut(), &group, blocks);
        (pad, unit, buf)
    }

    async fn write_unit(&self, pad: Option<Pad<D::Buf>>, unit: Unit, buf: D::Buf) -> crate::io::Result<()> {
        if let Some(block) = self.torn.take() {
            // durable before the new unit: if a crash tears that one too, the blocks it keeps can be the ones that the
            // old unit lost, with the same bytes, and the old unit would be whole again
            self.clear(block).await?;
        }
        if let Some((at, pad)) = pad {
            self.dev.write_at(at, pad).await.0?;
            // durable before its unit: a later run can write the same pad again, and an old unit that a crash kept
            // without its pad would chain to that one
            self.dev.sync().await?;
        }
        self.dev.write_at(unit.at.block, buf).await.0?;
        self.dev.sync().await
    }

    // ------------------------------------------------------------ release

    /// Where replay must start so that it delivers every record after `lsn`: the unit that holds record `lsn + 1`,
    /// or the place of the next unit if that record is not in the ring yet.
    pub fn position_after(&self, lsn: Lsn) -> Position {
        self.st.borrow().position_after(lsn)
    }

    /// Give the units before `pos` back to the ring. `pos` comes from [`Wal::position_after`].
    pub fn release(&self, pos: Position) {
        self.st.borrow_mut().release(pos);
    }
}

#[cfg(test)]
mod tests;
