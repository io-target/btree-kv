# Architecture

The shape of the engine on one page. Each part links to the section of
[`design.md`](design.md) that has the details, and [`plan.md`](plan.md)
says why each decision was made.

## Contents

- [1. The crates](#1-the-crates)
- [2. On the device](#2-on-the-device)
- [3. The one rule: no change spans an `.await`](#3-the-one-rule-no-change-spans-an-await)
- [4. The write path: a commit](#4-the-write-path-a-commit)
- [5. The checkpoint](#5-the-checkpoint)
- [6. Recovery](#6-recovery)
- [7. The read path](#7-the-read-path)
- [8. Memory](#8-memory)
- [9. Failure model](#9-failure-model)
- [10. Rules that hold in every commit](#10-rules-that-hold-in-every-commit)

## 1. The crates

```mermaid
graph TD
    caller["your code + your executor"] --> kv
    kv["bt-kv<br/>Store: commit, checkpoint, recovery"] --> tree
    kv --> wal
    tree["bt-tree<br/>pages, cache, B+tree, checkpoint images"] --> io
    wal["bt-wal<br/>ring of opaque records"] --> io
    io["bt-io<br/>Device, Clock, Slice, Event, crc32c"]
    sim["SimDevice (tests)"] -.implements.-> io
    file["FileDevice"] -.implements.-> io
    uring["bt-uring<br/>UringDevice"] -.implements.-> io
```

| Crate | Job | Lines | `unsafe` |
|---|---|---|---|
| `bt-io` | The `Device` and `Clock` traits, `Slice`, `Event`, CRC-32C, simulated and file devices | 1,200 | forbidden |
| `bt-wal` | A ring of checksummed units of opaque records, group commit, replay | 750 | forbidden |
| `bt-tree` | Slotted pages, page cache, tree operations, leaf deltas, checkpoint images | 6,800 | forbidden |
| `bt-kv` | The store: joins tree and log | 1,200 | forbidden |
| `bt-uring` | A device on io_uring | 1,100 | needed |
| `bt-alloc-test` | A counting global allocator for the zero-copy tests | 140 | needed |

**The split is the main design constraint.**

- `bt-tree` does not know that `bt-wal` exists, and the other way round.
- Only `bt-kv` knows the order in which the tree and the log are written.
- Nothing knows a runtime. The engine is generic over `Device` and
  `Clock`, with no `dyn`.

## 2. On the device

```
 one device, in blocks:

 | superblock, copy | log ring ................... | tree area ................................ |
   blocks 0 and 1     a Slice (log_blocks)           a Slice (the rest)

 the tree area, in pages:

 | slot A | slot B | tree pages, delta pages, directory pages, bitmap and change list pages, in any order |
   page 0   page 1
```

| Part | Holds | Written |
|---|---|---|
| Superblock | Magic, version, feature bits, block and page size, store id, where the log and the tree start, checksum. Block 1 is a copy | Once, at `create` |
| Log ring | Units: header + records + padding to a whole block | At every commit group |
| Root slot A / B | Checkpoint number, root page, height, bitmap head, change list head, delta directory, caller meta | Last step of a checkpoint; number `n` goes to slot `n & 1` |
| Tree page | Slotted leaf or interior page; 8 KiB by default | At a checkpoint, to a new address |
| Delta page | Small changes of many leaves, packed | At a checkpoint |
| Bitmap pages | One bit per page: in use or free | Whole, when the change lists are as long as the bitmap |
| Change list pages | The bits of the bitmap that a checkpoint changed, as runs of pages | At a checkpoint |

A `Slice` makes a block range look like a device of its own. So the log
and the tree could also live on two drives.

Formats: [`design.md`](design.md) sections 2 (page), 8.1 (slots, bitmap),
9 (log unit), 19 (delta page).

## 3. The one rule: no change spans an `.await`

Every public call is `async`, and many calls are in flight on one
thread. What keeps the tree correct is one rule.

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

The code is built around it. `bt-tree` has two layers:

| Layer | File | May it await? | Its job |
|---|---|---|---|
| `Core` | `core.rs` | No | Every step on the pages in memory. A step finishes, or returns a `Want` (a page it needs) having changed nothing |
| `Tree` | `tree.rs` | Yes | Run a step; on a `Want`, read the page, `install` it, run the step again |

```mermaid
sequenceDiagram
    participant C as caller
    participant T as Tree (async)
    participant K as Core (RefCell, no await)
    participant D as Device
    C->>T: get(key).await
    T->>K: step: find(key)
    K-->>T: Want(page 9), nothing changed
    T->>D: read_at(page 9).await
    Note over T,D: other tasks run here, the tree is whole
    D-->>T: buffer
    T->>K: install(page 9), checked against its parent
    T->>K: step again: find(key)
    K-->>T: value, in place
    T-->>C: f(&value)
```

So **the tree is consistent at every `.await`**. `Core` sits in a
`RefCell` and no borrow is held across an `.await`. A real lock can
replace the `RefCell` in one place later.

Details: [`design.md`](design.md) sections 6 and 7.

## 4. The write path: a commit

```mermaid
sequenceDiagram
    participant C as caller
    participant S as Store (bt-kv)
    participant T as Tree
    participant W as Wal
    participant D as Device
    C->>S: commit(batch).await
    Note over S: wait here if the log is full<br/>or half the cache is dirty
    S->>T: prepare: load every page the batch needs
    rect rgb(230, 240, 255)
    Note over S,W: one step, no await
    S->>W: room for the record?
    S->>T: apply: change pages in memory
    S->>W: append(batch bytes) -> LSN
    end
    Note over T: the batch is VISIBLE to every task
    S->>W: durable(lsn).await
    W->>D: one unit for all waiting records, then sync
    Note over D: the batch is DURABLE
    S-->>C: Ok(lsn)
```

| Rule | How it is kept |
|---|---|
| Apply order = LSN order = log order = replay order | The batch is appended in the same step that applied it |
| A refused batch changes nothing | Sizes, pages and log room are checked before the first byte changes |
| A commit that returned is durable | It returns only after `wal.durable(lsn)` |
| Group commit | Records appended while a unit is being written go out together in the next unit |
| Copies of a written key or value | Three: into the batch, into its page, into the log unit buffer |

Details: [`design.md`](design.md) sections 5, 9.3 and 10.

## 5. The checkpoint

A checkpoint makes the tree in memory the durable one and lets the log
forget. It runs beside commits; only the **freeze** is a step that
others wait for (8 to 9 ms in the benchmark, 20 ms at most).

```
 freeze (one step, no await)
   give up dead subtrees, fold old delta chains
   ask the caller's checkpoint hook, apply its batch
   settle each dirty leaf: small change -> a delta entry; else write it whole
   note the generation and the last LSN "L"
        |
        v     commits go on from here: a page the checkpoint still needs
        |     is copied aside before it is changed (copy-before-write)
 write   tree pages, children before parents, to addresses the old checkpoint does not use
 write   delta pages and their directory, then the change list of the bitmap (or the whole bitmap)
 sync
 wait    wal.durable(L)              the checkpoint must never be ahead of the log
 write   the root slot (A or B)      <- the commit point; then sync
 free    the pages the old checkpoint used; release the log up to L
```

| If a crash happens | After restart |
|---|---|
| Before the root slot is written | The previous checkpoint is whole; the log replays the rest |
| While the root slot is written (torn) | Its checksum fails; the other slot wins |
| After | This checkpoint |

Two ideas keep it cheap:

| Idea | What it does |
|---|---|
| Shadow addresses | A page on the device is never written in place. A clean page gets a new address when it is first changed, and so do its parents up to the root |
| Leaf deltas | A leaf with a small change is not written whole. Its change goes into a shared delta page, and is applied when the leaf is loaded |

Details: [`design.md`](design.md) sections 6.3, 8, 11 and 19 to 22.

## 6. Recovery

```
 open:   superblock (or its copy) whole, no unknown feature, matches the configuration?
         tree = the valid root slot with the greater number     (its meta: L, and where replay starts)
         log  = replay from that start, following the chain of unit checksums
         for each record with LSN > L:   decode -> replay hook(lsn, payload) -> tree.apply
```

Replay uses the same `apply` as a live commit. There is one way to change
the tree.

## 7. The read path

| Call | How |
|---|---|
| `get_with(key, f)` | Descend by address, binary search in the leaf, call `f` with the value in place |
| `get_le_with(key, f)` | The same; if the leaf has nothing at or below the key, walk down the right edge of the nearest subtree to the left |
| `scan(cursor, f)` | One leaf per step. The cursor holds **the next key**, not a place in a page, so a scan survives any change of the tree |

Reads copy nothing and allocate nothing on pages in memory.

A parent names a child by **address and checksum**. There are no sibling
links and no page table. So a page can move, or leave the cache, without
touching any other page, and a lost write is caught: the old image at
that address has the wrong checksum.

## 8. Memory

```
 page cache (cache_pages frames)

   address -> frame         a map from device address to a slot
   CLOCK hand               evicts clean pages that were not used since the last round
   dirty pages              cannot leave: their only copy is in memory
   delta chains             up to delta_cap bytes, applied to a leaf when it is loaded
```

| Pressure | Answer |
|---|---|
| The cache is full | CLOCK evicts a clean page. Pages a scan brought in go first |
| `checkpoint_dirty_percent` of the cache is dirty (a quarter, as a rule) | `run` starts a checkpoint |
| Half the cache is dirty | A commit waits for a checkpoint |
| `checkpoint_log_percent` of the log ring is in use (half, as a rule) | `run` starts a checkpoint |
| The log ring is full | A commit waits for a checkpoint |

Details: [`design.md`](design.md) sections 12 and 15.

## 9. Failure model

| Event | Result |
|---|---|
| A page fails checksum, address, level or key-order checks on load | `Corrupt` for that call only |
| A torn or lost page write | Found by the checksum the parent holds |
| A torn log unit | It is not a unit: replay stops there |
| A device write fails | The store is poisoned; open it again |
| Any bytes read from the device | Never a panic |

## 10. Rules that hold in every commit

| Rule | Short form |
|---|---|
| No change spans an `.await` | Load first, then change in one step |
| Visible before durable | Apply, then log; `commit` returns when durable |
| The device owns its buffers | `Device::Buf` goes in by value and comes back |
| Zero-copy budget | Reads and device traffic copy nothing |
| No runtime dependency | No spawn, no `dyn`, no runtime types in public APIs |
| Nothing read from the device may panic | Bad bytes give `Corrupt` |
| Keep sharing possible later | No `Rc` or other thread-bound types in public signatures |

How to keep them when you change code: [`contributing.md`](contributing.md).
