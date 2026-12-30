# Code map

Which file does what, and an order to read them in. Made from a
knowledge graph of the code base (439 nodes, 1,115 edges) and checked
against the source.

## Contents

- [1. The tree of files](#1-the-tree-of-files)
- [2. Layers](#2-layers)
- [3. File by file](#3-file-by-file)
  - [3.1 `io`](#31-io)
  - [3.2 `tree`](#32-tree)
  - [3.3 `wal`](#33-wal)
  - [3.4 `kv`](#34-kv)
  - [3.5 `uring` (feature)](#35-uring-feature)
- [4. A reading tour](#4-a-reading-tour)
  - [4.1 The stops](#41-the-stops)
  - [4.2 The path](#42-the-path)
- [5. Where do I look for ...?](#5-where-do-i-look-for-)
- [6. The knowledge graph](#6-the-knowledge-graph)

## 1. The tree of files

```
 Cargo.toml                    the crate: features, lints, edition 2024, what goes to crates.io
 README.md                     the crate docs too (lib.rs includes it); its example is a doctest
 CHANGELOG.md                  each release, with the on-disk format it reads
 src/lib.rs                    the layers; the public API: Store, Config, Error ... at the root
 src/io.rs                     I/O foundation, depends on nothing: re-exports
 src/io/device.rs              Device, IoBuf, Geometry, Error
 src/io/device/proof.rs        what Verus proves about Geometry, and what is trusted of a buffer type (feature `verify`)
 src/io/clock.rs               Clock
 src/io/slice.rs               Slice: a block range as a device
 src/io/event.rs               Event: "something changed, look again"
 src/io/crc.rs                 crc32c
 src/io/trusted.rs             what the proofs trust about the crate `crc32c` and about `std` (feature `verify`)
 src/io/file.rs                FileDevice: a plain file, blocking; fill
 src/io/sim.rs                 SimDevice, SimClock, Executor, Rng: the test harness
 src/wal.rs                    Wal: the log on a device
 src/wal/ring.rs               the ring of the log, without a device: its sizes, its state, the bytes of a unit
 src/wal/ring/proof.rs         what Verus proves about the room rule, the ring and the unit check (feature `verify`)
 src/wal/trusted.rs            what the proofs of `wal` trust about `std` (feature `verify`)
 src/wal/model/Wal.tla         a TLA+ model of the log ring; Wal.cfg says what TLC checks, Wal.mistakes which
                               mistakes it must report
 src/wal/model/trace/          WalTrace.tla replays what the crash tests of `wal` did against that model
 src/wal/tests.rs
 src/wal/tests/tape.rs         a device that records what the crash tests do, for WalTrace.tla
 src/tree.rs                   re-exports
 src/tree/page.rs              the slotted page
 src/tree/page/proof.rs        what Verus proves about `validate`, the read accessors, `rebuild`, `clear`, the inserts, `remove`, `set_value` and `split` (feature `verify`)
 src/tree/core.rs              Core: every step that does not wait
 src/tree/core/proof.rs        what Verus proves about `check_entry`, `install` and the plain numbers of Core (feature `verify`)
 src/tree/core/cache.rs        Cache: the pages in memory, the map by address, the choice of the page to evict
 src/tree/core/cache/proof.rs  the invariant of the cache, and what Verus proves about every function (feature `verify`)
 src/tree/core/scan.rs         Cursor, one scan step, predecessor
 src/tree/tree.rs              Tree: the async layer
 src/tree/batch.rs             Batch and its byte format
 src/tree/batch/proof.rs       what Verus proves about the batch (feature `verify`)
 src/tree/delta.rs             leaf delta formats
 src/tree/delta/proof.rs       what Verus proves about the decoders and the writers of a delta page and `apply` (feature `verify`)
 src/tree/meta.rs              root slot and bitmap page formats
 src/tree/meta/proof.rs        what Verus proves about their decoders (feature `verify`)
 src/tree/trusted.rs           what the proofs of `tree` trust about `std` and the hasher of the maps by address (feature `verify`)
 src/tree/alloc.rs             the page bitmap in memory
 src/tree/alloc/proof.rs       what Verus proves about the bitmap (feature `verify`)
 src/tree/addr.rs              hash map and set keyed by page address
 src/tree/addr/proof.rs        what Verus proves about their hasher (feature `verify`)
 src/tree/error.rs             Error
 src/kv.rs                     Store: commit, checkpoint, recovery, run
 src/kv/proof.rs               what Verus proves about Config, Layout, the superblock reader and the decisions of Store (feature `verify`)
 src/kv/model/Kv.tla           a TLA+ model of commit, checkpoint, crash and replay; Kv.cfg says what TLC checks,
                               Kv.mistakes which mistakes it must report
 src/kv/model/trace/           KvTrace.tla replays what the crash tests did against that model
 src/kv/tests.rs
 src/kv/tests/tape.rs          a device that records what the crash tests do, for KvTrace.tla
 src/uring.rs                  UringDevice, AlignedBuf, Options, Durability (feature `uring`)
 tests/budget.rs               allocation counts, with a counting global allocator
 tests/layers.rs               fails if a layer names one above it
 tests/proved.rs               fails if a function of a module that is proved whole has no Verus contract
 tests/contracts/mod.rs        finds the functions of a file and their contracts, for proved.rs and coverage.rs; the list of whole modules
 tests/uring.rs                the store on a real file, through io_uring
 examples/                     the benchmark: bench on the simulated device, bench_uring on a drive
 examples/coverage.rs          writes the page of what the proofs cover (not in the package)
 bench/ceph-rust/kv.rs         the same workload for ceph-rust (not part of the crate)
 docs/                         plan, design, and these guides
 docs/coverage.md              the rules of the project and what checks each; scripts/coverage.sh checks its names
 scripts/verus.sh              runs the Verus proofs with the release that scripts/verus.env names
 scripts/tla.sh                checks the TLA+ models, and the traces of the crash tests, with the TLC that
                               scripts/tla.env names
 scripts/coverage.sh           runs examples/coverage.rs, which writes target/coverage.html
 .github/workflows/ci.yml      fmt, clippy, test, with and without all features; a publish dry run; the coverage page; the Verus proof; the TLA+ models
```

## 2. Layers

A layer uses only the layers below it. What each module is for and what
it may name: [`architecture.md`](architecture.md) section 1.

```
 +---------------------------------------------------------------+
 | Key-value engine        src/kv.rs                             |   knows the tree AND the log
 +-------------------------------+-------------------------------+
 | B+tree and page cache         | Write-ahead log               |   do not know each other
 | src/tree/*  (14 files)        | src/wal.rs, src/wal/ring.rs   |
 +-------------------------------+-------------------------------+
 | I/O foundation          src/io/*  (10 files)                  |   traits, simulator, file device
 +---------------------------------------------------------------+
 | io_uring backend        src/uring.rs  (feature `uring`)       |   one more Device, for real drives
 +---------------------------------------------------------------+

 beside them:  tests.rs files, tests/, examples, bench/            proof and numbers
               Cargo.toml, rustfmt.toml, ci.yml                     build and CI
               docs/, CLAUDE.md                                     documentation
```

Unit tests of `io` and `tree` sit in a `mod tests` at the end of
most files. The tests of `core.rs` are in `tree.rs`.

## 3. File by file

### 3.1 `io`

| File | Lines | Key items | Notes |
|---|---|---|---|
| `device.rs` | 220 | `Device`, `IoBuf`, `Geometry`, `Error`, `IoResult` | `Geometry::check` is the one place that decides whether a transfer is allowed |
| `clock.rs` | 30 | `Clock` | `now` and `sleep`; also for `&C` and `Rc<C>` |
| `slice.rs` | 60 | `Slice<D>` | Starts at block 0; refuses a transfer that leaves its range |
| `event.rs` | 55 | `Event`, `Wait` | A waiter always checks its condition again, so a wake cannot be missed |
| `crc.rs` | 30 | `crc32c` | Wraps the `crc32c` crate |
| `file.rs` | 155 | `FileDevice`, `fill` | The reference `Device`; `sync` is `fdatasync`. `fill` writes a new file once, in full |
| `sim.rs` | 645 | `SimDevice`, `SimClock`, `Executor`, `Rng`, `block_on` | `crash_at_write`, `lose_write`, `flip_byte`, `restart`, `stats` |

### 3.2 `tree`

| File | Lines | Key items | Notes |
|---|---|---|---|
| `page.rs` | 1,333 | `search`, `route`, `insert_leaf`, `insert_child`, `remove`, `split`, `seal`, `validate`, `ChildRef` | Plain functions over `&[u8]`. After `validate` returns `Ok`, no accessor can panic |
| `core.rs` | 2,679 | `Core`, `Frame`, `Want`, `Stop`, `PageState`, `Base`, `Ckpt` | The heart. See the table below |
| `core/cache.rs` | 278 | `Cache` | Its fields are private to the file. It knows neither the bitmap nor the running checkpoint. Proved whole |
| `core/scan.rs` | 135 | `Cursor`, `Core::scan_leaf`, predecessor | A cursor is a key |
| `tree.rs` | 2,595 | `Tree`, `Config` | Two thirds of the file are tests. `make_available` turns a `Want` into a read or a wait |
| `batch.rs` | 245 | `Batch`, `Op`, `Ops`, `decode` | Encoded once, in the form the log stores |
| `delta.rs` | 445 | The changes of a delta entry and the delta page: `apply`, `merge`, `entries` (parse a page), `start`, `room`, `append`, `seal` | Device content: errors, never panics |
| `meta.rs` | 310 | root slot, chain pages (bitmap, its change lists, delta directory) | Versioned and checksummed, with feature bits |
| `alloc.rs` | 443 | the bitmap | One bit per page, a search hint, a free count; the words that changed, and a bitmap given as those words (`Changes`) |
| `addr.rs` | 76 | `AddrMap`, `AddrSet` | A cheap hasher for page addresses |
| `error.rs` | 45 | `Error` | |

Where things are inside `core.rs`:

| Topic | Functions |
|---|---|
| Cache | `resident`, `install`; in `core/cache.rs`: `admit`, `add_frame`, `make_room`, `evict_one`, `state_of` |
| Copy on write | `touch`, `new_page`, `drop_page` |
| Point operations | `find`, `put_in`, `del_in`, `split_page`, `add_child` |
| Batch | `apply` (prepare, then apply), `check_entry` |
| Clean-up after a change | `finish`, `merge`, `unlink`, `collapse_root` |
| Range delete | `del_range_in`, `reap`, `forget_dead` |
| Checkpoint: start | `freeze`, `settle`, `draft`, `entry_changes` |
| Checkpoint: delta pages | `clean_delta_pages`, `fold`, `plan_delta_pages`, `ckpt_extra_pages` |
| Checkpoint: writing | `dirty_below`, `ckpt_take`, `ckpt_wrote`, `ckpt_bitmap_pages`, `ckpt_slot_page`, `ckpt_done` |
| Checking | `check`, `check_page`, `absent` |

And in `tree.rs`:

| Topic | Functions |
|---|---|
| Open | `create`, `open` |
| Reads | `get_with`, `get`, `get_le_with`, `scan` |
| Writes | `apply`, `apply_if`, `put`, `del`, `del_range` |
| Checkpoint | `checkpoint_begin_with`, `freeze_step`, `freeze_and_write`, `write_pages`, `checkpoint_end`, `checkpoint_abort` |
| Waiting for pages | `make_available`, `in_flight` |
| Checking | `check`, `load_and_check` |

### 3.3 `wal`

| File | Lines | Key items | Notes |
|---|---|---|---|
| `wal.rs` | 410 | `Wal`, `Lsn`, `Position`, `Error` | `append` (no wait), `durable` (group commit), `open` (replay), `position_after`, `release`, `check_room`, `free_blocks`, `last_lsn` |
| `wal/ring.rs` | 464 | `Shape`, `State`, `Unit`, `encode`, `deliver` | The bookkeeping of the ring, the check of a unit, its encoder, and the cut of its records at replay. Nothing waits. Proved whole |
| `wal/ring/proof.rs` | 1528 | | What Verus proves about the methods of `State` and `Shape`: the room rule, `state_ok` with the chain of units, which unit `position_after` and `release` pick, what the end of a write changes, the numbers that the getters give, the check of a unit, and the cut of its records |
| `wal/tests.rs` | 835 | | Replay order, crashes, wrap-around, full ring, foreign log, damaged bytes |

### 3.4 `kv`

| File | Lines | Key items | Notes |
|---|---|---|---|
| `kv.rs` | 795 | `Store`, `Config`, `Stats`, `Error` | `create`, `open`, `commit_with`, `checkpoint_now`, `run`, the reads |
| `kv/tests.rs` | 880 | | Model tests, a crash at every write, back-pressure, the checkpoint hook |
| `tests/budget.rs` | 140 | a counting global allocator | Reads allocate nothing; a commit a small fixed number. The one test with `unsafe` |
| `examples/common/mod.rs` | 310 | `bench`, `Runner` | The benchmark, for any device and executor |
| `examples/bench.rs` | 45 | | Runs it on the simulated device |

### 3.5 `uring` (feature)

| File | Lines | Key items | Notes |
|---|---|---|---|
| `uring.rs` | 1,040 | `UringDevice`, `AlignedBuf`, `Options`, `Durability` | Buffered or direct I/O, FUA, a registered arena, `wait` and `poll`. The one module with `unsafe` |
| `tests/uring.rs` | 100 | | The store on a real file, in every mode: write, reopen, recover |
| `examples/bench_uring.rs` | 155 | `WallClock`, a small executor | The benchmark on a real file or drive |

## 4. A reading tour

Fifteen stops, bottom-up after a first look at the top. Each builds on
the ones before.

### 4.1 The stops

| # | Stop | Files | What to look for |
|---|---|---|---|
| 1 | The agreed design | `CLAUDE.md`, `docs/plan.md` | The layers and the rules. Every later stop is one of them in code |
| 2 | The layers | `src/lib.rs`, `docs/diagrams/framework.png` | One engine crate, one module per layer. Public: the store's types at the root, `io`, `sim`, `uring`. `unsafe` only in `uring` |
| 3 | The entry point | `kv.rs`, `examples/bench.rs` | `Store`: what a user sees. Skim it now, come back at stop 12 |
| 4 | Device and clock | `io/device.rs`, `clock.rs` | Buffers go in by value and come back with the result |
| 5 | Small blocks | `io/slice.rs`, `crc.rs`, `event.rs` | Three tools everything above uses |
| 6 | The simulated device | `io/sim.rs` | Planned faults, a seeded executor: the base of all crash tests |
| 7 | The page | `tree/page.rs` | One layout for memory and device; `validate` |
| 8 | The core that never waits | `tree/core.rs`, `core/scan.rs` | `Want`, `touch`, `apply`, `freeze`. No function awaits |
| 9 | The async tree | `tree/tree.rs` | The loop: step, load on `Want`, step again |
| 10 | Formats | `tree/batch.rs`, `delta.rs`, `meta.rs`, `alloc.rs`, `docs/disk-format.md` | What a batch, a delta page and a root slot look like in bytes |
| 11 | The log | `wal.rs`, `wal/ring.rs` | Units, the chain of checksums, `durable` |
| 12 | Commit, checkpoint, recovery | `kv.rs` again | `commit_with`, `checkpoint_now`, `open`: the order of writes |
| 13 | Proof | `kv/tests.rs`, `tests/budget.rs` | Model tests, a crash at every write, allocation counts |
| 14 | Real devices | `io/file.rs`, `uring.rs` | The same engine on a file and on io_uring |
| 15 | CI and what is next | `.github/workflows/ci.yml`, `docs/plan-next.md` | |

### 4.2 The path

A short path for someone in a hurry: stops 3, 8, 9 and 12.

```
  1 design -> 2 layers -> 3 Store (skim)
                              |
       +----------------------+
       v
  4 device, clock -> 5 small blocks -> 6 simulator          io
       |
       v
  7 page -> 8 core -> 9 async tree -> 10 formats            tree
       |
       v
  11 log                                                    wal
       |
       v
  12 Store again: commit, checkpoint, recovery              kv
       |
       v
  13 proof -> 14 real devices -> 15 CI, what is next
```

## 5. Where do I look for ...?

| Question | Place |
|---|---|
| How is a key found in a page? | `page::search`, `page::route` |
| How does a leaf split? | `page::split_point`, `page::split`, `Core::split_page` |
| What happens when a page is not in memory? | `Want` in `core.rs`, `Tree::make_available` |
| How is a page checked when it is loaded? | `page::validate`, `Core::install` |
| How does a page get a new address? | `Core::touch` |
| How is a batch made all-or-nothing? | `Core::apply` |
| Where is the commit order fixed? | `Store::commit_with` |
| Where does a checkpoint start? | `Tree::freeze_step`, `Core::freeze` |
| What decides between a delta and a whole leaf? | `Core::settle` |
| Where is the root slot written? | `Tree::checkpoint_end`, `Core::ckpt_slot_page` |
| How does group commit work? | `Wal::durable` |
| How does replay find the end of the log? | `Wal::open`, `read_unit` |
| How does eviction choose a page? | `Cache::evict_one` |
| Where are checkpoint triggers? | `Store::wants_checkpoint`, `Store::run`, `Config::check` |
| What makes a commit wait? | The loop in `Store::commit_with` |
| Where is a new file written in full? | `io::file::fill` (crate-private) |
| How is a crash injected in a test? | `SimDevice::crash_at_write` |
| How do I check a whole tree? | `Store::check`, `Core::check` |

## 6. The knowledge graph

The graph behind this map is in `.understand-anything/knowledge-graph.json`
(a local file, made by the `understand-anything` tool). With that tool
installed, `/understand-dashboard` shows it as an interactive map with a
tour close to the one above, and `/understand` brings it up to date after changes.
