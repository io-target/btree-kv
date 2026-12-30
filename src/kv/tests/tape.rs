//! What a store does on the simulated device, recorded as steps of the TLA+ model (`src/kv/model/Kv.tla`).
//!
//! `scripts/tla.sh` runs the crash tests with `KV_TRACES` set to a folder and gives each trace to TLC, which must find
//! it to be a behavior of the model. `src/kv/model/trace/KvTrace.tla` says which step an event is.
//!
//! The device shows most of the steps: a unit, a page or a root slot is written, and synced. A write is noted when it is
//! called, because the store decides what to write in that same step. The tests add what the device cannot see:
//! a batch is applied, a commit returns, a store opens.

use super::*;
use crate::io::{Geometry, IoResult};
use std::ops::Deref;

/// A simulated device that can record. Until [`Taped::record`] it is only the device.
pub struct Taped {
    pub sim: SimDevice,
    /// Shared with the devices that [`Taped::restart`] gives: a trace goes on after a crash.
    tape: Rc<RefCell<Option<Tape>>>,
}

impl Deref for Taped {
    type Target = SimDevice;
    fn deref(&self) -> &SimDevice {
        &self.sim
    }
}

impl Taped {
    pub fn new(sim: SimDevice) -> Taped {
        Taped {
            sim,
            tape: Rc::default(),
        }
    }

    /// Like [`SimDevice::restart`]; a tape goes on.
    pub fn restart(&self) -> Taped {
        Taped {
            sim: self.sim.restart(),
            tape: self.tape.clone(),
        }
    }

    /// Record from now on. The device holds a store that was just created with `cfg`.
    pub fn record(&self, cfg: Config) {
        let geo = self.sim.geometry();
        *self.tape.borrow_mut() = Some(Tape {
            lay: Layout::of(geo, cfg).unwrap(),
            block_size: geo.block_size as usize,
            page_blocks: cfg.page_size as u64 / u64::from(geo.block_size),
            events: Vec::new(),
            units: Vec::new(),
            opening: false,
            in_checkpoint: false,
            pages_synced: false,
            page_writes: 0,
            slot: None,
            came_back: None,
        });
    }

    fn note(&self, f: impl FnOnce(&mut Tape)) {
        if let Some(tape) = self.tape.borrow_mut().as_mut() {
            f(tape);
        }
    }

    /// A batch is applied and has this LSN.
    pub fn applied(&self, lsn: Lsn) {
        self.note(|t| t.event(format!("\"apply\", {lsn}")));
    }

    /// The commit of this LSN returned.
    pub fn returned(&self, lsn: Lsn) {
        self.note(|t| t.event(format!("\"ret\", {lsn}")));
    }

    /// The store on this device went down, and one is about to be opened on what it left.
    pub fn opening(&self) {
        self.note(|t| t.opening = true);
    }

    /// The store on this device went down, and `s` was opened on what it left.
    pub fn opened(&self, s: &Store<Rc<Taped>>) {
        self.note(|t| {
            t.opening = false;
            t.in_checkpoint = false;
            t.pages_synced = false;
            t.page_writes = 0;
            t.event(format!("\"open\", {}, {}", s.checkpointed_lsn(), s.last_lsn()));
        });
    }

    /// The trace so far, as a TLA+ sequence with one event a line.
    pub fn trace(&self) -> String {
        let tape = self.tape.borrow();
        format!("<<\n{}\n>>", tape.as_ref().expect("recording").events.join(",\n"))
    }
}

/// Write the traces of `test` to the folder that `KV_TRACES` names, as the module `KvTape`. Without it, do nothing.
pub fn save(test: &str, traces: &[String]) {
    let Some(dir) = std::env::var_os("KV_TRACES") else {
        return;
    };
    let dir = std::path::Path::new(&dir).join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!(
        "---- MODULE KvTape ----\nTraces == <<\n{}\n>>\n====\n",
        traces.join(",\n")
    );
    std::fs::write(dir.join("KvTape.tla"), text).unwrap();
}

/// What a block of the device belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Log,
    /// The header of a torn unit, written with zeroes. The model has no step for it: there, a torn unit is no unit.
    Clear,
    Slot,
    /// The copy of the root slot. No event: the model writes both in one step.
    Copy,
    Page,
}

struct Tape {
    lay: Layout,
    block_size: usize,
    page_blocks: u64,
    events: Vec<String>,
    /// The first block of each unit so far, and the block after it. The index here is the block in the model, where a
    /// unit takes one block.
    units: Vec<(u64, u64)>,
    /// `Store::open` runs. Its sync is no event: in the model it is part of the step in which the store goes down.
    opening: bool,
    in_checkpoint: bool,
    /// The pages of this checkpoint are synced: no more may be written.
    pages_synced: bool,
    /// Writes of tree pages in flight.
    page_writes: u64,
    /// The last root slot written: its copy must be the same.
    slot: Option<Vec<u8>>,
    /// The write that came back, if nothing was noted since. A sync right after it is its own: the store asks for it
    /// in the step in which the write comes back.
    came_back: Option<Place>,
}

impl Tape {
    fn event(&mut self, e: String) {
        self.came_back = None;
        self.events.push(format!("<<{e}>>"));
    }

    fn place(&self, block: u64, b: &[u8]) -> Place {
        assert!(block >= self.lay.log.0, "a write to the superblock");
        if block < self.lay.tree.0 {
            if b.iter().all(|&x| x == 0) {
                Place::Clear
            } else {
                Place::Log
            }
        } else {
            let page = (block - self.lay.tree.0) / self.page_blocks;
            let copies = self.lay.tree.1 / self.page_blocks - 2;
            if page < 2 {
                Place::Slot
            } else if page >= copies {
                Place::Copy
            } else {
                Place::Page
            }
        }
    }

    /// The first write of a checkpoint is called in the step that froze the tree.
    fn checkpoint(&mut self) {
        if !self.in_checkpoint {
            self.in_checkpoint = true;
            self.event("\"freeze\"".into());
            self.event("\"pages\"".into());
        }
    }

    /// A write is called. The fields are those of `docs/disk-format.md`.
    fn write(&mut self, block: u64, b: &[u8]) {
        self.came_back = None;
        match self.place(block, b) {
            Place::Log => {
                assert_eq!(u32_at(b, 36), 0, "a pad unit: the model has none");
                let at = block - self.lay.log.0;
                let unit = self.unit(at);
                // after a crash, a unit can take the place of the last one, and have another size
                self.units.truncate(unit);
                self.units.push((at, at + (b.len() / self.block_size) as u64));
                self.event(format!("\"unit\", {unit}, {}, {}", u64_at(b, 16), u32_at(b, 24)));
            }
            Place::Clear => assert_eq!(
                self.units.last().map(|u| u.0),
                Some(block - self.lay.log.0),
                "a clear that is not at the last unit"
            ),
            // `Store::open` repairs one page of the slot it took. No event: the slot that counts stays the same.
            Place::Slot | Place::Copy if self.opening => {}
            Place::Slot => {
                let page = (block - self.lay.tree.0) / self.page_blocks;
                let (lsn, start) = decode_meta(&b[128..128 + u32_at(b, 104) as usize]).unwrap();
                let unit = self.unit(start.block);
                self.slot = Some(b.to_vec());
                self.event(format!(
                    "\"slot\", {page}, {}, {lsn}, {unit}, {}",
                    u64_at(b, 16),
                    start.lsn
                ));
            }
            Place::Copy => assert!(
                self.slot.as_deref() == Some(b),
                "a copy that is not the root slot just written"
            ),
            Place::Page => {
                self.checkpoint();
                if self.pages_synced {
                    // the model writes them once, before their sync, so it refuses this
                    self.event("\"pages\"".into());
                }
                self.page_writes += 1;
            }
        }
    }

    /// The unit that starts at this block of the log, or the next one, which starts where the last one ends.
    fn unit(&self, at: u64) -> usize {
        self.units.iter().position(|u| u.0 == at).unwrap_or_else(|| {
            assert_eq!(
                at,
                self.units.last().map_or(0, |u| u.1),
                "no unit starts or ends at this block"
            );
            self.units.len()
        })
    }

    fn wrote(&mut self, block: u64, b: &[u8]) {
        let place = self.place(block, b);
        if place == Place::Page {
            self.page_writes -= 1;
        }
        self.came_back = Some(place);
    }

    fn synced(&mut self) {
        if self.opening {
            return;
        }
        match self.came_back {
            Some(Place::Log) => self.event("\"usync\"".into()),
            Some(Place::Clear) => self.came_back = None,
            Some(Place::Slot) => panic!("a sync before the copy of the root slot"),
            Some(Place::Copy) => {
                self.in_checkpoint = false;
                self.pages_synced = false;
                self.event("\"ssync\"".into());
            }
            _ => {
                self.checkpoint();
                assert_eq!(self.page_writes, 0, "a page is in flight at the sync of the pages");
                self.pages_synced = true;
                self.event("\"psync\"".into());
            }
        }
    }
}

impl Device for Taped {
    type Buf = Vec<u8>;

    fn geometry(&self) -> Geometry {
        self.sim.geometry()
    }

    fn alloc(&self, len: usize) -> Vec<u8> {
        self.sim.alloc(len)
    }

    async fn read_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        self.sim.read_at(block, buf).await
    }

    async fn write_at(&self, block: u64, buf: Vec<u8>) -> IoResult<Vec<u8>> {
        // a dead device takes nothing: the crash came before this write
        if !self.sim.is_dead() {
            self.note(|t| t.write(block, &buf));
        }
        let (r, buf) = self.sim.write_at(block, buf).await;
        if r.is_ok() {
            self.note(|t| t.wrote(block, &buf));
        }
        (r, buf)
    }

    async fn sync(&self) -> crate::io::Result<()> {
        let r = self.sim.sync().await;
        if r.is_ok() {
            self.note(Tape::synced);
        }
        r
    }
}
