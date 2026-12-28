# btree: an async B+tree key-value engine in Rust

A small, embedded key-value store: a copy-on-write **B+tree** plus a
**write-ahead log**, async from top to bottom, with no runtime of its own.

It was built for the metadata of a storage daemon (a Ceph OSD in Rust),
but it is generic: any object, block or file store can use it.

```rust
let store = Store::create(device, config).await?;

let mut b = store.batch(b"");
b.put(b"fruit/apple", b"red");
b.del(b"fruit/banana");
let lsn = store.commit(b).await?;                 // returns when durable

store.get_with(b"fruit/apple", |v| v.len()).await?;   // zero copy
```

## Contents

- [Why it may fit you](#why-it-may-fit-you)
- [Features](#features)
- [Architecture at a glance](#architecture-at-a-glance)
- [Status](#status)
- [Speed](#speed)
- [Documentation map](#documentation-map)
- [License](#license)

## Why it may fit you

| You want | What the engine does |
|---|---|
| Your own executor | No tokio, no threads, no spawned tasks. You spawn `run()` yourself |
| Your own I/O | Generic over a `Device` trait: io_uring, a plain file, SPDK, a simulator |
| Zero-copy reads | A read hands you a slice that lies in the cached page |
| Crash safety you can check | Every write point is a tested crash point, on a simulated device |
| Low write cost | Logical log, group commit, leaf deltas, key prefix compression |
| Code you can read | About 13,000 lines of Rust; in the engine, `unsafe` only in the io_uring device |

## Features

| Area | What is there |
|---|---|
| Operations | `get`, `put`, `del`, predecessor lookup, resumable forward scan, range delete, atomic batch |
| Durability | Write-ahead log with group commit; `commit().await` returns when durable |
| Checkpoints | Shadow paging with A/B root slots; they run beside commits |
| Recovery | Latest checkpoint + log replay, through the same apply code |
| Integrity | CRC-32C on every page and log unit; torn, lost and misdirected writes are detected |
| Memory | Bounded page cache with CLOCK eviction; reads allocate nothing |
| Back-pressure | A commit waits when the log or the cache is full. There is no `Busy` error |
| Backends | Simulated device, plain file, io_uring (buffered, direct I/O, FUA, registered buffers) |
| Caller hooks | Opaque payload per batch, replay hook, checkpoint hook for caller state |

## Architecture at a glance

![Five layers: caller, kv, tree beside wal, io, backends](diagrams/framework.png)

The engine is one crate, `btree-kv`, with one module per layer:

| Module | Job | Depends on |
|---|---|---|
| `io` | `Device` and `Clock` traits, simulated device, file device | nothing |
| `wal` | A ring of opaque log records | `io` |
| `tree` | Pages, page cache, tree operations, checkpoints | `io` |
| `kv` | The store: commit, checkpoint, recovery, hooks | all three |
| `uring` | A `Device` on io_uring; the feature `uring` (Linux) | `io` |

One of its tests counts heap allocations: `tests/budget.rs`, with a
counting global allocator.

The tree does not know the log exists. Only `kv` knows the order in
which the two are written. A test checks that no layer names one above it.

## Status

| Item | State |
|---|---|
| Version | 0.1.0, not yet on crates.io |
| Correct and crash-safe core | Done, with model and crash tests |
| io_uring backend, direct I/O | Done |
| Leaf deltas, prefix compression | Done |
| Threads | One tree is used from one thread. More is kept possible, not built |
| Not planned | Snapshots or MVCC, a store that grows after format |

Open work is listed in [`plan-next.md`](plan-next.md).

## Speed

Transactions per second on one NVMe drive, 64 tasks committing on one
core, three puts of 200-byte values per transaction, next to the tree of
ceph-rust that this engine was modelled on. One machine, so read it as a
shape, not a promise.

| Run | Cache | btree | ceph-rust |
|---|---|---|---|
| Create | larger than the tree | 502 K | 399 K to 532 K |
| Overwrite, uniform | larger than the tree | 104 K | 74 K |
| Overwrite, skewed | larger than the tree | 229 K | 188 K |
| Overwrite, uniform | a quarter of the tree | 33 K | 16 K |
| Overwrite, skewed | a quarter of the tree | 76 K | 43 K |

The `btree` column is from [`design.md`](design.md) section 35.4, the
ceph-rust column from section 32.10. Later sections (36 to 38) measure
single changes on top of these.

## Documentation map

| Read this | To learn | Time |
|---|---|---|
| [`getting-started.md`](getting-started.md) | Build, test, a first program, the API, configuration | 10 min |
| [`../CHANGELOG.md`](../CHANGELOG.md) | What each release changed, and the on-disk format it reads | 2 min |
| [`architecture.md`](architecture.md) | Layers, on-disk layout, how a commit, checkpoint and recovery flow | 15 min |
| [`disk-format.md`](disk-format.md) | Every structure on the device, field by field, with a dumped store | 15 min |
| [`code-map.md`](code-map.md) | Which file does what, and a reading order through the code | 15 min |
| [`contributing.md`](contributing.md) | The rules every change must keep, tests, commit style | 10 min |
| [`coverage.md`](coverage.md) | Which rule is checked by which proof, model or test, and what is not covered | 5 min |
| [`glossary.md`](glossary.md) | The words used in the code and the docs | look-up |
| [`improvements.md`](improvements.md) | Research, what was tried and measured on NVMe, and what format 2 took from it | 15 min |
| [`plan.md`](plan.md) | The agreed design and why each decision was made | 20 min |
| [`design.md`](design.md) | What is built, section by section, with measurements | reference |
| [`plan-next.md`](plan-next.md) | What is left to do | 10 min |

Suggested order for a new developer:

```
 README  ->  getting-started  ->  architecture  ->  code-map  ->  contributing
                                       |
                                       +-->  plan.md (why)  ->  design.md (details)
```

## License

MIT or Apache-2.0, at your choice. See `LICENSE-MIT` and `LICENSE-APACHE`.
