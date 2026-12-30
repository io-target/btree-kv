# Plan: a generic B+tree key-value engine

Status: agreed and built; section 7a lists what is done.

This plan was agreed question by question on 2026-11-17. Its background
is three notes on the B+tree of croit's Rust Ceph OSD:

- [A B+tree for storage metadata](https://ming1.github.io/storage/btree-for-storage-metadata): the requirement and the measurements.
- [The B+tree of ceph-rust explained](https://ming1.github.io/storage/ceph-rust-btree-explained): how the reference tree is used and built.
- [ceph-rust FlashStore OSD design](https://ming1.github.io/storage/ceph-rust-flashstore-osd-design), sections 8 and 9: the tree, its review and the on-disk layout.

## Contents

- [1. Goal](#1-goal)
- [2. The layers](#2-the-layers)
- [3. The API a caller sees](#3-the-api-a-caller-sees)
- [4. Guarantees a user must know](#4-guarantees-a-user-must-know)
  - [4.1 Visible before durable](#41-visible-before-durable)
  - [4.2 Crash safety](#42-crash-safety)
  - [4.3 Errors](#43-errors)
- [5. Core design](#5-core-design)
  - [5.1 Async, and the one rule that keeps it correct](#51-async-and-the-one-rule-that-keeps-it-correct)
  - [5.2 Checkpoint beside the transactions](#52-checkpoint-beside-the-transactions)
  - [5.3 The device trait](#53-the-device-trait)
  - [5.4 Zero copy](#54-zero-copy)
  - [5.5 Hooks for the caller](#55-hooks-for-the-caller)
  - [5.6 Ready for more than one thread later](#56-ready-for-more-than-one-thread-later)
- [6. Tests](#6-tests)
- [7. Commit order](#7-commit-order)
- [7a. Status](#7a-status)
- [8. Conventions](#8-conventions)
- [9. Not in this plan](#9-not-in-this-plan)
- [10. Diagram sources](#10-diagram-sources)

## 1. Goal

A small, embedded key-value engine built on a B+tree and a write-ahead
log (WAL). It must cover what ceph-rust needs from its metadata tree, but
it is generic: any object, block or file store can use it.

| # | Requirement |
|---|---|
| 1 | Rust, async/.await through the whole stack, fast and easy to implement |
| 2 | First version: drives where a completed write is durable (write-through). Drives with a volatile write cache come later |
| 3 | A generic B+tree and a generic WAL. Keys and values are small |
| 4 | One tree is used from one thread, as in ceph-rust. Keep it easy to extend later |
| 5 | A clean design that is easy to prove correct |
| 6 | A clean implementation |
| 7 | The first commit is the simplest shape. Each later commit adds one thing, with its test |
| 8 | Device I/O is a trait: a plain file, a block device, or anything else |
| 9 | Zero copy wherever it is possible |
| 10 | Docs in simple English, short paragraphs, with tables and pictures |

Not required: any compatibility with ceph-rust, on disk or in the API.

## 2. The layers

![Five layers: caller, kv, tree beside wal, io, backends](diagrams/framework.png)

The engine is one crate, `btree-kv`, at the root of the repository, with
one module per layer.

| Module | Job | Knows about |
|---|---|---|
| `io` | The `Device` and `Clock` traits, the buffer trait, a "slice of a device" adapter, the simulated device | Nothing else |
| `wal` | A ring of opaque records on a device region | `io` |
| `tree` | Pages, the page cache, the seven operations, checkpoint images | `io` |
| `kv` | Batches, commit, recovery, checkpoint driver, hooks | All three |

The tree does not know the WAL exists. Only `kv` knows the order in
which the two are written. A test, `tests/layers.rs`,
fails if a layer names one above it.

**Changed on 2026-12-08.** The layers were four crates (`bt-io`,
`bt-wal`, `bt-tree`, `bt-kv`), so Cargo kept them apart. They became
modules of one crate to publish the engine on crates.io:

- **Less to promise.** Across crates, every item `kv` uses from `tree`
  (the checkpoint steps, `apply_if`, `decode`) has to be `pub`. Once
  published, that makes each one a semver promise. Inside one crate they
  are `pub(crate)`.
- **One name and one version.** One docs page, and no publish order or
  version bumps across five crates.
- **What it costs.** Cargo no longer stops `tree` from naming `wal`. The
  layers test does that now.

**Changed on 2026-12-09.** The crate moved from `crates/btree-kv/` to the
root of the repository, as redb, fjall and sled keep theirs. With one
crate, `crates/` was a level with nothing beside it, and a package takes
only the files in its own directory: the licenses at the root were left
out. `include` in `Cargo.toml` keeps `docs/` and `bench/` out of the
package.

The io_uring device is the module `uring`, behind a feature of the same
name, and the one module with `unsafe`. Without the feature the crate
forbids `unsafe`. The allocation budget is a test of the crate,
`tests/budget.rs`, and the one test that allows `unsafe`: a counting
global allocator needs it.

A caller sees the store's types at the crate root (`btree_kv::Store`,
`Config`, `Error`, ...), and the modules `io`, `sim` and `uring`. `tree`
and `wal` are private. `Error` is one flat enum, and it and `Config` are
`#[non_exhaustive]` (`design.md` section 39).

## 3. The API a caller sees

```rust
let store = Store::create(device, Config::default()).await?;  // a new store
let store = Store::open(device, config, |lsn, payload| ...).await?;  // after a restart; replays the log

// writes: a batch, applied in order, all or nothing
let mut b = store.batch(payload);          // opaque bytes, back in the replay hook
b.put(key, value);
b.del(key2);
b.del_range(start, end);
let lsn = store.commit(b).await?;          // returns when durable

// reads: zero copy inside the closure
store.get_with(key, |value: &[u8]| ...).await?;
store.get_le_with(key, |key, value| ...).await?;   // predecessor
let mut cur = ScanCursor::new(start, Some(end));
store.scan(&mut cur, |key, value| ControlFlow::Continue(())).await?;  // can stop and go on

let owned: Option<Vec<u8>> = store.get(key).await?;   // convenience copy

store.durable(lsn).await?;     // wait until this LSN is on the device
store.checkpoint().await?;     // explicit; also used at shutdown
store.run(&clock).await;       // background work; the caller spawns this
```

`getting-started.md` section 4 lists every call.

| Point | Rule |
|---|---|
| Keys and values | Byte strings, ordered by `memcmp`. Key up to about 1 KiB, value up to a quarter page. Larger is rejected; the caller splits it |
| Operations | `get`, `put`, `del`, predecessor, forward scan that can stop and resume, range delete, atomic batch |
| Transactions | A batch has no reads inside it. There are no snapshots: a long scan may see changes made while it runs |
| Background work | The engine never spawns a task or a thread. The caller spawns `run(&clock)` on its own executor |
| Pressure | When dirty pages or the WAL are full, `commit().await` waits for a checkpoint. There is no `Busy` error |

## 4. Guarantees a user must know

### 4.1 Visible before durable

![One commit: prepare, apply (visible), append, write (durable), and a later checkpoint](diagrams/write-path.png)

A batch is applied to the pages in memory first and written to the WAL
second. So there are two moments:

| Moment | Who can see the batch |
|---|---|
| Applied | Every task on this tree: `get` and `scan` return it at once |
| Durable | Also a restart after a crash. `commit().await` returns here |

**The point to know:** between the two moments a read can return a value
that a crash would lose.

- A later **write** is always safe. Its record comes after the earlier
  one in the WAL, so it cannot be durable unless the earlier one is.
- A **read** that will be shown to the outside world must wait:
  call `store.durable(lsn).await` first, or order reads behind writes in
  the layer above, as Ceph does per object.

File systems, BlueStore and ceph-rust work this way. Databases in their
strict mode (LMDB, SQLite `FULL`, PostgreSQL `synchronous_commit=on`) do
the opposite and hide a commit until it is durable.

One order holds everywhere: apply order = LSN order = WAL order = replay
order.

### 4.2 Crash safety

After a crash the store is the last checkpoint plus every WAL record
after it, replayed through the same apply code. A torn, lost or
misdirected page write is detected by checksum and address checks.

### 4.3 Errors

| Event | Result |
|---|---|
| A page fails its checks when loaded | `Corrupt` for that operation only |
| A device write fails, a call is dropped while it writes the log, a checkpoint that started is dropped, or an internal rule is broken | The store is poisoned: every later call fails |
| Any content read from the device | Never a panic. Load checks include key order and "an interior page is not empty" |

## 5. Core design

The base is the "best-fit design" of the requirement note, section 7.

| Part | Rule |
|---|---|
| Logical WAL | Log key-value operations, never page images. One sequential write per commit; group commit under load |
| Pages in memory | A batch changes cached pages at once. Dirty pages stay in memory until a checkpoint |
| Prepare, then apply | A batch first makes every page it needs resident, then applies in one step |
| Checkpoint | Write each dirty page to a new address, then flip root slot A or B. The old tree is valid until the flip |
| Parent names the child | An interior entry holds the child's device address and checksum. No sibling links, no logical page table |
| Page | One size set at format time (default 8 KiB, 4 to 32 KiB). Slotted. Header: checksum, own address, LSN, format version |
| Range delete | Unlink whole subtrees; read only the two edge paths; free the rest later |
| Cache | A fixed page budget, CLOCK eviction, pages loaded by a scan go first |
| Layout | Superblock and its copy, WAL ring, then the page area with root slots A and B in its first two pages and a copy of each in its last two. The superblock says where the two areas start. Fixed size in the base |
| Page allocator | A bitmap in memory. Each checkpoint saves what changed in it, and the whole bitmap when those lists are as long (`design.md` 36.1). A freed page is reusable only after the root slot is durable |

### 5.1 Async, and the one rule that keeps it correct

Every public call is `async`. Many operations may be in flight on one
tree: while one waits for a page read, others run.

**Rule: no change spans an `.await`.** Once an operation starts to change
the tree in memory, it finishes before it reaches any `.await`. All
waiting happens before the first byte changes.

```
 WRONG: a change spans an await            RIGHT: wait first, then change
 --------------------------------          ------------------------------
 find leaf L                               loop:
 move half of L's keys to new leaf R         find leaf L and its parent P
 parent P is not cached:                     P not cached?  load(P).await, try again
   load(P).await   <-- other tasks run       all pages here: leave the loop
 add R to P                                -- no .await below this line --
                                           move half of L's keys to R
                                           add R to P
```

| Phase | May it await? | What it does |
|---|---|---|
| Prepare | Yes | Load every page the change will touch. After any wait, check the position again |
| Apply | No | Change the pages in memory, in one go |

So the invariant is one sentence: **the tree is consistent at every
`.await`**. In code, the tree state sits behind one wrapper (a `RefCell`
today), and no borrow is held across an `.await`. A scan keeps "the next
key to return", not a page position.

### 5.2 Checkpoint beside the transactions

A checkpoint is an async task. It starts by noting a generation number:
one counter bump, no walk over the dirty pages. A batch that then wants
to change a page of the older generation first sets a copy aside for the
checkpoint (copy-before-write).

| Trigger | Default |
|---|---|
| WAL ring in use | 50 % (this bounds recovery time). A setting since `design.md` 38 |
| Dirty pages | A quarter of the cache; it was 1/8. A setting since `design.md` 38 |
| Time with something dirty | 5 s |
| Request | `checkpoint().await` |

### 5.3 The device trait

```rust
pub trait IoBuf: AsRef<[u8]> + AsMut<[u8]> + 'static {}

pub trait Device {
    type Buf: IoBuf;
    fn geometry(&self) -> Geometry;               // block size, block count, max transfer
    fn alloc(&self, len: usize) -> Self::Buf;     // zeroed, whole blocks
    async fn read_at(&self, block: u64, buf: Self::Buf) -> (Result<()>, Self::Buf);
    async fn write_at(&self, block: u64, buf: Self::Buf) -> (Result<()>, Self::Buf);
    async fn sync(&self) -> Result<()>;
}

pub trait Clock {
    fn now(&self) -> Duration;                    // since a fixed origin
    async fn sleep(&self, d: Duration);
}
```

| Decision | Why |
|---|---|
| The device owns the buffer type | Some backends must use their own memory (SPDK hugepages, registered io_uring buffers). ceph-rust does the same (`BlockDev::Buf`) |
| A buffer goes in by value and comes back with the result | The only shape that works for completion-based and direct I/O |
| `sync()` is in the trait from the first commit | The engine calls it at its durability points, such as a WAL unit, the pages of a checkpoint, the root slot, and the start of `open`. A write-through backend returns at once. A cached drive or a buffered file needs no engine change later |
| Generic (`Store<D: Device>`), no `dyn` | `async fn` in a trait needs no boxing this way |
| `wal` and `tree` each take a device handle | One device sliced into regions, or two devices (a WAL on a faster drive) |
| `Clock` is a trait | The engine depends on no runtime; the simulator uses virtual time |

Backends: a simulated device (commit 1), a plain file with ordinary
positional reads and writes as the reference example (it blocks, so it is
for tests and tools), and io_uring for files and block devices.

### 5.4 Zero copy

| Path | Copies | How |
|---|---|---|
| Device to page cache | 0 | The cache holds the device's buffer |
| Page cache to device at a checkpoint | 0 | The page buffer is handed to `write_at`; the checksum is computed in place |
| Page changed during a checkpoint | 1 page | Copy-before-write |
| `get_with`, `scan` to the caller | 0 | Slices point into the cached page, valid inside the closure |
| `put`: caller to tree | 1 | Into the page image |
| `put`: caller to WAL | 1 | Into the WAL unit buffer |
| WAL replay | 0 | Records are slices of the read buffer |

- A written key or value is copied **three times** and nowhere else: into
  the batch, from the batch into its page, and from the batch into the
  device buffer of its log unit. (The plan first said twice. That would
  need the batch buffer itself to go to the device, which needs vectored
  writes in the device trait; it is left for later.)
- A batch is encoded once, directly in WAL record format. The tree is
  changed from that buffer, and the log takes that buffer by value.
- A cached read allocates nothing. Tests enforce both with a counting
  allocator.
- Later and optional: conversions between a device buffer and
  `bytes::Bytes`, for a caller's own large data.

### 5.5 Hooks for the caller

| Hook | When | Use |
|---|---|---|
| Opaque payload in a WAL record | At commit | For example: the data blocks a write allocated and freed |
| Replay hook | Recovery, once per record | Rebuild the caller's state from the payloads |
| Checkpoint hook | In the step that fixes the checkpoint LSN | Write caller state as keys, unlogged. Safe because replay can rebuild it |

### 5.6 Ready for more than one thread later

| Habit from commit 1 | What it buys |
|---|---|
| All shared state behind one wrapper type | A real lock replaces `RefCell` in one place |
| Pages reached only through a handle | A per-page latch has a place to go |
| No thread-bound types in the public API | Making the engine `Send` is not an API break |
| The "no change spans an `.await`" rule | Becomes "no change spans a latch release": the same proof |

## 6. Tests

| Tool | From commit | Checks |
|---|---|---|
| Simulated device with crash, torn-write and lost-write injection | 1 | Every write point can be a crash point |
| Model test against `BTreeMap` | 3 | Every operation gives the model's answer |
| Deterministic single-thread executor with a seed | 7 | Interleavings of operations in flight |
| Whole-tree checker: key order, every page referenced once, bitmap equals what is reachable | 8 | After every checkpoint and recovery in tests |
| Counting allocator | With the read path | The zero-copy budget |

Every commit adds its feature together with its model and crash tests.

## 7. Commit order

| # | Adds | Tested by |
|---|---|---|
| 1 | Workspace, `bt-io` traits (now the module `io`), simulated device, CI (fmt, clippy, test) | Device unit tests |
| 2 | Slotted page: encode, search, insert, remove | Page unit and fuzz tests |
| 3 | In-memory tree growing by splits: `get`, `put`, `del` | Model test |
| 4 | Scan with a resumable cursor, predecessor lookup | Model test |
| 5 | Batch: prepare, then apply in one step | Model test with random batches |
| 6 | Pages written to and loaded from the device, with checks; async API, one operation at a time; plain file backend | Reload and compare |
| 7 | Many operations in flight | Interleaving tests |
| 8 | Checkpoint: shadow paging, page allocator, A/B root slot | Crash at every write |
| 9 | `bt-wal` (now `wal`): ring, units, `append`, `durable`, `release`, `replay` | Torn and lost write tests |
| 10 | `bt-kv` (now `kv`): commit = apply + log; recovery = root slot + replay; payload and replay hook | Crash at every write, compare with the model |
| 11 | Checkpoint beside transactions (copy-before-write) | Crash tests under load |
| 12 | Bounded cache with CLOCK eviction | Model test with a tiny cache |
| 13 | Structural range delete and lazy free | Model and leak tests |
| 14 | Leaf merge | Fill-ratio tests |
| 15 | Group commit, `run()` driver, checkpoint triggers, back-pressure | Simulator timing tests |
| 16 | io_uring backend | The same suites on a file |
| 17+ | Checkpoint hook, prefix compression, smaller leaves, leaf deltas, `bytes` conversions, benchmarks | Each its own |

The engine is correct and crash-safe at commit 10. Everything after is
performance or reach.

Benchmarks mirror the runs of the requirement note: create, overwrite
(uniform and zipf), tree in the cache and tree four times the cache. They
report operations per second, tree bytes and WAL bytes per update, and
page reads per operation. The numbers to compare with: 1.0 to 2.4 times
the payload when the tree fits in the cache.

## 7a. Status

The plan for what is not done is in [`plan-next.md`](plan-next.md).

| # | Commit | State |
|---|---|---|
| 1-16 | Everything from the workspace to the io_uring backend | Done, each with its tests |
| 17+ | Allocation-count tests | Done |
| 17+ | Benchmark with write-cost counters | Done (`cargo run --release --example bench`) |
| 18 | Checkpoint hook for caller state | Done. See `design.md` section 23 |
| 17a-17e | Leaf deltas: formats, settling at the freeze, cleaning and folding, the cap as a setting, entries built ahead of the freeze | Done. See `design.md` sections 19 to 22 |
| 17f | The freeze step under 10 ms | Partly: a usual freeze takes 8 to 9 ms, the longest 20 ms. What is left is settling each dirty leaf (`design.md` 34) |
| 19a | Prefix compression in leaves | Done. See `design.md` section 24 |
| 19b | Compact interior pages | Put off: interior pages are 0.3 % of the benchmark tree (`plan-next.md` 19) |
| 21 | `bytes` conversions for device buffers | Done, behind the feature `bytes`. See `design.md` section 26 |
| 20a | Direct I/O with aligned buffers in `uring`, durability modes | Done. See `design.md` section 25 |
| 20b | Buffers registered with the ring | Done: `Options::arena`. See `design.md` section 28. No gain shows on the slow virtual disk (`design.md` 30.2). On a real NVMe drive the whole benchmark runs 11% faster with it (`design.md` 31.1) |
| 22 | Licence files | Done: MIT or Apache-2.0, as the ioutgt project: `LICENSE-MIT` and `LICENSE-APACHE` |
| 22 | Batch size limit by the pages a batch misses | Done. See `design.md` 12.2 |
| 22 | Benchmark on a disk | Done on a virtual disk (`design.md` 27, 30). Done on a real NVMe drive set to write-through, with a profile and ceph-rust next to it (`design.md` 31). A drive with power-loss protection is still to do |
| - | A profile on NVMe: one descent for each operation, one kernel call for a round of requests, and three smaller things | Done. 8% to 30% more transactions a second. See `design.md` section 35 |
| - | Format 2: the bitmap written as change lists; feature bits, room and a second copy for the superblock; feature bits and room in the root slot | Done. On a device of 256 GiB the tree bytes for each update fall by half with a small cache. Older stores are not read. See `design.md` section 36 |
| - | Format 3: a copy of each root slot in the last two pages (#157). One damaged page must not lose the newest checkpoint, whose log is all that is kept. This takes the place of the decision to keep the log of the older slot too: that made up to 64% more tree bytes for each update, because `run` made about twice as many checkpoints; the copy makes about 1% at most | Done. See `disk-format.md` 5.1 and 10.2 |
| - | `Tree::check` on a cold tree is quadratic | Done: the tree is loaded level by level first (`design.md` 33) |
| 23 | Publish on crates.io as one crate, `btree-kv` (section 2) | Ready to publish. Done: the layers are modules, checked by a test; io_uring is the feature `uring`; `tree` and `wal` private, one flat `Error`. The crate is at the root of the repository; `README.md` is the crate docs, `CHANGELOG.md` names the format of each release, and the package metadata is set (`design.md` 41); CI runs a publish dry run. Left to the owner: tag `v0.1.0`, `cargo publish`, add the `io-target` team as an owner |

## 8. Conventions

| Item | Choice |
|---|---|
| Rust | 2024 edition; 1.88 or newer (`rust-version`), which a minor release may raise |
| Unsafe | Forbidden in the crate without the feature `uring`; with it, allowed only in the module `uring`. `tests/budget.rs` allows it for its counting allocator |
| Dependencies | Few and small: `crc32c`; `bytes`, `io-uring`, `libc` and `vstd` (for the proofs) only behind features |
| License | MIT OR Apache-2.0, as the ioutgt project |
| Docs | This plan, changed with each decision; then `docs/design.md`, which catches up in docs commits of its own |

## 9. Not in this plan

- Compatibility with ceph-rust.
- Snapshots or MVCC inside the tree.
- Several threads on one tree (only kept possible, section 5.6).
- A store that grows after format.
- Leaf deltas in the base (a late commit).
- An owned read handle that pins a page across awaits (only if a caller needs it).

## 10. Diagram sources

`docs/diagrams/*.html` are the sources; `.svg` and `.png` are exported
from them.
