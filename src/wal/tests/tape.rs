//! What a log does on a device, recorded as steps of the TLA+ model (`src/wal/model/Wal.tla`).
//!
//! `scripts/tla.sh` runs the crash tests with `WAL_TRACES` set to a folder and gives each trace to TLC, which must find
//! it to be a behavior of the model. `src/wal/model/trace/WalTrace.tla` says which step an event is.
//!
//! The device shows the writes and the syncs. A write is noted when it is called, because the log decides what to write
//! in that same step. The tests add what the device cannot see: a record is appended or durable, a position is taken
//! or released, a log opens.

use super::*;

/// The events of one trace. It goes on after a crash, on another device.
#[derive(Default)]
pub struct Tape {
    events: RefCell<Vec<String>>,
    /// Blocks that were written since the last sync that came back, with their bytes.
    unsafe_blocks: RefCell<Vec<(u64, Vec<u8>)>>,
    /// The latest write of the unit that is on its way; `None` if there is none.
    last_write: Cell<Option<Write>>,
}

/// A write of the log.
#[derive(Clone, Copy, PartialEq)]
enum Write {
    /// The header of a torn unit, written with zeroes.
    Clear,
    Pad,
    Unit,
}

/// The device `dev`, with its writes and syncs noted on `tape`.
pub struct Taped<D> {
    dev: D,
    tape: Rc<Tape>,
}

impl Tape {
    /// `dev`, with its writes and syncs noted here.
    pub fn on<D: Clone>(self: &Rc<Self>, dev: &D) -> Taped<D> {
        Taped {
            dev: dev.clone(),
            tape: self.clone(),
        }
    }

    fn event(&self, e: String) {
        self.events.borrow_mut().push(format!("<<{e}>>"));
    }

    /// The log was just created: the trace starts here.
    pub fn created(&self) {
        self.events.take();
        self.last_write.set(None);
    }

    /// A record was appended to `wal`: it is the last one of the last group.
    pub fn appended<D: Device>(&self, wal: &Wal<D>) {
        let st = wal.st.borrow();
        let group = st.groups.back().unwrap();
        let (records, blocks) = (group.records.len(), wal.shape.unit_blocks(group.bytes));
        self.event(format!("\"append\", {}, {records}, {blocks}", st.next_lsn - 1));
    }

    /// [`Wal::durable`] returned for this LSN.
    pub fn durable(&self, lsn: Lsn) {
        self.event(format!("\"durable\", {lsn}"));
    }

    /// The units before the position after `lsn` are released.
    pub fn release<D: Device>(&self, wal: &Wal<D>, lsn: Lsn) {
        let pos = wal.position_after(lsn);
        self.event(format!("\"take\", {lsn}, {}, {}", pos.block, pos.lsn));
        wal.release(pos);
        let used = wal.st.borrow().used;
        self.event(format!("\"release\", {}, {}, {used}", pos.block, pos.lsn));
    }

    /// The power went, and `wal` was opened from `start` on what is on `media`. No crash leaves a unit after the end.
    pub fn opened<D: Device>(&self, media: &SimDevice, start: Position, wal: &Wal<D>) {
        let kept: Vec<_> = self
            .unsafe_blocks
            .take()
            .into_iter()
            .filter(|(block, b)| block_on(media.read_at(*block, vec![0; b.len()])).1 == *b)
            .map(|(block, _)| block.to_string())
            .collect();
        self.last_write.set(None);
        assert_eq!(block_on(wal.later_unit()), Ok(None));
        let head = wal.st.borrow().head;
        self.event(format!(
            "\"open\", {{{}}}, {}, {}, {}, {}, {}",
            kept.join(", "),
            start.block,
            start.lsn,
            head.block,
            head.lsn,
            wal.torn.get().unwrap_or(wal.shape.blocks) // the model has the size of the ring for none
        ));
    }

    /// The trace so far, as a TLA+ sequence with one event a line.
    pub fn trace(&self) -> String {
        format!("<<\n{}\n>>", self.events.borrow().join(",\n"))
    }

    /// A write is called. The fields are those at the top of `src/wal.rs`.
    fn write(&self, block: u64, b: &[u8], block_size: usize) {
        if self.last_write.get().is_none() {
            self.event("\"start\"".into());
        }
        let write = if b.iter().all(|&x| x == 0) {
            assert_eq!(b.len(), block_size, "a clear is one block");
            self.event(format!("\"clear\", {block}"));
            Write::Clear
        } else if u32_at(b, 36) & PAD != 0 {
            assert_eq!(b.len(), block_size, "a pad unit is one block on the device");
            self.event(format!("\"pad\", {block}, {}", u64_at(b, 16)));
            Write::Pad
        } else {
            let fills: Vec<_> = b[block_size..].chunks(block_size).map(fill).collect();
            self.event(format!(
                "\"unit\", {block}, {}, {}, <<{}>>",
                u64_at(b, 16),
                u32_at(b, 24),
                fills.join(", ")
            ));
            Write::Unit
        };
        self.last_write.set(Some(write));
        let blocks = b.chunks(block_size).map(<[u8]>::to_vec);
        self.unsafe_blocks.borrow_mut().extend((block..).zip(blocks));
    }

    fn synced(&self) {
        self.unsafe_blocks.take();
        let write = self.last_write.get().expect("a sync with no write before it");
        self.event(if write == Write::Clear { "\"csync\"" } else { "\"sync\"" }.into());
        if write == Write::Unit {
            self.last_write.set(None);
        }
    }
}

/// A number for the bytes of a block, 0 for zeroes. TLC has numbers of 31 bits.
fn fill(b: &[u8]) -> String {
    let zero = b.iter().all(|&x| x == 0);
    (if zero { 0 } else { crc32c(0, b) >> 1 }).to_string()
}

/// Write the traces of `test`, on a ring of `ring` blocks, to the folder that `WAL_TRACES` names, as the module
/// `WalTape`. Without it, do nothing.
pub fn save(test: &str, ring: u64, traces: &[String]) {
    let Some(dir) = std::env::var_os("WAL_TRACES") else {
        return;
    };
    let dir = std::path::Path::new(&dir).join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!(
        "---- MODULE WalTape ----\nTapeRing == {ring}\nTraces == <<\n{}\n>>\n====\n",
        traces.join(",\n")
    );
    std::fs::write(dir.join("WalTape.tla"), text).unwrap();
}

impl<D: Device<Buf = Vec<u8>>> Device for Taped<D> {
    type Buf = Vec<u8>;

    fn geometry(&self) -> Geometry {
        self.dev.geometry()
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        self.dev.alloc(len)
    }

    async fn read_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.dev.read_at(block, buf).await
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.tape.write(block, &buf, self.geometry().block_size as usize);
        self.dev.write_at(block, buf).await
    }

    async fn sync(&self) -> crate::io::Result<()> {
        self.dev.sync().await?;
        self.tape.synced();
        Ok(())
    }
}
