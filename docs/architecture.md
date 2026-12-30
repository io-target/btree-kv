# Architecture

The shape of the engine on one page. Each part links to the section of
[`design.md`](design.md) that has the details, and [`plan.md`](plan.md)
says why each decision was made.

## Contents

- [1. The layers](#1-the-layers)
  - [1.1 Who depends on whom](#11-who-depends-on-whom)
  - [1.2 What each part does](#12-what-each-part-does)
  - [1.3 What the split forbids](#13-what-the-split-forbids)
- [2. On the device](#2-on-the-device)
  - [2.1 The layout](#21-the-layout)
  - [2.2 What each part holds](#22-what-each-part-holds)
  - [2.3 The format version](#23-the-format-version)
- [3. The one rule: no change spans an `.await`](#3-the-one-rule-no-change-spans-an-await)
  - [3.1 Two layers keep the rule](#31-two-layers-keep-the-rule)
  - [3.2 A read that needs a page](#32-a-read-that-needs-a-page)
- [4. The write path: a commit](#4-the-write-path-a-commit)
  - [4.1 The steps of a commit](#41-the-steps-of-a-commit)
  - [4.2 The rules a commit keeps](#42-the-rules-a-commit-keeps)
- [5. The checkpoint](#5-the-checkpoint)
  - [5.1 The steps of a checkpoint](#51-the-steps-of-a-checkpoint)
  - [5.2 A crash during a checkpoint](#52-a-crash-during-a-checkpoint)
  - [5.3 What keeps it cheap](#53-what-keeps-it-cheap)
- [6. Recovery](#6-recovery)
- [7. The read path](#7-the-read-path)
- [8. Memory](#8-memory)
  - [8.1 The page cache](#81-the-page-cache)
  - [8.2 The life of a page](#82-the-life-of-a-page)
  - [8.3 Pressure, and who answers](#83-pressure-and-who-answers)
- [9. Failure model](#9-failure-model)
- [10. Rules that hold in every commit](#10-rules-that-hold-in-every-commit)

## 1. The layers

### 1.1 Who depends on whom

```mermaid
graph TD
    caller["your code + your executor"] --> kv
    subgraph engine["crate btree-kv"]
        kv["kv<br/>Store: commit, checkpoint, recovery"] --> tree
        kv --> wal
        kv --> io
        tree["tree<br/>pages, cache, B+tree, checkpoint images"] --> io
        wal["wal<br/>ring of opaque records"] --> io
        subgraph io_mod["io"]
            io["Device, Clock, Slice, Event, crc32c"]
            sim["sim::SimDevice (tests)"] -.implements.-> io
            file["file::FileDevice"] -.implements.-> io
        end
        uring["uring (feature)<br/>UringDevice"] -.implements.-> io
    end
    alloc["tests/budget.rs<br/>counting allocator"] -.tests.-> kv
```

The engine is one crate, `btree-kv`, with one module per layer. A solid
arrow is a `use` from one module to another. There is none between `tree`
and `wal`: `tests/layers.rs` fails if a layer names one
above it.

A caller sees the store's types at the crate root (`btree_kv::Store`,
`Config`, `Error`, `WriteBatch`, `ScanCursor`, `Stats`, `Lsn`), and the
modules `io`, `sim` and `uring`. `tree` and `wal` are private.

### 1.2 What each part does

| Module or file | Job | Lines | `unsafe` |
|---|---|---|---|
| `io` | The `Device` and `Clock` traits, `Slice`, `Event`, CRC-32C, simulated and file devices | 1,200 | none |
| `wal` | A ring of checksummed units of opaque records, group commit, replay | 750 | none |
| `tree` | Slotted pages, page cache, tree operations, leaf deltas, checkpoint images | 7,700 | none |
| `kv` | The store: joins tree and log | 1,450 | none |
| `uring` (feature) | A device on io_uring | 1,100 | only here |
| `tests/budget.rs` | A counting global allocator for the zero-copy tests | 140 | needed |

Without the feature `uring`, `lib.rs` forbids `unsafe` in the whole
crate. With it, the lints in `Cargo.toml` deny it everywhere but in
`uring`.

### 1.3 What the split forbids

**The layering is the main design constraint.**

- `tree` does not know that `wal` exists, and the other way round.
- Only `kv` knows the order in which the tree and the log are written.
- Nothing knows a runtime. The engine is generic over `Device` and
  `Clock`, with no `dyn Device` and no `dyn Clock`.

## 2. On the device

### 2.1 The layout

```
 one device, in blocks:

 | superblock, copy | log ring ................... | tree area ................................ |
   blocks 0 and 1     a Slice (log_blocks)           a Slice (the rest)

 the tree area, in pages:

 | slot A | slot B | tree, delta, directory, bitmap and change list pages, in any order | copy of A | copy of B |
   page 0   page 1                                                                        the last two pages
```

### 2.2 What each part holds

| Part | Holds | Written |
|---|---|---|
| Superblock | Magic, version, feature bits, block and page size, store id, where the log and the tree start, checksum. Block 1 is a copy | Once, at `create` |
| Log ring | Units: header + records + padding to a whole block | At every commit group |
| Root slot A / B | Checkpoint number, root page, height, bitmap head, change list head, delta directory, caller meta | Last step of a checkpoint; number `n` goes to slot `n & 1` and to its copy |
| Tree page | Slotted leaf or interior page; 8 KiB by default | At a checkpoint, to a new address |
| Delta page | Small changes of many leaves, packed | At a checkpoint |
| Bitmap pages | One bit per page: in use or free | Whole at the first checkpoint, and when the change lists would grow longer than the bitmap |
| Change list pages | The bits of the bitmap that a checkpoint changed, as runs of pages | At a checkpoint |

A `Slice` makes a block range look like a device of its own. So the log
and the tree could also live on two drives.

### 2.3 The format version

This is format 3: superblock version 3, root slot version 3, tree page
version 2 with a header of 32 bytes.

Formats, byte by byte: [`disk-format.md`](disk-format.md). How they came
to be: [`design.md`](design.md) sections 2 (page), 8.1 (slots, bitmap),
9 (log unit), 19 (delta page) and 36 (format 2). Format 3 added the copies
of the root slots (8.1).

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

### 3.1 Two layers keep the rule

The code is built around it. `tree` has two layers:

| Layer | File | May it await? | Its job |
|---|---|---|---|
| `Core` | `core.rs` | No | Every step on the pages in memory. A step finishes, or returns a `Want` (a page it needs) having changed nothing |
| `Tree` | `tree.rs` | Yes | Run a step; on a `Want`, read the page, `install` it, run the step again |

### 3.2 A read that needs a page

```mermaid
sequenceDiagram
    participant C as caller
    participant T as Tree (async)
    participant K as Core (RefCell, no await)
    participant D as Device
    C->>T: get_with(key, f).await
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

### 4.1 The steps of a commit

```mermaid
sequenceDiagram
    participant C as caller
    participant S as Store (kv)
    participant T as Tree
    participant W as Wal
    participant D as Device
    C->>S: commit(batch).await
    loop until the batch is applied
    Note over S: half the cache dirty?<br/>checkpoint().await, then again
    S->>T: apply_if(ops, gate)
    T->>D: read the pages the batch needs (await)
    rect rgb(230, 240, 255)
    Note over S,W: one step, no await
    S->>W: the gate: room for the record?
    Note over S,W: no room: nothing changed.<br/>checkpoint().await, then again
    T->>T: apply: change pages in memory
    S->>W: append(batch bytes) -> LSN
    Note over S: at_apply(lsn)
    end
    end
    Note over T: the batch is VISIBLE to every task
    S->>W: durable(lsn).await
    W->>D: one unit for all waiting records, then sync
    Note over D: the batch is DURABLE
    S-->>C: Ok(lsn)
```

`commit` is `Store::commit_with` in `src/kv.rs`. The gate
is asked at the start of every try, so the first time before any page
is loaded, and the last time in the very step that applies. A
batch that the log can never hold fails with `LogFull` or
`BatchTooLarge`. One of 4 GiB or more is refused before anything else:
its lengths, four bytes each, may be cut.

### 4.2 The rules a commit keeps

| Rule | How it is kept |
|---|---|
| Apply order = LSN order = log order = replay order | The batch is appended in the same step that applied it |
| A refused batch changes nothing | Sizes, pages and log room are checked before the first byte changes |
| A commit that returned is durable | It returns only after `wal.durable(lsn)` |
| A caller can act in the same step | `commit_with(batch, at_apply)`: `at_apply(lsn)` runs right after the append |
| Group commit | Records appended while a unit is being written go out together in the next unit |
| Copies of a written key or value | Three: into the batch, into its page, into the log unit buffer |

Details: [`design.md`](design.md) sections 5, 9.3 and 10.

## 5. The checkpoint

A checkpoint makes the tree in memory the durable one and lets the log
forget. It runs beside commits; only the **freeze** is a step that
others wait for. A usual freeze took 8 to 9 ms in the benchmark and the
longest 20 ms ([`design.md`](design.md) 34.3). On the NVMe drive the
longest was 21 to 28 ms with the 64 MiB log and up to 83 ms with a 1 GiB
log (38.1): it grows with the number of dirty leaves.

### 5.1 The steps of a checkpoint

```mermaid
sequenceDiagram
    participant S as Store (kv)
    participant T as Tree
    participant W as Wal
    participant D as Device
    Note over S: one checkpoint at a time:<br/>a second caller waits for this one
    S->>T: checkpoint_begin_with(hook, at_freeze)
    Note over T: draft: build delta entries ahead,<br/>256 leaves a step, commits run between
    rect rgb(230, 240, 255)
    Note over S,T: the FREEZE: one step, no await
    Note over T: give up dead subtrees, fold old chains<br/>ask the hook, apply its batch<br/>settle each dirty leaf: a delta entry, or whole<br/>clean nearly empty delta pages, plan the new ones<br/>take the changed words of the bitmap
    T->>S: at_freeze(): L = wal.last_lsn()
    end
    Note over S,T: commits go on. A page the checkpoint still needs<br/>is copied aside before it is changed (copy-before-write)
    T->>D: tree pages to new addresses, up to 32 writes in flight
    T->>D: delta pages, then their directory
    T->>D: the change list of the bitmap, or the whole bitmap
    T->>D: sync
    S->>W: durable(L).await
    Note over S,W: the checkpoint must never be ahead of the log
    S->>T: checkpoint_end(meta = L and where replay starts)
    T->>D: root slot A or B and its copy, then sync
    Note over D: the COMMIT POINT of the checkpoint
    Note over T: free the pages the old checkpoint used
    S->>W: release(start): the log forgets up to L
```

A child is sealed before its parent, because the parent holds the
child's checksum. The writes themselves end in any order: nothing names
the new pages until the root slot is written.

### 5.2 A crash during a checkpoint

| If a crash happens | After restart |
|---|---|
| Before the root slot is written | The previous checkpoint is whole; the log replays the rest |
| While the root slot and its copy are written | If one is whole: this checkpoint. If both are torn, their checksums fail; the other slot wins |
| After | This checkpoint |

### 5.3 What keeps it cheap

Two ideas keep it cheap:

| Idea | What it does |
|---|---|
| Shadow addresses | A page on the device is never written in place. A clean page gets a new address when it is first changed, and so do its parents up to the root |
| Leaf deltas | A leaf with a small change is not written whole. Its change goes into a shared delta page, and is applied when the leaf is loaded |

Details: [`design.md`](design.md) sections 6.3, 8, 11, 19 to 22, 29 and
34.

## 6. Recovery

```mermaid
flowchart TD
    open["Store::open(dev, cfg, replay)<br/>quiesces and syncs the device first"] --> sb{"superblock in block 0,<br/>or its copy in block 1:<br/>whole, version 3,<br/>no unknown feature bit?"}
    sb -- no --> nas([NotAStore])
    sb -- yes --> same{"id, page size and log_blocks as in cfg,<br/>block size as the device has it?"}
    same -- no --> nas
    same -- yes --> slot["Tree::open: the valid root slot, or copy,<br/>with the greater number"]
    slot -- "two valid slots, not of<br/>checkpoints in a row" --> corrupt([Corrupt])
    slot --> meta["its meta: L, and the position<br/>where replay starts"]
    meta --> gap{"replay starts after L + 1?"}
    gap -- yes --> corrupt
    gap -- no --> log["Wal::open: read units from that position,<br/>following the chain of unit checksums,<br/>until a block is not the next unit"]
    log --> ahead{"the log ends before L, or a page of the other<br/>root slot is not valid and the ring has a later unit?"}
    ahead -- yes --> corrupt
    ahead -- no --> rec{"a record<br/>with LSN > L?"}
    rec -- yes --> redo["decode -> replay(lsn, payload)<br/>-> tree.apply"]
    redo --> rec
    rec -- no more --> repair["Tree::repair_slot: if only one page of a pair<br/>holds its root slot, write it to the other one, sync"]
    repair --> clear["Wal::clear_left_out: if the log ended at a unit<br/>that the ring had no room for, clear it, sync"]
    clear --> ready([the store, as it was at the last durable commit])
```

Replay uses the same `apply` as a live commit. There is one way to change
the tree.

The sync comes before the first read. If only the process died, open can
read a write that no sync covered; a power loss later must not take it away.

Before the sync, open waits in `Device::quiesce` until the device has ended
the requests of calls that were dropped, as a `commit` under a timeout.
Such a write must not land later, on a commit of this store.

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

### 8.1 The page cache

```
 page cache (cache_pages frames)

   address -> frame         a map from device address to a slot
   CLOCK hand               evicts clean pages that were not used since the last round
   dirty pages              cannot leave: their only copy is in memory
   delta chains             up to delta_cap bytes, applied to a leaf when it is loaded
```

### 8.2 The life of a page

The life of one page in the cache:

```mermaid
stateDiagram-v2
    [*] --> Clean: install - read, checked against its parent, delta chain applied
    Clean --> Dirty: touch - first change, new address, old one retired
    Dirty --> Clean: freeze, small change of a leaf - a delta entry, back to its old address
    Dirty --> Frozen: freeze - to be written whole
    Frozen --> Writing: the checkpoint takes the buffer
    Writing --> Clean: written
    Frozen --> Dirty: changed again - a copy is set aside for the checkpoint
    Clean --> [*]: evicted by CLOCK
```

Only a clean page can be evicted. A page that was just read is kept for
a while, so a batch cannot lose a page it loaded a moment ago.

### 8.3 Pressure, and who answers

| Pressure | Who acts | Answer |
|---|---|---|
| The cache is full | A read | CLOCK evicts a clean page. Pages a scan brought in go first |
| `checkpoint_dirty_percent` of the cache is dirty (25, as a rule) | `run`, every 10 ms | Starts a checkpoint |
| `checkpoint_log_percent` of the log ring is in use (50, as a rule) | `run` | Starts a checkpoint |
| `checkpoint_interval` has passed | `run` | Starts a checkpoint |
| Half the cache is dirty | `commit` | Makes a checkpoint, or waits for the one that runs |
| The log ring has no room for the record | `commit` | The same; it fails with `LogFull` only when a checkpoint could release nothing |
| A batch misses more than half of `cache_pages` pages | `commit` | `BatchTooLarge`; nothing changed |

`run` starts a checkpoint only when something was committed since the
last one.

Details: [`design.md`](design.md) sections 12, 15 and 38.

## 9. Failure model

| Event | Result |
|---|---|
| A page fails checksum, address, level or key-order checks on load | `Corrupt` for that call only |
| A torn or lost page write | Found by the checksum the parent holds |
| One page of a root slot is damaged or cannot be read | Its copy is used; nothing is lost. `open` writes the page again |
| The newest root slot and its copy are damaged | The other one is used if the log from its start is whole; else `Corrupt` |
| Both root slots are valid, but their numbers do not differ by 1 | `Corrupt`, unless a page of the older one is damaged |
| A torn log unit | It is not a unit: replay stops there |
| A bad read of a log unit at open | It is read again. If the unit is there the second time, or its header differs: `Corrupt`, and nothing is written |
| A device write fails | The store is poisoned; open it again |
| A call is dropped while it writes the log, such as a `commit` with a timeout, or a checkpoint that started is dropped | The store is poisoned; open it again |
| Any bytes read from the device | Never a panic |

## 10. Rules that hold in every commit

| Rule | Short form |
|---|---|
| No change spans an `.await` | Load first, then change in one step |
| Visible before durable | Apply, then log; `commit` returns when durable |
| The device owns its buffers | `Device::Buf` goes in by value and comes back |
| Zero-copy budget | Reads and device traffic copy nothing |
| No runtime dependency | No spawn, no `dyn Device` or `dyn Clock`, no runtime types in public APIs |
| Nothing read from the device may panic | Bad bytes give `Corrupt` |
| Keep sharing possible later | No public function takes or returns an `Rc` or another thread-bound type |

How to keep them when you change code: [`contributing.md`](contributing.md).
