# Getting started

How to build the crate, run a first program, and use the API.
For the big picture see [`architecture.md`](architecture.md).

## Contents

- [1. Build and test](#1-build-and-test)
- [2. Add it to your project](#2-add-it-to-your-project)
- [3. A first program](#3-a-first-program)
- [4. The API in one table](#4-the-api-in-one-table)
- [5. Three things to know before you rely on it](#5-three-things-to-know-before-you-rely-on-it)
  - [5.1 Visible before durable](#51-visible-before-durable)
  - [5.2 Limits](#52-limits)
  - [5.3 Errors](#53-errors)
- [6. Configuration](#6-configuration)
  - [6.1 The fields](#61-the-fields)
  - [6.2 When a checkpoint happens](#62-when-a-checkpoint-happens)
- [7. A real drive: the feature `uring`](#7-a-real-drive-the-feature-uring)
  - [7.1 Open a drive](#71-open-a-drive)
  - [7.2 How a write becomes durable](#72-how-a-write-becomes-durable)
  - [7.3 A store in a file](#73-a-store-in-a-file)
  - [7.4 The executor](#74-the-executor)
- [8. Your own device](#8-your-own-device)
- [9. Benchmark knobs](#9-benchmark-knobs)

## 1. Build and test

You need Rust 1.88 or newer (2024 edition). The feature `uring` needs Linux.

| Task | Command |
|---|---|
| Format check | `cargo fmt --all --check` |
| Lints | `cargo clippy --workspace --all-targets -- -D warnings` |
| All tests | `cargo test --workspace` |
| The same with the features `bytes` and `uring` (Linux) | `cargo test --workspace --all-features` |
| What crates.io would get, built from the package | `cargo publish --dry-run` |
| One test, by part of its name | `cargo test a_crash_tears` |
| Benchmark in memory | `cargo run --release --example bench` |
| Benchmark on a file or drive | `cargo run --release --features uring --example bench_uring -- <path> [mode]` |

`bench_uring` **overwrites** `<path>`: 2 GiB from its start, or
`BT_STORE_GB` gibibytes. A path that is missing is created. `mode` says
how a write becomes durable; an unknown mode panics.

| `mode` | Direct I/O | `Durability` | What `sync` does |
|---|---|---|---|
| `buffered` | No | `Sync` | `fdatasync` |
| `sync` (default) | Yes | `Sync` | `fdatasync` |
| `write-through` | Yes | `WriteThrough` | Nothing |
| `fua` | Yes | `Fua` | Nothing; each write carries FUA |

## 2. Add it to your project

The engine is one crate, `btree-kv`, on crates.io from 0.1.0 on:

```toml
[dependencies]
btree-kv = "0.1"
# or, with the io_uring device for real drives (Linux):
# btree-kv = { version = "0.1", features = ["uring"] }
# or what is on main now:
# btree-kv = { git = "https://github.com/io-target/btree" }
```

## 3. A first program

This runs on the simulated device, which is memory. Nothing else is
needed: no runtime, no file.

```rust
use btree_kv::sim::{SimDevice, block_on};
use btree_kv::{Config, ScanCursor, Store};
use std::ops::ControlFlow;
use std::rc::Rc;

fn main() -> btree_kv::Result<()> {
    // 64 MiB of 4 KiB blocks, in memory. Any `Device + Clone` works here.
    let dev = Rc::new(SimDevice::new(4096, 16384, 0));
    // 8 KiB pages, 8 MiB of cache, a log of 1024 blocks; see section 6
    let mut cfg = Config::default();
    cfg.id = 1; // new for every format of a device

    block_on(async {
        let store = Store::create(dev.clone(), cfg).await?;

        // write: one batch, all or nothing
        let mut b = store.batch(b"");
        b.put(b"fruit/apple", b"red");
        b.put(b"fruit/banana", b"yellow");
        b.put(b"fruit/cherry", b"dark red");
        b.del(b"fruit/banana");
        let lsn = store.commit(b).await?; // returns when durable
        println!("lsn {lsn}");

        // read: zero copy inside the closure
        let len = store.get_with(b"fruit/apple", |v| v.len()).await?;
        assert_eq!(len, Some(3));
        assert_eq!(store.get(b"fruit/banana").await?, None);

        // predecessor: the greatest key at or below this one
        let below = store.get_le_with(b"fruit/b", |k, _| k.to_vec()).await?;
        assert_eq!(below.as_deref(), Some(&b"fruit/apple"[..]));

        // scan a range; the cursor is a key, so a scan can stop and go on
        let mut cur = ScanCursor::new(b"fruit/", Some(b"fruit0"));
        store
            .scan(&mut cur, |k, v| {
                println!("{} = {}", String::from_utf8_lossy(k), String::from_utf8_lossy(v));
                ControlFlow::Continue(())
            })
            .await?;

        store.checkpoint().await?;
        Ok::<_, btree_kv::Error>(())
    })?;

    // "restart": open again and recover
    block_on(async {
        let store = Store::open(dev.clone(), cfg, |_lsn, _payload| {}).await?;
        assert_eq!(store.get(b"fruit/cherry").await?.as_deref(), Some(&b"dark red"[..]));
        Ok(())
    })
}
```

## 4. The API in one table

The main calls of `btree_kv::Store<D>`. Every call takes `&self`, so many
calls can be in flight on one thread.

| Call | Meaning |
|---|---|
| `Store::create(dev, cfg)` | Format the device, return an empty store |
| `Store::open(dev, cfg, replay)` | Recover. `replay(lsn, payload)` runs for each batch that is applied again |
| `store.batch(payload)` | A new batch. `payload` is your opaque bytes; they come back in `replay` |
| `batch.put(k, v)`, `.del(k)`, `.del_range(start, end)` | Add operations. `end` is excluded |
| `store.commit(batch)` | Apply, log, and wait until durable. Returns the LSN |
| `store.commit_with(batch, at_apply)` | The same; `at_apply(lsn)` runs in the step that applies |
| `store.durable(lsn)` | Wait until that LSN is on the device |
| `store.get(k)` | A copy of the value |
| `store.get_with(k, f)` | `f(&value)` in place, no copy |
| `store.get_le_with(k, f)` | `f(&key, &value)` for the greatest key at or below `k` |
| `store.scan(&mut cursor, f)` | Entries in key order until the range ends or `f` breaks |
| `store.checkpoint()` | Make the tree durable now and trim the log |
| `store.run(&clock)` | Background checkpoints. **You** spawn it; `store.stop()` ends it |
| `store.set_checkpoint_hook(hook)` | Keep your own state in the tree, unlogged |
| `store.check()` | Walk and verify the whole tree. Returns the number of keys |
| `store.stats()` | Page reads, tree bytes, log bytes, longest freeze |
| `store.last_lsn()`, `.checkpointed_lsn()`, `.dirty_pages()`, `.free_pages()`, `.log_free_blocks()`, `.delta_stats()` | Counters and state, for a monitor or a test |

Closures passed to reads must not call the store.

## 5. Three things to know before you rely on it

### 5.1 Visible before durable

A batch can be read by other tasks as soon as it is applied. That is
before `commit` returns.

![One commit: prepare, apply (visible), append, write (durable), and a later checkpoint](diagrams/write-path.png)

| If you | Then |
|---|---|
| Write after an earlier write | Safe. The log is in LSN order |
| Show a read value to the outside world | First `store.durable(lsn).await`, or order reads behind writes in your layer |

### 5.2 Limits

| Item | Limit (8 KiB page) |
|---|---|
| Key | 1/8 of a page: 1 KiB |
| Key plus value | A quarter page minus 32 bytes: about 2 KiB |
| Batch | Should touch well under half of `cache_pages` pages, and must be smaller than 4 GiB with its payload, else `BatchTooLarge` |
| Store size | Fixed at format time |
| Threads | One thread per store |
| Transactions | No reads inside a batch, no snapshots. A long scan may see later changes |

### 5.3 Errors

| Error | Meaning | What to do |
|---|---|---|
| `Corrupt(..)` from a read | A page failed its checks | That call fails; other pages keep working |
| `Corrupt(..)` from `open` | A checkpoint or the log is damaged; the store does not open | Open again: one bad read of the log gives this too. If it stays, restore the device from a copy |
| `Corrupt("the log is out of LSNs")` from `checkpoint` or `commit` | The device came with a damaged checkpoint that starts the log near the last LSN; the store is poisoned | Open again: every commit that returned `Ok` is there. Copy the data to a new store, without `run`, `checkpoint` or a commit on this one: a checkpoint fails again |
| `Corrupt("the tree is out of checkpoint numbers")` from `checkpoint` or `commit` | The device came with a damaged checkpoint whose number is near the highest one; the store is poisoned | The same as for the LSNs |
| `Corrupt("the tree is too high")` from `checkpoint` or `commit` | The device came with a made-up checkpoint whose tree has about 128 levels, and a put added one; the store is poisoned | The same as for the LSNs |
| `Poisoned` | A device write or a checkpoint failed earlier, or a call was dropped while it wrote the log, such as a `commit` with a timeout, or the future of a checkpoint (also one that a `commit` or `run` made) was dropped after it started to write | Open the store again. To do so on a new `Device` for the same file, drop the old one first |
| `KeyTooLong { .. }`, `EntryTooLarge { .. }` | Over the limits above | Split the value |
| `BatchTooLarge` | The batch touches too many pages, is larger than one log unit, or has 4 GiB or more; nothing changed. From `checkpoint`, it is the batch of the checkpoint hook; from a commit that makes a checkpoint, it can be | A smaller batch. If a batch of the hook or of `apply_unlogged` touched too many pages, the store is poisoned: open it again |
| `BadBatch(..)` | A put inside an earlier range delete of the batch, or two range deletes that overlap; nothing changed | Fix the batch |
| `NoSpace` | The device is full | |
| `LogFull` | The batch does not fit in the log even after a checkpoint | A smaller batch, or a larger `log_blocks` |
| `NotAStore(..)` | The device holds no store, or one of another `id`, page size or log size | Check the device and the `Config` |
| `BadConfig(..)` | The `Config` cannot be used: a share out of range, a bad page size, a cache below 64 pages, a log too small; at `open`, also a cache too small to replay a batch of the log | Fix the `Config`; at `open`, the `cache_pages` the store was written with |
| `Io(..)` | The device failed a call. A failed write (of a commit, `durable`, `apply_unlogged` or a checkpoint) poisons the store; a failed read fails only its own call. A call that waited for the log write of a call that was dropped gets it too | After a write: open the store again. After a read: try again |

`Error` is one flat enum, and new variants may come in a minor release:
keep a `_` arm when you match it.

Nothing read from the device can make the engine panic.

## 6. Configuration

### 6.1 The fields

Start from `Config::default()` and set the fields that differ. `Config`
may get new fields in a minor release, so it cannot be written as a
struct literal outside the crate.

`page_size`, `log_blocks` and `id` are fixed when the device is
formatted: an open with other values is refused. The other fields may
change from one open to the next.

| Field | Fixed at format? | Meaning | Default | Hint |
|---|---|---|---|---|
| `page_size` | Yes | Bytes per tree page: a power of two, 4 to 32 KiB, whole device blocks | 8192 | |
| `log_blocks` | Yes | Device blocks of the log ring | 1024 | Bounds recovery time |
| `id` | Yes | A number that is new for every format of the device | 1 | Set your own: it tells the log of this store from the log of an earlier one |
| `cache_pages` | No | Most pages kept in memory, at least 64 | 1024 | Size it to your memory |
| `delta_cap` | No | Most bytes of leaf delta chains in memory; 0 turns leaf deltas off | 16 MiB | 16 MiB and up |
| `checkpoint_interval` | No | `run` makes a checkpoint after this time if something changed | 5 s | |
| `checkpoint_log_percent` | No | `run` makes a checkpoint when this share of the log is in use, 1 to 100 | `Config::LOG_SHARE`, 50 | |
| `checkpoint_dirty_percent` | No | ... or when this share of the cache is dirty pages, 1 to 50 | `Config::DIRTY_SHARE`, 25 | |

### 6.2 When a checkpoint happens

When does a checkpoint happen? There are three ways in, and one
checkpoint runs at a time:

```mermaid
flowchart TD
    run["run(): every 10 ms"] --> changed{"anything committed since<br/>the last checkpoint?"}
    changed -- no --> idle([nothing to do])
    changed -- yes --> any{"log in use >= checkpoint_log_percent<br/>or dirty pages >= checkpoint_dirty_percent<br/>or checkpoint_interval has passed"}
    any -- no --> idle
    any -- yes --> ckpt

    commit["commit(), before it applies"] --> half{"half the cache dirty,<br/>or no room in the log?"}
    half -- no --> apply([apply and log the batch])
    half -- yes --> ckpt
    ckpt --> again([the commit tries again])

    you["store.checkpoint()"] --> ckpt

    ckpt["one checkpoint at a time:<br/>a second caller waits for the one that runs"]
```

A store works without `run`: a commit that must wait makes the
checkpoint itself, only later than `run` would.

## 7. A real drive: the feature `uring`

### 7.1 Open a drive

```rust
use btree_kv::{Error, Store};
use btree_kv::uring::{Durability, Options, UringDevice};
use std::rc::Rc;

let opts = Options { direct: true, durability: Durability::Sync, arena: 0 };
let dev = Rc::new(UringDevice::open_with(path, 4096, blocks, opts).map_err(Error::Io)?);
// the first time: format the drive
let store = Store::create(dev.clone(), cfg).await?;
// every later start: recover
// let store = Store::open(dev.clone(), cfg, |_, _| {}).await?;
```

### 7.2 How a write becomes durable

| `Durability` | For | `sync` does |
|---|---|---|
| `Sync` (default) | Any file, any drive | `fdatasync` |
| `WriteThrough` | A drive with power-loss protection, direct I/O only | Nothing |
| `Fua` | A drive with a volatile write cache, or a file; direct I/O only | Nothing; each write carries FUA |

Without direct I/O only `Sync` is accepted.

### 7.3 A store in a file

For a store in a file, make the file with
`UringDevice::create_with(path, 4096, blocks, opts)` and take `Fua` with
direct I/O. (`UringDevice::create` takes the default options: no direct
I/O, `Sync`.) Both write the whole file once, which a file system needs
before it is fast (about a second for each gigabyte). A file you made
yourself must be written once too; `fallocate` is not enough.

### 7.4 The executor

You bring the executor. One that sleeps calls `UringDevice::wait` when it
has nothing to run; one that never sleeps calls `UringDevice::poll`.
`examples/bench_uring.rs` holds a small one to copy from.

## 8. Your own device

Implement two traits from `io` and the whole engine runs on it.

```rust
pub trait Device {
    type Buf: IoBuf;                                   // the device owns its buffer type
    fn geometry(&self) -> Geometry;                    // block size, block count, max transfer
    fn alloc(&self, len: usize) -> Self::Buf;          // zeroed, whole blocks
    fn alloc_for_read(&self, len: usize) -> Self::Buf { self.alloc(len) }   // optional: need not be zeroed
    async fn read_at(&self, block: u64, buf: Self::Buf) -> (Result<()>, Self::Buf);
    async fn write_at(&self, block: u64, buf: Self::Buf) -> (Result<()>, Self::Buf);
    async fn sync(&self) -> Result<()>;
    async fn quiesce(&self) -> Result<()> { Ok(()) }    // optional: see below
}

pub trait Clock {
    fn now(&self) -> Duration;
    async fn sleep(&self, d: Duration);
}
```

The plain file device in `src/io/file.rs` is about 100 lines
without its tests and is the reference to start from.

`quiesce` matters if a call that is dropped can leave a request behind
that still writes later, as on io_uring. Then implement it: return when
every request that was started before has ended. `Store::open` and
`Store::create` call it first. A device that wraps another one passes it
on.

## 9. Benchmark knobs

Environment variables of both benchmarks:

| Variable | Meaning | Default |
|---|---|---|
| `BT_TASKS` | Tasks that commit at the same time | 8 |
| `BT_WORKLOAD=osd` | Transactions shaped like those of a Ceph OSD | three puts of 200 bytes |
| `BT_OBJECTS`, `BT_UPDATES` | Objects created, commits per run | 200,000 each |
| `BT_CACHE_PAGES` | Pages of the cache in the small-cache runs | A quarter of the tree |
| `BT_DELTA_CAP_MB` | The delta cap in MiB; 0 turns leaf deltas off | 16 |
| `BT_PAGE_SIZE` | Bytes of a tree page, 4096 to 32768; the cache keeps its size in bytes | 8192 |
| `BT_LOG_MB`, `BT_CKPT_SECS` | The log ring in MiB; `checkpoint_interval` in seconds | 64, 5 |
| `BT_CKPT_LOG_PCT`, `BT_CKPT_DIRTY_PCT` | The shares of the log and of the cache that start a checkpoint | 50, 25 |
| `BT_STORE_GB` | Size of the device in GiB. The data does not grow with it; the bitmap does | 2 |
| `BT_CREATE_ONLY` | Stop after the create run | |
| `BT_ARENA_MB` (`bench_uring`) | Memory registered with the ring | 0 |
| `BT_POLL` (`bench_uring`) | Set to anything, even `0`: never sleep; look for completions in a loop | Not set |

What the numbers mean is explained in [`design.md`](design.md) sections
18, 27, 30 to 32 and 35 to 38. The newest numbers are in the last ones.
