# Design

This file describes what is built. It grows with each commit.
[`plan.md`](plan.md) describes what is planned and why.

## Contents

- [1. `io`: the device and the clock](#1-io-the-device-and-the-clock)
  - [1.1 The traits](#11-the-traits)
  - [1.2 `Slice`: one device, several regions](#12-slice-one-device-several-regions)
  - [1.3 The simulated device](#13-the-simulated-device)
- [2. `tree`: the page](#2-tree-the-page)
- [3. `tree`: the tree in memory](#3-tree-the-tree-in-memory)
- [4. Ordered reads: scan and predecessor](#4-ordered-reads-scan-and-predecessor)
  - [4.1 Scan](#41-scan)
  - [4.2 Predecessor](#42-predecessor)
- [5. Batches: all or nothing](#5-batches-all-or-nothing)
- [6. The tree on a device](#6-the-tree-on-a-device)
  - [6.1 Two layers: a core that never waits, and an async tree](#61-two-layers-a-core-that-never-waits-and-an-async-tree)
  - [6.2 Loading a page](#62-loading-a-page)
  - [6.3 Shadow addresses](#63-shadow-addresses)
  - [6.4 A plain file as a device](#64-a-plain-file-as-a-device)
- [7. Many calls in flight](#7-many-calls-in-flight)
- [8. Checkpoints](#8-checkpoints)
  - [8.1 What is on the device](#81-what-is-on-the-device)
  - [8.2 The order of a checkpoint](#82-the-order-of-a-checkpoint)
  - [8.3 When a page may be used again](#83-when-a-page-may-be-used-again)
  - [8.4 Failure](#84-failure)
  - [8.5 Tests](#85-tests)
- [9. `wal`: the log](#9-wal-the-log)
  - [9.1 The API](#91-the-api)
  - [9.2 Rules](#92-rules)
  - [9.3 Group commit](#93-group-commit)
  - [9.4 Copies](#94-copies)
  - [9.5 The room rule](#95-the-room-rule)
  - [9.6 Tests](#96-tests)
- [10. `kv`: the store](#10-kv-the-store)
  - [10.1 Commit](#101-commit)
  - [10.2 Visible before durable](#102-visible-before-durable)
  - [10.3 Checkpoint](#103-checkpoint)
  - [10.4 Recovery](#104-recovery)
  - [10.5 Tests](#105-tests)
- [11. Checkpoints beside changes](#11-checkpoints-beside-changes)
  - [11.1 Copy-before-write](#111-copy-before-write)
  - [11.2 Space](#112-space)
  - [11.3 What still waits](#113-what-still-waits)
  - [11.4 The store](#114-the-store)
  - [11.5 Tests](#115-tests)
- [12. A bounded cache](#12-a-bounded-cache)
  - [12.1 Eviction: CLOCK](#121-eviction-clock)
  - [12.2 Limits that follow](#122-limits-that-follow)
  - [12.3 Tests](#123-tests)
- [13. Range delete](#13-range-delete)
  - [13.1 Only the two edges are used](#131-only-the-two-edges-are-used)
  - [13.2 Giving the pages back: the dead list](#132-giving-the-pages-back-the-dead-list)
  - [13.3 Range deletes in a batch](#133-range-deletes-in-a-batch)
- [14. Merging thin leaves](#14-merging-thin-leaves)
- [15. Background work, triggers and back-pressure](#15-background-work-triggers-and-back-pressure)
  - [15.1 `run`: the store's background task](#151-run-the-stores-background-task)
  - [15.2 Back-pressure: a commit waits, it does not fail](#152-back-pressure-a-commit-waits-it-does-not-fail)
  - [15.3 One checkpoint at a time](#153-one-checkpoint-at-a-time)
  - [15.4 Group commit](#154-group-commit)
  - [15.5 Tests](#155-tests)
- [16. The allocation budget, counted](#16-the-allocation-budget-counted)
- [17. `uring`: a device on io_uring](#17-uring-a-device-on-io_uring)
- [18. Write cost, measured](#18-write-cost-measured)
- [19. Leaf deltas: the formats (17a)](#19-leaf-deltas-the-formats-17a)
- [20. Leaf deltas: settling at the freeze (17b)](#20-leaf-deltas-settling-at-the-freeze-17b)
  - [20.1 In memory](#201-in-memory)
  - [20.2 The freeze settles](#202-the-freeze-settles)
  - [20.3 The rest of the life](#203-the-rest-of-the-life)
  - [20.4 Tests and first numbers](#204-tests-and-first-numbers)
- [21. Leaf deltas: cleaning and folding (17c)](#21-leaf-deltas-cleaning-and-folding-17c)
  - [21.1 Cleaning delta pages](#211-cleaning-delta-pages)
  - [21.2 Folding old chains](#212-folding-old-chains)
  - [21.3 A bug this work found: a page that arrives too late](#213-a-bug-this-work-found-a-page-that-arrives-too-late)
  - [21.4 Tests](#214-tests)
- [22. Leaf deltas: the cap as a setting, and what it buys (17d)](#22-leaf-deltas-the-cap-as-a-setting-and-what-it-buys-17d)
  - [22.1 The benchmark with three caps](#221-the-benchmark-with-three-caps)
  - [22.2 The cost of the freeze step](#222-the-cost-of-the-freeze-step)
  - [22.3 Making the freeze shorter (17e)](#223-making-the-freeze-shorter-17e)
  - [22.4 Tests](#224-tests)
- [23. The checkpoint hook: caller state in the tree (18)](#23-the-checkpoint-hook-caller-state-in-the-tree-18)
  - [23.1 Why the hook belongs to the store, not to one call](#231-why-the-hook-belongs-to-the-store-not-to-one-call)
  - [23.2 Why `at_apply`](#232-why-at_apply)
  - [23.3 The hook can be asked again](#233-the-hook-can-be-asked-again)
  - [23.4 Tests](#234-tests)
- [24. Key prefixes in leaves (19a)](#24-key-prefixes-in-leaves-19a)
  - [24.1 The rules](#241-the-rules)
  - [24.2 A key outside the prefix](#242-a-key-outside-the-prefix)
  - [24.3 Reading keys](#243-reading-keys)
  - [24.4 Tests and numbers](#244-tests-and-numbers)
- [25. Direct I/O in `uring` (20a)](#25-direct-io-in-uring-20a)
- [26. Buffers to and from `bytes` (21)](#26-buffers-to-and-from-bytes-21)
- [27. The benchmark on a real device (22)](#27-the-benchmark-on-a-real-device-22)
- [28. A registered arena in `uring` (20b)](#28-a-registered-arena-in-uring-20b)
- [29. A checkpoint writes many pages at once](#29-a-checkpoint-writes-many-pages-at-once)
- [30. First numbers from a disk](#30-first-numbers-from-a-disk)
  - [30.1 What the first runs found](#301-what-the-first-runs-found)
  - [30.2 System time, and the registered arena](#302-system-time-and-the-registered-arena)
  - [30.3 The same disk set to write-through](#303-the-same-disk-set-to-write-through)
- [31. A profile on a real NVMe drive, and ceph-rust next to it](#31-a-profile-on-a-real-nvme-drive-and-ceph-rust-next-to-it)
  - [31.1 The first run: the CPU is the limit, not the drive](#311-the-first-run-the-cpu-is-the-limit-not-the-drive)
  - [31.2 Where the CPU goes now](#312-where-the-cpu-goes-now)
  - [31.3 ceph-rust on the same drive](#313-ceph-rust-on-the-same-drive)
  - [31.4 The same operations on both engines](#314-the-same-operations-on-both-engines)
- [32. Closing two gaps to ceph-rust](#32-closing-two-gaps-to-ceph-rust)
  - [32.1 Keys in rising order leave full leaves](#321-keys-in-rising-order-leave-full-leaves)
  - [32.2 A value of the same length is written in place](#322-a-value-of-the-same-length-is-written-in-place)
  - [32.3 The longest chains are folded before the cap is full](#323-the-longest-chains-are-folded-before-the-cap-is-full)
  - [32.4 Numbers](#324-numbers)
  - [32.5 Replaying a delta onto a full leaf](#325-replaying-a-delta-onto-a-full-leaf)
  - [32.6 The create run, profiled alone](#326-the-create-run-profiled-alone)
  - [32.7 Where the comparison stands](#327-where-the-comparison-stands)
  - [32.8 The same settings on both sides](#328-the-same-settings-on-both-sides)
  - [32.9 A faster compare in the search of a page](#329-a-faster-compare-in-the-search-of-a-page)
  - [32.10 Where the comparison stands now](#3210-where-the-comparison-stands-now)
- [33. `Tree::check` on a tree that is on the device](#33-treecheck-on-a-tree-that-is-on-the-device)
- [34. The freeze step, again (17f)](#34-the-freeze-step-again-17f)
  - [34.1 Cleaning looks only at the chains it needs](#341-cleaning-looks-only-at-the-chains-it-needs)
  - [34.2 Delta pages are planned in the freeze and filled later](#342-delta-pages-are-planned-in-the-freeze-and-filled-later)
  - [34.3 Where the freeze is now](#343-where-the-freeze-is-now)
- [35. Five changes from a profile on NVMe](#35-five-changes-from-a-profile-on-nvme)
  - [35.1 The way of the prepare phase is used again](#351-the-way-of-the-prepare-phase-is-used-again)
  - [35.2 One call to the kernel for the requests of a round](#352-one-call-to-the-kernel-for-the-requests-of-a-round)
  - [35.3 A queue that was kept, and was worse](#353-a-queue-that-was-kept-and-was-worse)
  - [35.4 Numbers](#354-numbers)
  - [35.5 The page size and the delta cap, measured](#355-the-page-size-and-the-delta-cap-measured)
- [36. Format 2](#36-format-2)
  - [36.1 The bitmap is written as change lists](#361-the-bitmap-is-written-as-change-lists)
  - [36.2 Root slot, version 3](#362-root-slot-version-3)
  - [36.3 Superblock, version 2](#363-superblock-version-2)
  - [36.4 Numbers](#364-numbers)
  - [36.5 The words that changed are kept](#365-the-words-that-changed-are-kept)
- [37. The page module, written again](#37-the-page-module-written-again)
  - [37.1 The search leaves out what the keys of an interior page share](#371-the-search-leaves-out-what-the-keys-of-an-interior-page-share)
  - [37.2 Remove gives the bytes of the lowest entry back](#372-remove-gives-the-bytes-of-the-lowest-entry-back)
  - [37.3 Numbers](#373-numbers)
- [38. The shares that start a checkpoint are settings](#38-the-shares-that-start-a-checkpoint-are-settings)
  - [38.1 What the two shares do](#381-what-the-two-shares-do)
  - [38.2 The usual values](#382-the-usual-values)
- [39. One crate, and what it makes public](#39-one-crate-and-what-it-makes-public)
  - [39.1 The paths](#391-the-paths)
  - [39.2 One error type](#392-one-error-type)
  - [39.3 Room to grow](#393-room-to-grow)
- [40. Two errors at open](#40-two-errors-at-open)
  - [40.1 A store formatted again with the same id](#401-a-store-formatted-again-with-the-same-id)
  - [40.2 A log that a smaller cache cannot replay](#402-a-log-that-a-smaller-cache-cannot-replay)
- [41. What goes to crates.io](#41-what-goes-to-cratesio)
- [42. Verus: the proofs of `Geometry`](#42-verus-the-proofs-of-geometry)
  - [42.1 `Config::check`](#421-configcheck)
  - [42.2 `Layout::of`](#422-layoutof)
  - [42.3 The root slot and the bitmap pages](#423-the-root-slot-and-the-bitmap-pages)
  - [42.4 The decisions of `Store`](#424-the-decisions-of-store)
- [43. Verus: the batch, proved whole](#43-verus-the-batch-proved-whole)
- [44. Verus: a proof of the room rule of the log](#44-verus-a-proof-of-the-room-rule-of-the-log)
- [45. Verus: a proof of the unit check of the log](#45-verus-a-proof-of-the-unit-check-of-the-log)
- [46. TLA+: a model of commit, checkpoint, crash and replay](#46-tla-a-model-of-commit-checkpoint-crash-and-replay)
- [47. Verus: a proof of the delta page decoders](#47-verus-a-proof-of-the-delta-page-decoders)
- [48. Verus: what is written is read back](#48-verus-what-is-written-is-read-back)
- [49. Verus: a proof of `validate`](#49-verus-a-proof-of-validate)
- [50. Verus: a proof of the read accessors of a page](#50-verus-a-proof-of-the-read-accessors-of-a-page)
- [51. Verus: a page as a map, kept by `rebuild` and `clear`](#51-verus-a-page-as-a-map-kept-by-rebuild-and-clear)
- [52. Verus: one entry more, by `insert_leaf` and `insert_child`](#52-verus-one-entry-more-by-insert_leaf-and-insert_child)
- [53. Verus: `remove` and `set_value` keep a page valid](#53-verus-remove-and-set_value-keep-a-page-valid)
- [54. Verus: one page becomes two, by `split`](#54-verus-one-page-becomes-two-by-split)
- [55. Verus: a list of changes applied to a leaf, by `delta::apply`](#55-verus-a-list-of-changes-applied-to-a-leaf-by-deltaapply)
- [56. TLA+: a model of the log ring](#56-tla-a-model-of-the-log-ring)
- [57. Verus: the bitmap, proved whole](#57-verus-the-bitmap-proved-whole)
- [58. Verus: the type that holds the tree's steps](#58-verus-the-type-that-holds-the-trees-steps)
- [59. Verus: a page that arrives from the device](#59-verus-a-page-that-arrives-from-the-device)
- [60. Verus: what moved into proved functions, and what stays](#60-verus-what-moved-into-proved-functions-and-what-stays)
- [61. Verus: the hasher of the maps by address, proved whole](#61-verus-the-hasher-of-the-maps-by-address-proved-whole)
- [62. Verus: the writers of a delta page](#62-verus-the-writers-of-a-delta-page)
- [63. Verus: the invariant of the page cache](#63-verus-the-invariant-of-the-page-cache)
- [64. Verus: a page enters the cache only after it was checked](#64-verus-a-page-enters-the-cache-only-after-it-was-checked)

## 1. `io`: the device and the clock

The engine never opens a file or a drive. It is given a `Device` and a
`Clock`, and the caller decides what stands behind them.

```
 engine code                io                          behind the trait
 -----------                --                          ----------------
 read_at / write_at  --->   trait Device   <--- impl    SimDevice (tests)
 sync                                                   FileDevice      (section 6.4)
                                                        UringDevice     (section 17)
 now / sleep         --->   trait Clock    <--- impl    SimClock (tests)
```

### 1.1 The traits

| Item | Meaning |
|---|---|
| `Device::Buf` | The device's own buffer type. A backend that must use its own memory can: registered or DMA memory |
| `geometry()` | Block size, number of blocks, largest transfer in blocks |
| `alloc(len)` | A zeroed buffer of `len` bytes |
| `alloc_for_read(len)` | A buffer whose content is not defined: a read fills all of it (section 35) |
| `read_at(block, buf)`, `write_at(block, buf)` | The buffer goes in by value and comes back with the result |
| `sync()` | Returns when every completed write is on stable media |
| `quiesce()` | Returns when every request that was started before it has ended, also the request of a call that was dropped. Optional: the default returns at once, which is right for a device that ends a request inside its call or throws a dropped one away. A device that wraps another one must pass it on |
| `Device::view`, `IoBuf::into_shared` | Only with the feature `bytes`: section 26 |
| `Clock::now()` | Time since a fixed origin, as a `Duration`. It never goes back |
| `Clock::sleep(d)` | Returns once `d` has passed |

Rules:

- Offsets and lengths are whole blocks. `Geometry::check` is the one
  place that decides whether a transfer is allowed.
- Every method takes `&self`, so many calls can be in flight.
- The futures need not be `Send`. Nothing in `io` spawns a task.
- `&D` and `Rc<D>` are devices too, so a device can be shared.

### 1.2 `Slice`: one device, several regions

```
 device blocks:   0 ........ 7 | 8 ............................ 63
                  Slice(0, 8)    Slice(8, 56)
                  log            pages
                  sees 0..8      sees 0..56
```

A `Slice` is a range of a device that looks like a device of its own. It
starts at block 0 and refuses any transfer that would leave its range.

### 1.3 The simulated device

`sim::SimDevice` keeps its blocks in memory. It models a write-through
drive: a write that returned `Ok` is durable, and `sync` has nothing to
do.

| Feature | What it does | Used to test |
|---|---|---|
| Every read and write is pending once | Other tasks get a turn before the call completes. `sync` completes at once | Operations in flight |
| `delay_up_to(n)` | A read or write stays pending for 1 to n polls, by the seed | Calls that complete out of order |
| `crash_at_write(n)` | The n-th write is torn and fails; the device is dead from then on | Crash safety |
| `lose_write(n)` | The n-th write reports success and stores nothing | Lost-write detection |
| `flip_byte(block, offset)` | Changes one byte on the media | Checksum checks |
| `restart()` | A working device with the bytes the old one holds | Recovery |
| `stats()` | Counts of reads, writes, syncs and bytes | Write-cost tests |

**How a write is torn.** A block is written whole or not at all. The
blocks of one write may land in any order, so any subset of them can
survive a crash. Each block lands with probability one half, decided by
the device's seed. The same seed tears the same way.

`sim::SimClock` moves only when a test calls `advance`. With auto-advance
on, a sleep jumps time to its own end.

`sim::block_on` runs one future on the calling thread and panics if it
never completes. `sim::Executor` runs several tasks in a seeded order
(section 7).

## 2. `tree`: the page

A page is one block-aligned image. The bytes in memory are the bytes on
the device. The default size is 8 KiB; 4 to 32 KiB is allowed.

```
 0     4       6     7      8       9            10       12     14      16    24     32
 +-----+-------+-----+------+-------+------------+--------+------+-------+-----+------+
 | crc | magic | ver | kind | level | prefix_len | nslots | heap | holes | lsn | addr |
 +-----+-------+-----+------+-------+------------+--------+------+-------+-----+------+
   u32   u16     u8    u8     u8      u8           u16      u16    u16     u64   u64

 32          32 + prefix_len                               `heap`              page end
 +-----------+----------------------+ ... free gap ... +------------------------------+
 | prefix    | slots[nslots] u16 -> |                  | <- heap: entries, grows down |
 +-----------+----------------------+                  +------------------------------+

 leaf entry:      klen u16 | vlen u16 | key | value
 interior entry:  klen u16 | key | child addr u64 | child crc u32
```

| Point | Rule |
|---|---|
| Order | Slots are sorted by key. Search is a binary search over the slots |
| Interior entry `i` | Leads to the child that holds every key from its own key up to the key of entry `i + 1`. Entry 0 also takes every smaller key |
| Child reference | The child's address and the checksum its image must have |
| Limits | Key up to 1/8 of a page. Key plus value up to a quarter page minus 32 bytes, so an insert always fits after one split |
| Free space | A removed entry leaves a hole (`holes`), unless it was the lowest of the heap: then its bytes go back to the gap. An insert that needs the holes first moves the entries together |
| Split | As a rule the upper half, by bytes, moves to an empty page. A key that continues a run of rising keys splits at its own place, so one side may be empty (section 32.1) |
| Seal | Before a page is written: stamp its address and LSN, then set the checksum over bytes 4 to the end |
| Prefix | Since page version 2 a leaf stores the first bytes that all its keys share once, between the header and the slots. See section 24 |

**Checks on load.** `page::validate` runs on every page read from a
device. It checks the checksum, magic, version, own address, that kind
and level agree, that slots and entries lie inside the page, that no two
entries share a byte, that the heap is exactly its entries and its
holes, that keys are in strict order, and that an interior page is not
empty. The two rules about the heap keep the count of free space true:
an insert trusts it when it moves the entries together. After it
returns `Ok`, no accessor can panic on that page. A fuzz test damages
pages at random, fixes the checksum, and reads every page that still
passes.

The checksum is CRC-32C. `io` takes it from the `crc32c` crate, which
uses the CRC instructions of the CPU (section 31.1).

## 3. `tree`: the tree in memory

```
 Tree
 |- root: address of the root page, height
 |- map:    page address -> frame        pages that are in memory
 |- frames: the page images
 `- path:   the interior pages of the latest descent, root first

            root (interior, level 2)
            | "" -> 7 | "k" -> 9 |
               /            \
        page 7 (level 1)   page 9 (level 1)
        | "" -> 3 | "d" -> 4 |   ...
          /          \
     leaf 3         leaf 4
```

- **Pages are linked by address.** A parent holds the address of a child,
  never a pointer. A descent looks each address up in `map`. A page that
  is not in memory is reported as a `Want`, and the call changes nothing.
- **No sibling links.** A page can move without touching its neighbours.

| Operation | How |
|---|---|
| `get_with(key, f)` | Descend to the leaf, binary search, call `f` with the value in place. `get` returns a copy |
| `put` | Descend and remember the path. Replace or insert in the leaf. If it does not fit: split the leaf, insert, and add the new page to the parent, which may split too. A split root gets a new root above it |
| `del` | Remove the entry. If the leaf is now empty it is unlinked afterwards, in `finish` |
| `finish` | Unlink empty leaves from their parents, and parents that become empty. A root with one child in memory is dropped. A tree with no keys is one empty leaf. It also tries to merge thin leaves (section 14) |

Why unlinking waits for `finish`: removing a page changes where keys are
routed. Doing it after the change, not inside it, means the way to a key
does not move while a change is applied. This matters once a batch
applies several operations in one step.

A root with one child is dropped only if the child is in memory and is
the page that the root names. A damaged entry can name a page that is
given up, or one of the bitmap, which a checkpoint may give up: with
that as the root, the tree could not be opened again. A good child that is not in memory
is not read for this: the root stays until the next unlink or merge.

`Tree::check` walks the whole tree: levels count down to the leaves, keys
are in order across the tree and inside the range their parent gives
them, only the root may be an empty leaf, and every page in memory is
reached exactly once. The range of a child has two ends: from its key in
the parent up to the key of the next child. The upper end matters as
much as the lower one: a key above it sits in the wrong child, where no
lookup goes, though the keys of the tree are still in order. The keys of
an interior page must rise too. The model test runs random puts and deletes against
a `BTreeMap` in phases that grow and shrink the tree, and calls `check`
after each phase.

## 4. Ordered reads: scan and predecessor

### 4.1 Scan

A scan is driven by a `Cursor`. The cursor holds **the next key to
deliver**, not a place in a page.

```
 one step of a scan = one leaf

 descend with cursor.next             remember the nearest separator to the
        |                             right on the way down: it is the lowest
        v                             key of the next leaf (the "fence")
   [ leaf ]  deliver entries >= next, until the end of the range or a break
        |
        +-- leaf done:  cursor.next = fence      (no fence: the scan is done)
        +-- break:      cursor.next = last key + one zero byte
```

| Property | Why it holds |
|---|---|
| A scan can stop and go on later | The cursor is a key; going on is a normal descent |
| It stays correct when the tree changes between steps | It continues from that key in the tree as it is then. There are no snapshots: it may or may not see a change made behind or ahead of it |
| No sibling links are needed | The fence comes from the parents on the way down |
| Zero copy | The callback gets slices that lie in the page |

### 4.2 Predecessor

`get_le_with(key, f)` finds the greatest entry at or below `key`. The
descent notes the nearest subtree to the left. If the leaf has no entry
at or below the key, the answer is the last key of that subtree, found by
walking down its right edge.

## 5. Batches: all or nothing

A `Batch` is a list of puts, deletes and range deletes (section 13). It
is encoded once, while the caller adds operations, in the form a log
will store:

```
 payload_len u32 | payload | op | op | ...

 put:    1 | klen u32 | vlen u32 | key | value
 del:    2 | klen u32 | key
 range:  3 | start len u32 | end len u32 | start | end        (end is excluded)
```

The payload is opaque bytes of the caller. `decode` reads the same bytes
back without a copy, and refuses damaged bytes without a panic.

`Tree::apply` has two phases:

| Phase | What it does | Can it fail? |
|---|---|---|
| Prepare | Check every operation (sizes), and that the pages on the way to every key are in memory | Yes, and then nothing has changed |
| Apply | Make all the changes in order, then `finish` | No |

**Why preparing the paths is enough.** While a batch is applied, the tree
changes shape only by splitting pages that are in memory into pages that
are in memory. Nothing is unlinked before the last operation is done. So
a key is never routed to a page that was not prepared, and the apply
phase never meets a missing page.

## 6. The tree on a device

### 6.1 Two layers: a core that never waits, and an async tree

```
 caller
   |  tree.get(key).await
   v
 Tree   (tree.rs, async)          loop {
   |                                 step = core.find(key)
   |  run a step                     done?          -> return
   v                                 wants a page?  -> read it, core.install(page)
 Core   (core.rs, no await)       }
        works on pages in memory;
        a step that wants a page has changed nothing
```

| Layer | May it await? | Its job |
|---|---|---|
| `Core` | No | Every step of the tree on the pages in memory. A step either finishes or returns a `Want` |
| `Tree` | Yes | Run a step; on a `Want`, read the page, `install` it, run the step again |

Running a step again is safe because a step that wants a page has changed
nothing. For a batch this is the prepare phase of section 5.

### 6.2 Loading a page

`Core::install` checks a page against what its parent says about it,
before it enters memory:

| Check | Catches |
|---|---|
| `page::validate`: checksum, format, own address, key order, ... | Bit rot, a torn write, a misdirected write |
| The checksum equals the one in the parent's entry | A lost write: an old but valid image at that address |
| The level equals the one the parent expects | A reference into the wrong part of the tree |

A page that fails gives `Error::Corrupt` for the call that needed it.
Other pages keep working.

A child reference to an address where no page of the tree is, is
`Corrupt` before anything is read. Within a step the tree and the pages
in use agree, so only damage explains it. `install` keeps a page from
such an address out too: its read may have begun while a page of the
tree was still there.

| The address | Why a read cannot be trusted |
|---|---|
| Not in use: free, or given up as in section 8.3 | A page of the tree may come back to it |
| A root slot | It never holds a page of the tree |
| A delta page, or a page of the bitmap, the change lists or the delta directory | The store takes the address first and writes the page later. Until then the device holds what was there before, maybe an old leaf with a good checksum |

`Core` keeps the pages of the bitmap, the lists and the directory in one
set beside the lists themselves, because every page read from the device
is looked up there, and a large device has thousands of bitmap pages.

A dirty page has no checksum to compare yet, so a damaged entry can name
one that belongs to another entry. Two checks look for this:

| Check | When |
|---|---|
| The level is the one the parent expects | At every step down |
| The page lies in the range its parent gives it | Before a batch changes anything, and in every scan step. A `get` or `get_le` checks only when the key is below or above all keys of the leaf: a key in the leaf, or between two of its keys, belongs to it. If `get_le` goes on to the leaf before, that one is checked too |

A page that fails is `Corrupt` too. The ranges are those of the parent as it
is now: when a delete removes the entries beside a damaged one, its range
grows, and the wrong page can then lie in it. A range delete looks for the
most likely case and gives up that page (section 13.2).

### 6.3 Shadow addresses

A page that was written is never written again in place.

```
 change a key in leaf L (clean, at address 12), under parent P (clean, at 7):

   before:   root@3 -> P@7 -> L@12
   touch:    root moves to @40, P to @41, L to @42      (root first)
             root@40 names P@41, P@41 names L@42        all three dirty
   checkpoint: seal L@42, then P@41 with L's checksum, then root@40 with P's; write all three
```

| Rule | Why |
|---|---|
| A clean page gets a new address when it is first changed | The image at the old address stays valid |
| Its parent is changed to name the new address | So the parent is dirty too, and so on up to the root |
| The way from the root to any dirty page is dirty | A checkpoint finds all dirty pages by walking down from the root |
| A checkpoint seals a child before its parent | The parent's entry needs the child's checksum. The writes themselves run many at once and end in any order (section 29) |

Because addresses are fixed when a page becomes dirty, a checkpoint
moves no page: it only seals each page, puts its checksum into its
parent, and writes it.

New addresses come from the bitmap (section 8.3). Until the root slot of
a checkpoint is written, the tree of the previous checkpoint is still
whole on the device (section 8).

### 6.4 A plain file as a device

`btree_kv::io::file::FileDevice` implements `Device` with ordinary positional
reads and writes. Its `sync` is `fdatasync`, which is where a write that
sits in the page cache reaches the media. Its calls block, so it is for
tests, tools and small stores.

**A new file is written once, all of it.** `FileDevice::create` and
`UringDevice::create` give the file its length and then write zeroes to
every block (`io::file::fill`). A file that only has a length has no
blocks on the drive. The file system then gives it blocks at the first
write to each part, and a sync after such a write waits for the journal
of the file system. The store pays that at every commit, until each part
of the file has been written once.

`bench_uring` on a file on XFS (the drive of section 31 set to
write-through, `sync` mode, 64 tasks, arena), transactions a second:

| Run | Cache | Only a length | `fallocate` | Written once |
|---|---|---|---|---|
| Create | larger than the tree | 123 K | 182 K | 435 K |
| Overwrite, uniform | larger than the tree | 27 K | 39 K | 79 K |
| Overwrite, skewed | larger than the tree | 109 K | 106 K | 197 K |
| Overwrite, uniform | a quarter of the tree | 24 K | 27 K | 32 K |
| Overwrite, skewed | a quarter of the tree | 54 K | 61 K | 72 K |

| Point | Detail |
|---|---|
| `fallocate` is not enough | It reserves the blocks but marks them as not written. The first write to each still changes the file system's own records |
| The cost | About a second for each gigabyte on a fast drive, once, at create |
| A file made elsewhere | `open` takes it as it is. Write it once first |
| A block device | Not touched: `create` is for files |
| Not a method of `Device` | It is a step of making a file, done once before there is a device. A drive, SPDK or the simulator has nothing to do for it |

On such a file the three direct-I/O modes of `uring` (section 25) give, two runs
each: create 435 K with `sync`, 488 K with `fua`, 477 K with
`write-through`; uniform overwrites 80 K, 93 K and 93 K. So for a file,
`Fua` is the mode to take: it is correct on any drive, since each write
is durable with what the file system needs to find it again, and it
saves the `fdatasync`.

## 7. Many calls in flight

Every call of `Tree` takes `&self`. While one call waits for the device,
others run on the same thread.

**The rule: no change spans an `.await`.** The core sits in a `RefCell`
and is borrowed only for a step that does not wait. So at every `.await`
the tree is whole, and whatever runs in between sees a valid tree.

```
 task A:  get(k1)   step -> wants page 9 ......... read page 9 ......... install, step again -> done
 task B:  apply(b)             step: prepare + apply in one go -> done
 task C:  get(k2)                        step -> wants page 9 -> waits for A's read -> step again -> done
                    ^                    ^
                    no borrow is held across these waits
```

| Situation | What happens |
|---|---|
| A step wants a page that is not in memory | The task reads it, installs it, notifies, and runs its step again |
| Another task is already reading that page | The task waits for the notify and runs its step again. No page is read twice at the same time |
| A page's buffer is out for a device write | The page counts as not usable; the task waits for the write to end |
| The tree changed while a task waited | Nothing special: the step starts again from the root |
| A batch is applied while a scan runs | The scan sees it or not, per leaf. A batch is never seen half applied, because it is applied in one step |

All waiting between tasks goes through one `Event`: "something changed,
look again". A waiter always re-checks its condition, so a spurious wake
is harmless and a wake cannot be missed (the wait starts in the same step
that found the condition false).

**Checkpoints and changes.** A checkpoint writes the tree of one moment
while changes go on: section 11.

**Testing interleavings.** `btree_kv::sim::Executor` polls several tasks one
at a time, in an order a seed decides; the simulated device makes every
I/O call pending once. A test with writers, readers and a flusher in
flight records the order in which batches were applied and checks, for
many seeds, that the final tree and the tree of every flush equal a model
that applied the same batches in that order.

## 8. Checkpoints

A checkpoint makes the tree as it is now the durable one.

### 8.1 What is on the device

```
 page:   0        1        2 ...                             last two
       +--------+--------+---------------------------+--------+--------+
       | slot A | slot B | tree pages and bitmap     | copy   | copy   |
       |        |        | pages, in any order       | of A   | of B   |
       +--------+--------+---------------------------+--------+--------+

 root slot:    checkpoint number, root page (address, checksum), height,
               first bitmap page (address, checksum),
               first page of the newest change list (address, checksum),
               delta directory (address, checksum), caller meta
               (all fields: section 36.2 and disk-format.md 5.1)

 bitmap page:  own address, next bitmap page (address, checksum), bits
```

- **Root slot.** Checkpoint number `n` is written to slot `n & 1`. On open,
  the valid slot with the greater number wins. A torn or damaged slot
  fails its checksum, and its copy is used, or else the other slot.
- **The copy.** The slot is written, then its copy, then one sync covers
  both. The copy is needed because a checkpoint releases the log that the
  one before it needs: without the newest slot, commits are lost. It is
  in the last two pages, far from the slot, so that damage to one part of
  the device does not take both. A page that cannot be read counts as
  damaged; if its copy is not valid either, `open` returns the error of
  the read. If a page of the slot that is not taken is not valid, it may
  have been of a newer checkpoint. `Tree::other_damaged` says so to the
  store, which then looks at the log (section 10.4).
- **The repair.** A crash between the two writes, or damage, leaves the
  newest slot on one page only. The next commits can go over the log that
  the other slot needs, so one bad page more would lose the checkpoint.
  `Tree::open` keeps what belongs on the other page, and
  `Tree::repair_slot` writes it there and syncs. `Store::open` calls it
  after its last check and before any commit. If the page
  takes no write, the store still opens from the good one; the next
  checkpoint that goes to this slot then fails. If the sync fails, `open`
  fails. So a page of either slot that is bad for good can still stop
  `open`: some devices report a failed write only at the sync, such as a
  file without direct I/O, and `open` then gives `Io`.
  The pair of the slot that is not taken is made the same, too. A crash
  can leave checkpoint `n` on one page, and one read of it can fail.
  `open` then takes `n - 1`, and the next checkpoint is `n` again. If the
  first `n` were still there, a crash between the two writes would leave
  two slots with the number `n`, and nothing says which is the new one.
  One case stays: the page takes no write at that `open` either, and can
  be read again later. A later `open` can then take the old `n` and give
  `Corrupt`. `open` does not refuse the store for it, because one page
  that is bad for good must not lose the store.
  Another case stays, too: the repair of `n` cannot write, a crash ends
  checkpoint `n + 1` before its slot, and then one read of the good page
  of `n` fails. `open` takes `n - 1`, whose pages may be written over:
  `Corrupt`, at `open` or at a later read. If `open` accepts the store,
  it also writes over the page of `n`.
- **Checkpoint numbers.**
  A checkpoint adds 1 to `n`, so the greater number is `Corrupt` if it is
  `u64::MAX`, and a checkpoint that would get this number fails.
  Checkpoint `n` writes over the slot of `n - 2`, so two valid slots are
  of two checkpoints in a row. If their numbers do not differ by 1, one
  is wrong, or the device lost the write of a slot, and nothing says
  which: `Corrupt`. A wrong number that still
  differs by 1, such as 6 in place of 4 beside 5, is not found.
  The rule is skipped if a page of the older slot is damaged. A crash
  between the two writes of slot `n` leaves the copy of `n - 2` beside
  it. If the repair cannot write there, checkpoint `n + 1` is made, and
  then the good page of `n` is damaged, `n + 1` is whole beside `n - 2`.
  `open` takes `n + 1`. It writes zeroes over the damaged page and not
  the slot `n - 2`: with two good pages, the next `open` would refuse the
  store.
  A slot with more than 128 levels is not valid. No real tree gets near
  that, and a made-up one that opens has room in the `u8` for the splits
  of its root. A checkpoint of a higher tree fails.
- **Bitmap.** One bit per page: in use or free. It lives in memory. On
  the device it is a chain of pages with the whole bitmap, plus chains
  of **change lists**: what each checkpoint since then changed. The slot
  names the first page of each and its checksum; each page names the
  next. (It was written whole with every checkpoint at first. Section
  36.1 has the lists.)
- **Caller meta.** Up to 256 opaque bytes in the root slot. A log uses it
  to say where replay starts.

### 8.2 The order of a checkpoint

| Step | What is written | If a crash happens here |
|---|---|---|
| 1 | Dirty tree pages, to addresses the previous checkpoint does not use. A child is sealed before its parent; the writes run many at once (section 29) | The previous checkpoint is whole |
| 1a | Delta pages and their directory (section 19) | The same |
| 2 | The change list of the bitmap, or the whole bitmap, also to free addresses | The same |
| 3 | `sync` | The same |
| 4 | The root slot, then its copy | Both torn: the previous slot wins. One whole: this checkpoint |
| 5 | `sync`, then free the retired pages in memory | This checkpoint |

`checkpoint_begin` does steps 1 to 3 and `checkpoint_end` does 4 and 5,
so that a caller with a log can make the log durable in between. The
whole of it, with the store's part, is drawn in section 10.3.

### 8.3 When a page may be used again

```
 a page of the tree is replaced or dropped
        |
        +-- it was dirty (never written at this address): free at once
        +-- it was clean (the latest checkpoint uses it):  "retired"
                 |
                 +-- the bitmap of the next checkpoint already shows it free
                 +-- in memory it is freed only when that checkpoint's root slot is durable
```

So a page the durable tree uses is never overwritten, and after a crash
the bitmap on the device is exactly the pages its tree uses.

`Tree::check` verifies that too: every page marked in use is a root slot
or its copy,
a reachable tree page, a page of the bitmap, of a change list or of the
delta directory, a delta page, a retired page, or a page a running
checkpoint waits to free, each exactly once.

### 8.4 Failure

A failed device write poisons the tree: every later call returns
`Error::Poisoned`. The tree in memory and the device may no longer
agree, and the safe move is to open the tree again from its latest
checkpoint.

A checkpoint whose future is dropped cannot go on: the buffers of the
pages it was writing went with it. A guard ends it in its `Drop`:

| Dropped | Result |
|---|---|
| Before the freeze | Nothing is lost: the tree works on, and the next checkpoint starts anew |
| After the freeze | The tree is poisoned. A call that waits for a page that was being written is woken and returns `Error::Poisoned` |

### 8.5 Tests

- A crash at every write of a checkpoint (pages of two blocks, so pages
  and the root slot can tear): after a restart the tree is exactly the old
  or the new one, passes `check`, and works on.
- A damaged newest slot falls back to its copy, and to the other slot if
  that is damaged too.
- Thousands of rewritten pages go through a device of 400 pages: old
  pages are freed and used again.
- With writers, readers and a checkpointer in flight, a copy of the
  device taken after each checkpoint opens to the model of that moment.

## 9. `wal`: the log

A ring of opaque records on a device. The log does not know what a
record means.

```
 the ring:   | unit | unit | unit | ........ free ........ | unit | unit |
                             head ^                   tail ^

 a unit:     header | record | record | ... | padding to a whole block
 header:     checksum, magic, log id, first LSN, record count, byte count,
             checksum of the unit before, flags
 a record:   length | bytes
```

### 9.1 The API

| Call | Waits? | Meaning |
|---|---|---|
| `append(record) -> Lsn` | No | Take the record and give it the next LSN. It is not on the device yet |
| `durable(lsn).await` | Yes | Return when that record is on the device |
| `position_after(lsn)` | No | Where replay must start to deliver every record after `lsn` |
| `release(position)` | No | Give the units before that position back to the ring |
| `open(dev, id, start, f).await` | Yes | Replay from `start`: `f(lsn, bytes)` for each record, in order |
| `later_unit().await` | Yes | Right after `open`: is there a unit of this log that is later than the end of the replay? Then a part of the log is gone (section 10.4) |
| `create(dev, id).await` | Yes | An empty log on a device region. Its first block is written with zeroes and made durable (section 40) |
| `check_room(len)` | No | Would a record of `len` bytes fit? `Full` or `TooLarge` if not. A commit asks this before it changes the tree |

An LSN is the number of a record: 1, 2, 3, ...

### 9.2 Rules

| Rule | Why |
|---|---|
| A unit is one device write, and its checksum covers header and records | A torn unit is simply not a unit |
| `open` reads what is not a whole unit again before the log ends there | The next append writes over that place, so one bad read must not end the log. `Corrupt` if the header fits only the second time, or if it fits and the unit is whole the second time or its header differs. What is behind the header is not compared: in a torn unit it may never have been written, and may read differently each time |
| A replay never takes more blocks than the ring has: it ends before a unit that does not fit, and `Store::open` clears that unit as its last step | After a fall back to the older root slot (section 8.1), replay starts at units that were released. Only the first block of a pad is written, so the last pad of the log can reach over that start. No unit behind it is durable: that one goes to block 0, in the place of a unit just read. A unit of records can do so only if a crash lost its last blocks and its checksum still fits, so its write never came back. The first `durable` is too late to clear it: it is whole, and a checkpoint makes room without a write to the log, so the next `open` would replay a batch that this one did not have |
| If the log ends at a torn unit, the first `durable` clears its first block and syncs, before it writes | The next unit goes to the same place, with the same LSN and chain. If a crash tore that one too and kept only the blocks that the old unit had lost, and they hold the same bytes in both, the old unit would be whole again. `Wal::open` itself writes nothing: a store that is refused is left as it was |
| Each unit holds the first LSN it carries and the checksum of the unit before it | Replay follows this chain and stops at the first block that is not the next unit. Old bytes left in the ring can never be taken for it |
| Every unit holds the log id | A log made by an earlier format of the same device is not replayed |
| A unit never wraps around the ring's end | If it does not fit there, a pad unit fills the rest and the unit goes to block 0. So a unit is always one run of blocks |
| A pad unit is synced before the unit after it is written | Else a crash could lose the pad and keep the unit. The next run writes the same pad again, and after another crash replay could follow it into the old unit |
| `append` fails with `Full` when the ring has no room | The caller makes a checkpoint and releases old units |
| After a failed write the log takes nothing more | The caller must reopen |

### 9.3 Group commit

One unit is written at a time. `durable` works like this:

```
 loop:
   already durable?          -> return
   a write is in flight?     -> wait for it, look again
   else: take the waiting records, write them as one unit, sync, notify
         (a pad unit before it is written and synced first;
         before both, the header of a torn unit is cleared and synced)
```

Records appended while a write is in flight wait and go out together in
the next unit. With 40 tasks committing at once, the tests see fewer than
20 device writes.

A caller may drop the call that writes, at any `.await` of the write.
Then the log fails, as after a failed write:

| Question | Answer |
|---|---|
| Why not go on? | Nobody knows how much of the unit is on the device |
| Why not write the unit again? | A device may still write a request whose call was dropped, at any later time (io_uring does). The old write could land after a newer unit is durable in those blocks |
| Who notes it? | A guard with a `Drop`, `Writing`. It ends the write with the result, or with an error if there is none, and wakes the calls that wait |
| What do the others see? | A call that waited returns `Io`. In the store, every later call returns `Poisoned` |
| And after a reopen? | Every record that was durable is there. The dropped unit is there if the device wrote all of it. `open` first waits until the device has ended the dropped request, so it cannot land on a newer unit (section 10.4) |

### 9.4 Copies

`append` takes the record buffer by value and keeps it. It is copied
once, into the device buffer of its unit, when the unit is written.

### 9.5 The room rule

A commit is applied to the tree only if the log can take its record, so
`check_room` must never say yes too early. It assumes the worst case:

```
 used blocks of the ring + needed(len) <= blocks of the ring

 needed(len):  2 * blocks of the unit, for each waiting group,
               with the new record in the last group, or in a group of its own
```

Twice, because a unit that does not fit before the end of the ring has a
pad unit before it, and that pad is shorter than the unit.

`needed` and `check_room` are functions of the plain `State`, which has no
device and no cell. The sizes they need (block size, blocks, largest unit)
are in `Shape`. `Wal::check_room` borrows the state, looks for a failed
log, and calls them.

### 9.6 Tests

- A crash at each of the first 59 writes: replay gives a prefix of what
  was appended, with every durable record in it, and only whole records.
- Two runs append a unit that needs a pad, on a device with a write cache,
  and the power goes in each: whichever whole writes the two crashes
  keep, a record that a run did not find does not come back in the next one.
- Two crashes tear the units of two runs at the same place, and the second
  keeps only the block that the first one lost: the old record stays gone.
- A pad unit that goes to the place of a torn unit is not cleared with it.
- A batch that one `Store::open` had no room for does not come back in the
  next one, with only a checkpoint in between.
- A small ring is written many times over, with releases and restarts in
  between: replay from the tail gives exactly the live records.
- A position taken while a unit is being written does not skip that unit.
- Any flipped byte in the ring ends the replay early, with no panic and no
  wrong record.
- After each crash of these tests, no unit is later than the end of the
  replay. One is found if the place where the replay starts was written
  over.
- A byte that is wrong in one read only never ends the log: the open
  delivers every record or fails.

Two limits of the second read. Behind a page cache (`FileDevice`, or
`UringDevice` without direct I/O) it can get the same wrong bytes from the
cache. And if what is behind the header is read wrong both times, a good
unit looks like a torn one, and the log ends there.

## 10. `kv`: the store

`kv` joins the tree and the log. Neither knows the other.

```
 block:   0            1          2 ... 2+log_blocks-1      2+log_blocks ... the end
        +------------+----------+-------------------------+------------------------------+
        | superblock | its copy | log ring                | tree area                    |
        +------------+----------+-------------------------+------------------------------+
                                  a Slice: the log sees     a Slice: the tree sees pages
                                  blocks 0..log_blocks      0 (slot A), 1 (slot B), 2 ...
```

### 10.1 Commit

```
 commit(batch):
   step 1 (no await inside):   log has room?  -> apply the batch to the tree -> append it to the log
   step 2:                     wait until the log record is durable
   return its LSN
```

Before step 1 a commit may have to wait for a checkpoint (section 15.2).
With those waits, the whole loop of `Store::commit_with` is:

```mermaid
flowchart TD
    start(["commit(batch)"]) --> usable{"store usable?"}
    usable -- no --> poisoned([Poisoned])
    usable -- yes --> size{"batch smaller<br/>than 4 GiB?"}
    size -- no --> large([BatchTooLarge])
    size -- yes --> dirty{"half the cache<br/>is dirty pages?"}
    dirty -- yes --> ckpt["checkpoint().await"]
    ckpt --> usable
    dirty -- no --> gate{"room in the log for the record?<br/>(asked again in every try)"}
    gate -- yes --> load{"one step, no await:<br/>every page of the batch in memory?"}
    load -- "no: read it (await)" --> gate
    load -- yes --> apply["apply to the tree: VISIBLE<br/>append to the log -> LSN<br/>at_apply(lsn)"]
    apply --> durable["wal.durable(lsn).await: DURABLE"]
    durable --> ok(["Ok(lsn)"])
    gate -- "no, and a checkpoint<br/>can release log" --> ckpt
    gate -- "no, and it cannot:<br/>the batch is too large" --> full(["LogFull or BatchTooLarge"])
```

| Rule | How it is kept |
|---|---|
| Apply order = LSN order = log order | The batch is appended in the same step that applied it. No other task can run in between |
| A refused batch changes nothing | "The log has room" is checked in the step that applies, right before the change |
| A commit that returned is durable | It returns only after `wal.durable(lsn)` |
| One copy into the log | The log takes the batch buffer by value and copies it once into its unit |

### 10.2 Visible before durable

A batch can be read by other tasks as soon as it is applied, which is
before `commit` returns.

```
 task A:  commit(b) -> applied | ............ log write ............ | durable, returns
 task B:                         get(k) sees b's value here
                                 a crash here loses b: it was never durable
```

- A later **commit** cannot be durable without the earlier one: the log is
  written in LSN order.
- A **reader** that will show a value to the outside world waits first:
  `store.durable(lsn).await`.

A test shows all three points: the value is read while the log write is
in flight, a crash at that moment loses it, and `durable` waits.

A `commit` that is dropped after its batch was applied, such as one with
a timeout, leaves the batch in the tree. If it was writing the log, the
store is poisoned (section 9.3). If it only waited for the write of
another call, its record stays in the log and goes out with a later
unit.

### 10.3 Checkpoint

| Step | What | Why in this order |
|---|---|---|
| 1 | `tree.checkpoint_begin_with(hook, at_freeze)`: the freeze, then pages, delta pages and bitmap (steps 1 to 3 of section 8.2). `at_freeze` notes `L`, the last LSN, inside the freeze. Commits go on (section 11) | The tree it writes is the tree after exactly the batches up to LSN `L` |
| 2 | `wal.durable(L)` | The checkpoint must never be ahead of the log |
| 3 | `tree.checkpoint_end(meta)`: the root slot and its copy, with `L` and where replay starts (steps 4 and 5 of section 8.2) | This is the commit point of the checkpoint |
| 4 | `wal.release(...)` | Only now may the log forget records up to `L` |

```mermaid
sequenceDiagram
    participant S as Store
    participant T as Tree
    participant W as Wal
    participant D as Device
    S->>T: checkpoint_begin_with(hook, at_freeze)
    rect rgb(230, 240, 255)
    Note over S,T: the freeze: one step, no await
    T->>S: at_freeze(): L = wal.last_lsn()
    end
    T->>D: tree pages, delta pages and directory,<br/>change list or bitmap, then sync
    S->>W: durable(L).await
    S->>T: checkpoint_end(meta: L, replay start)
    T->>D: the root slot and its copy, then sync
    Note over D: a crash before this write: the old checkpoint.<br/>After it: this one
    S->>W: release(replay start)
```

If the log cannot be made durable, the store calls
`tree.checkpoint_abort()` and is poisoned. It does the same if the future
of the checkpoint is dropped while it waits for the log. A drop in one of
the two halves is the tree's to handle (section 8.4), and the store takes
its poison over. In each case the hook goes back to its place, unless the
caller set another one meanwhile, and the calls that wait for the
checkpoint are woken.

### 10.4 Recovery

```
 open:   quiesce                                 (a request of a dropped call has ended)
         sync                                    (a write that no sync covered is made durable)
         superblock ok?
         tree = the latest checkpoint            (its meta: L and the replay start)
         log  = replay from that start
         for each record with LSN > L:           decode -> replay hook(lsn, payload) -> tree.apply
```

Replay uses the same `apply` as a live commit. There is one way to change
the tree.

The **quiesce** is for a call that was dropped, as a `commit` under a
timeout. An io_uring keeps its request, and the write can land later. If
that is after the next open, it replaces a log unit or a root slot that
the new store wrote and synced, and a durable commit is gone:

```
 old store                          new store, same device
 commit A writes its unit at n
 dropped: the write stays in flight
                                    open: replay ends at n
                                    commit B writes its unit at n, sync, Ok
 the old write lands at n   --->    B is gone at the next open
```

So `open` first waits in `Device::quiesce` until every such request has
ended, and `create` does so before its first write. A device that is
dropped and opened again is the business of the device: `UringDevice`
waits in its `Drop` (section 17).

The **sync** is for a process that died between a write and its sync. The
next open finds that write in the cache of the OS or the drive. Without the
sync, a power loss later could take away a log unit that `durable` reports
as durable, or the root slot of a checkpoint after the pages of the one
before it were written over.

`sync` does nothing in the modes `WriteThrough` and `Fua` (section 25),
but the run before may have used `Sync`. So in these modes
`UringDevice::open_with` itself syncs the file once.

The **payload** of a batch is opaque bytes of the caller. The replay hook
gets it back for every batch that is applied again, in LSN order. A
caller keeps its own state (an allocator, say) in step with the tree this
way.

**A root slot that is not valid.** Its copy is used (section 8.1), so one
damaged page loses nothing. If the copy is not valid either, the tree is
that of the other slot. If the damaged slot was the newer one, its
checkpoint released the log from the older start on, and new units may lie
there:

```
 older checkpoint:   replay starts at S
 newer checkpoint:   releases S and what follows; the ring wraps, new units go over S
 its slot and the copy damaged:   replay from S ends too early
```

So `open` reads the part of the ring that the replay did not reach. A whole
unit of this log there with a later LSN means that commits are missing:
`Corrupt`.

The log could be held for the older slot too, up to its start. That was
decided first, and measured: `run` then makes about twice as many
checkpoints, because the log that is held counts as in use. Bytes of the
tree written for each update (`examples/bench`, 100 000 objects and
updates, no checkpoint by time; the log that is held was measured on an
older version, whose first column was the same within 1 %):

| Run | Slot written once | Log held for the older slot | A copy of each slot |
|---|---|---|---|
| Cache larger than the tree, log of 8 MiB, uniform | 2204 | 2485 | 2207 |
| The same, skewed | 1129 | 1294 | 1130 |
| Cache larger than the tree, log of 64 MiB, uniform | 1859 | 2216 | 1859 |
| The same, skewed | 505 | 830 | 505 |
| Cache a quarter of the tree, log of 64 MiB, uniform | 3931 | 3938 | 3973 |
| The same, skewed | 1846 | 1835 | 1853 |

The copy costs one page for each checkpoint. It also works where a held
log does not: before the first checkpoint of a new store, and after a
crash ended a later checkpoint that had written over pages of the older
one. What only a held log could save is a store with both copies damaged.

In this table a slot is damaged if neither it nor its copy is valid:

| State | Units after the end of the replay | `open` |
|---|---|---|
| A crash tore the slot | None: nothing was released, and one unit is written at a time | Opens |
| The older slot is damaged | None | Opens |
| The newer slot is damaged, the log from `S` is whole | None | Opens, with every commit. If a later checkpoint began and did not end, pages of the older tree can be written over: their checksums then give `Corrupt`, at `open` or at a read |
| The newer slot is damaged, the log was written over | The newest ones | `Corrupt` |

The replay can deliver some units and still end too early: a pad unit takes
the rest of the ring but writes only its first block. So the whole rest is
read, and not only the place where the replay ended.

If the replay ended at a unit that the ring had no room for, it went once
round the ring. A later unit would have written over one that was just read,
so nothing is missing, and the ring is not searched.

The search cannot follow the chain. It skips the inside of a whole older
unit, but a value that holds the bytes of a whole unit with this log id, in
a unit that was partly written over or that a crash tore, is taken for a
unit. Then a store with a slot that is not valid is refused, although
nothing is lost.

The **store id** in the configuration must be new for every format. It
is the log id, so the log of an earlier store on the same device is never
replayed. `create` also clears the ring, which guards against an earlier
store with the same id (section 40).

### 10.5 Tests

- The same run of 120 commits with checkpoints is repeated with a crash
  at write 1, 2, 3, ... (over 100 crash points). After each restart the
  store holds the commits 1 to m, where m is the number acknowledged or
  one more, passes `check`, and works on.
- Five tasks commit while another makes checkpoints, for several seeds:
  the store, and the store after a restart, equal a model that applied
  the batches in LSN order.
- 600 commits in a ring that holds 128: whichever one of the four pages of
  the root slots is damaged, the newest checkpoint and every commit are
  there. `open` repairs that page: the other one of the pair is damaged
  next, and nothing is lost. A page that cannot be read loses nothing
  either.
- A crash between the two writes of a slot, for both slots: the checkpoint
  counts, and `open` writes the old page again, durably. If the old page is
  put back and the good one is damaged, `open` fails.
- Both pairs need a repair, and one of the two writes fails: the other one
  is durable after `open`.
- After such a crash, the repair cannot write and the good page is damaged
  one checkpoint later; or the good page cannot be read once and a second
  crash tears the next checkpoint in the same way. Each opens with every
  commit.
- Both copies of the newest slot damaged: every commit is there while the
  log is whole, and `open` fails once the log was written over, also if the
  replay finds a unit. An older slot that fails its checksum does no harm; one that is
  valid but has a number that is too high makes `open` fail, unless the
  two numbers still differ by 1 (section 8.1).
- A commit that finds the log full waits for a checkpoint and does not
  fail (section 15.2). Only a batch larger than the log can ever hold is
  refused, and it changes nothing.

## 11. Checkpoints beside changes

A checkpoint no longer makes changes wait. It owns the tree as it was at
one step, the **freeze**, and writes that tree while commits go on.

### 11.1 Copy-before-write

Every page remembers the *generation* in which it became dirty. A freeze
notes the current generation and starts the next one. Nothing is copied at
the freeze.

```
 touch(page), before a change:

   dirty since the latest freeze?          -> change it as it is
   clean (on the device at address A)?     -> move it to a new address;
                                              A stays valid on the device
   dirty, of the running checkpoint,       -> set a copy aside for the checkpoint (it is
   and not written yet?                       written at A); move the page to a new address
```

| Page at the freeze | Changed afterwards? | The checkpoint writes | The tree in memory has |
|---|---|---|---|
| Dirty | No | The page in memory, at its address; it is clean afterwards | The same page |
| Dirty | Yes, before the checkpoint wrote it | The copy, at the old address | The page at a new address, dirty in the new generation |
| Dirty | Dropped | The image the drop handed over | Nothing |
| Clean | Yes | Nothing (it is on the device) | The page at a new address |

The checkpoint knows its pages by their address at the freeze, each with
the place where its parent names it. It writes a child before its parent
and puts the child's checksum into the parent *as the checkpoint sees
it*: the copy if there is one, otherwise the page in memory. When the
written page is still part of the tree in memory, its parent there gets
the checksum too.

### 11.2 Space

| Pages | Free when |
|---|---|
| Given up before the freeze | This checkpoint is durable |
| Given up after the freeze (they belong to this checkpoint's tree) | The next checkpoint is durable |
| Got an address after the freeze and dropped before being written | At once |

The bitmap of a checkpoint shows the pages in use at its freeze, without
the pages given up before the freeze (the first row of the table), and
with the pages it writes for the bitmap itself. How it is kept without
a copy: section 36.5. So after a crash the bitmap on the device is exactly the pages
of that checkpoint's tree. (What is written of it: section 36.1.)

### 11.3 What still waits

- A change to a page whose buffer is out for the checkpoint's write waits
  for that one write.
- A second checkpoint waits for the first.

### 11.4 The store

`Store::checkpoint` notes the latest LSN in the freeze step itself. That
LSN is exactly the last batch in the tree the checkpoint writes, whatever
commits follow while it is written.

### 11.5 Tests

- A change made right after a freeze is readable at once, is not in that
  checkpoint (a copy of the device taken after it opens to the old
  model), and is in the next one.
- Three tasks change the tree while another makes 40 checkpoints, for
  several seeds: a copy of the device after each checkpoint opens to the
  model at its freeze; no page leaks.
- In the store: four tasks commit, another makes checkpoints, and the
  device dies at one write (dozens of crash points): after a restart each
  task's keys are a run from 0 that holds every acknowledged commit.

## 12. A bounded cache

`Config::cache_pages` is the most pages to keep in memory (at least 64).

### 12.1 Eviction: CLOCK

```
 make room before a page comes in:

   hand -> [frame] -> [frame] -> [frame] -> ... round the frames

   dirty, or its buffer is out, or it just came in?   skip
   used since the hand last passed?                   clear the mark, give it another round
   else                                               evict it
```

| Rule | Why |
|---|---|
| A dirty page cannot leave | Its only copy is in memory. So the cache may hold more than the limit for a while; a checkpoint brings it back under |
| A page that just came in cannot leave for `cache_pages / 2` installs | The task that asked for it has not used it yet. Without this, tasks could evict each other's pages for ever |
| A clean page leaves without touching its parent | The parent holds an address, not a pointer |
| A page a scan brought in is not marked as used, and a scan does not mark the leaves it reads | A long scan goes through the cache without pushing out the pages of point reads |

### 12.2 Limits that follow

- A batch needs all its pages in memory at once. A page that just came
  in is safe for `cache_pages / 2` installs, so a batch that finds more
  *different* pages missing than half the cache may lose the first before
  it has the last. It is refused with `BatchTooLarge` as soon as it has
  missed that many, having changed nothing. A count of rounds
  (`4 * cache_pages`) stays as a second guard, for a batch that other tasks keep pushing out.
- `Tree::check` needs the whole tree in memory, so the limit does not
  apply while it runs.

A batch has one more limit, which does not depend on the cache: with 4 GiB
or more it is refused with `BatchTooLarge` before it is read, because a
length in it has four bytes.

### 12.3 Tests

- With a cache of 64 pages and a tree of well over a thousand keys on
  three levels, random puts, deletes, reads and checkpoints match a model;
  after each checkpoint the cache is back under 64 pages.
- Eight hot keys are read between the steps of a scan of 6000 keys: the
  scan evicts hundreds of pages, and afterwards the hot keys are read
  without one device read.
- A batch with one key in each of hundreds of leaves is refused with
  `BatchTooLarge` after reading at most half a cache of pages, and
  changes nothing. A batch over 24 leaves goes through.

## 13. Range delete

`del_range(start, end)` removes every key from `start` (included) to
`end` (excluded). It is a batch operation like put and delete.

### 13.1 Only the two edges are used

```
 del_range(a, b):

                     root
          /     |      |      |     \\
        [..]  [edge]  [in]   [in]  [edge]  [..]
                |      \\______/       |
              path      unlinked     path
              to a      whole,       to b
                        unread
```

| Page | What happens |
|---|---|
| On the way to `a` or to `b` | It must be in memory. Its keys inside the range are removed; its children between the edges are unlinked |
| A child wholly inside the range | Its entry is removed from the parent. The page is not read. It goes on the *dead list* |
| A leaf that the range empties | Unlinked in `finish`, like after a delete |

So a range delete reads at most two paths, however many keys it removes.
In a test, removing 8000 of 9000 keys from a cold tree reads no more than
`2 * height` pages.

Only in a damaged tree it can read more: a page that both an entry inside
the range and one that stays in the same parent name (section 13.2).

### 13.2 Giving the pages back: the dead list

An unlinked subtree still holds device pages. `reap` goes through the
dead list:

| Dead page | How it is given up |
|---|---|
| A leaf that is not in memory | By its address alone: no read |
| A page in memory | Its children join the dead list; the page is dropped. A damaged page can name a living one, so the tree is followed to its first key first (see below) |
| An interior page that is not in memory | It must be read first, to learn its children |

`apply` reaps at once what its own range deletes left, before `finish`
unlinks the empty leaves. Only pages that must be read, or that a
checkpoint is writing, wait, and it goes past them. They are
reaped before the next freeze: **a checkpoint never holds dead subtrees.** That keeps the
dead list out of the device format: a crash before the checkpoint simply
replays the range delete from the log. In the same test, freeing over 600
pages took fewer than one read per 20 pages.

A page that waits in the dead list can still be written by the running
checkpoint, which gives it a new checksum. For an interior page the write
also puts that checksum where the dead list, or a dead page above it,
names the page. Without it, a page evicted in the meantime would be
refused when `reap` reads it, and leak.

If a dead interior page is damaged, or is not the page the dead entry
names, it leaks with what lies below it. `Tree::leaked` counts such
subtrees; the tree works on.

A damaged page can name a page of the living tree, and then die. Such
a page is left alone where that can be told without a read of each dead
leaf:

| The dead entry names | What happens |
|---|---|
| The root of the tree, not in memory | It stays: the tree knows its address |
| An address that is not in use, a root slot, or a page of the bitmap, the change lists or the deltas | Nothing: it is no page to give up |
| A page that an entry which stays in the same parent names too | If it is not in memory and both name the same version, it is read first. Its last key, followed from the root, leads to its good entry. For an interior page with one entry, a page below it gives the key: the first one with more entries, or the leaf. If that is the dead entry, the page is given up at once. If it is another one, in this parent or in another, the page does not join the dead list |
| A page in memory of another level, or one that the tree, followed to the first key of the page, still names | It stays. Pages missing on that way are read first; if one cannot be read, the page is given up: nothing can reach it while that page is unreadable |

A page that stays must not hide damage either. If a page that died
stayed because a damaged entry of the living tree names it, the range of
that entry could grow over it when the leaves beside the range get empty. A
read would then miss the keys that are lost, and find deleted ones. So the
page is given up, and the damaged entry is left with an address not in use,
which is `Corrupt`. If the two entries are in the same parent, the third row
does this. If they are in different parents, two rules do:

| Rule | Reason |
|---|---|
| `reap` runs before `finish` | The way to a dead key still ends at a page on the edge of the range. After `finish` it can end at an entry before the range, and that can be the damaged one |
| A clean page with its last key in the range of the delete is given up, also if the tree names it. Not an interior page with one entry | A living page with a key in that range is dirty until the next freeze, and that waits for the dead pages. This is for pages that are read after `finish` |

The batch is not refused for a page that two entries of one parent name:
that would depend on the addresses that pages have, and a replay of the log
gives out other ones. Nor is it if the page, or one on the way down to the
key, is damaged on the device, because it passes with the pages in memory.
The page then stays, at most as a leak, and a read through the damaged entry
fails too. Only an I/O error of the read is one for the batch. If the page is not in memory and the two name
different versions, it stays unread: a read through the damaged entry finds
the wrong checksum. The pages read count as misses of the batch, so with a
cold cache very many of them can make it `BatchTooLarge`.

Not all such damage is found:

- The entries are in different parents, and the page waits, or a dead page
  above it does. Until the next checkpoint, the damaged entry can lead a
  call to the old keys, and a put there can move their page out of reach of
  `reap`. If that entry is the last one in the root, the page can become the
  root. Then it stays, with its old keys: a tree without its root could not
  be opened.
- The good entry is damaged too, for example because two have changed
  places.
- The entries are in different parents, and the page is an interior page with
  one entry that is read after `finish`. Its only separator may lie outside
  its range, so it does not tell which entry is the good one.
- The page is an interior page with one entry that a split in the same batch
  made, at an address that a damaged entry already named, and the page below
  it is not in memory. The prepare phase cannot know that page.

One more case is left, the other way round. A leaf entry can name a page
that is not in memory and
that another parent names. Only a read of every dead leaf would show it,
so the page is given up, in the batch of the range delete. A read through the living tree is then `Corrupt`,
until the address is used again: a parent does not hold the checksum of a
dirty page, so a new leaf at that address is taken for the old one.

### 13.3 Range deletes in a batch

A range delete unlinks pages in the middle of a batch, so two rules keep
the "no key is routed to an unprepared page" argument of section 5:

| Rule | Reason |
|---|---|
| No put after a range delete may lie inside its range | Such a key would be routed into the left edge's subtree, on a path that was not prepared. The batch is refused with `BadBatch` |
| Range deletes of one batch must not overlap | The same, for the second range's edges |
| A delete after a range delete of a key inside its range is skipped | The key is gone already |

Keys outside the range are routed as before: the entries removed from a
parent all lie between the two edge children.

## 14. Merging thin leaves

A delete can leave a leaf nearly empty. `finish` tries to join it with a
neighbour.

| Rule | Value |
|---|---|
| A leaf is thin when its entries use less than | a third of a page |
| It is joined with | the neighbour before or after it under the same parent |
| Only if that neighbour is | in memory, and both fit in 65 % of a page |
| Only if both leaves are | in the range that their parent gives them |
| Otherwise | nothing happens: no page is read for a merge |

The left page takes the entries; the right page and its entry in the
parent go. Keys of the right page are then routed to the left one, since
its separator is the nearest one below them. A root left with one child
is dropped, by the rule of `finish` (section 3).

The range matters if an interior page is wrong: it can name a good leaf
in the wrong place. If the two were joined, the keys would be out of
order, or where no read finds them.

It is best effort by design: a thin leaf whose neighbours are not in
memory stays thin. In a test, deleting four of every five keys, spread
evenly so that no leaf empties by itself, gives back more than half of
the pages.

## 15. Background work, triggers and back-pressure

### 15.1 `run`: the store's background task

The store never spawns a task or a thread. The caller spawns
`store.run(&clock)` on its own executor, and `store.stop()` makes it
return.

```
 run:  every 10 ms:
         nothing committed since the last checkpoint?     -> nothing to do
         checkpoint_log_percent of the log ring in use?   -> checkpoint
         checkpoint_dirty_percent of the cache dirty?     -> checkpoint
         checkpoint_interval passed?                      -> checkpoint
```

| Trigger | Default | What it bounds |
|---|---|---|
| Log ring in use | `checkpoint_log_percent`: 50 % | Recovery time: replay never reads more than the ring |
| Dirty pages | `checkpoint_dirty_percent`: 25 % of the cache (an eighth until section 38) | Memory that cannot be evicted |
| Time since the last checkpoint | `checkpoint_interval`: 5 s | How long an idle store keeps records in the log |

### 15.2 Back-pressure: a commit waits, it does not fail

| Condition | What `commit` does |
|---|---|
| The log ring has no room for the batch | Waits for a checkpoint, then tries again |
| Half the cache is dirty pages | The same |
| The batch is larger than the log can ever hold | Fails: waiting would not help |

There is no `Busy` error for a caller to handle. Being async is what
makes this simple: the commit awaits.

A store works without `run`, too: back-pressure alone makes the
checkpoints, only later than the triggers would.

### 15.3 One checkpoint at a time

`Store::checkpoint` is single-flight. A call that finds a checkpoint
running waits for it and returns; a caller that needs more room looks
again. So many commits waiting for room share one checkpoint.

### 15.4 Group commit

Group commit is a property of the log: section 9.3.

### 15.5 Tests

- 4000 commits, several times what the log ring holds, with no call to
  `checkpoint` and no `run`: none fails, and a restart finds every one.
- With a cache of 256 pages and random keys, dirty pages never pass half
  the cache by more than one batch.
- `run` on a simulated clock: under load the log trigger makes
  checkpoints; when the load stops the timer makes the last one, the log
  is empty, and a restart replays nothing.

A simulated sleep with auto-advance gives the other tasks one turn before
time jumps: without that, a loop of sleeps would never let them run.

## 16. The allocation budget, counted

`tests/budget.rs` installs a counting global allocator
and measures the store. A global allocator needs `unsafe`, so this one
test allows it. The library keeps `unsafe` to the module `uring`, and
the examples and the other tests forbid it. Each file in `tests/` is a program of its own, so the allocator
counts nothing else, and the file has one test function, so nothing
runs beside the measurement.

| Path | Allocations |
|---|---|
| `get_with` and `get_le_with` on pages in memory | 0 |
| A scan of 20,000 entries | at most 8 (its cursor) |
| A commit of one put | at most 12, the same for a store of 2,000 and of 40,000 keys |

A written key or value is encoded once into the batch, and then copied
twice: from the batch into its page, and from the batch into the device
buffer of its log unit. Reads copy nothing: the closure gets slices that lie in the page.

## 17. `uring`: a device on io_uring

`btree_kv::uring::UringDevice` puts a file or a block device behind an
io_uring. It is the backend for real use on Linux, behind the feature
`uring`.

```
 read_at / write_at / sync
     first poll:  put the request in the ring; the device keeps its buffer in a slot
     later polls: submit what is new, take what completed, wake the tasks that own it (section 35.2)
     done:        take the result and the buffer out of the slot
```

| Point | Rule |
|---|---|
| Calls in flight | Each is one request in the ring; the kernel completes them in any order |
| Who owns the buffer | The device, while the request is in flight. A call that is dropped half-way leaves the buffer in its slot until the kernel is done with it |
| A call that is dropped | Its request stays in the ring, and its write can still land. `quiesce` hands the ring to the kernel and returns when every request that was started before it has ended; a completion wakes its task. A ring error ends it with that error |
| A device that is dropped | It waits for the requests of dropped calls first: closing a ring does not wait for them, and the kernel would use buffers that are freed. If the ring fails, those buffers are leaked, and a write can still land later |
| The kernel has no memory for a request right now (`EAGAIN`), or wants completions taken first (`EBUSY`) | No error: the request stays in the ring, and the next call hands it over |
| A full ring | The call tries again at its next poll, after completions were taken |
| Driving the ring | Every poll of a call after its first submits and takes completions, so an executor that polls in a loop needs nothing more. An executor that sleeps until a waker fires calls `UringDevice::wait` when it has nothing to run; one that never sleeps may call `UringDevice::poll` |
| Durability | By default the file is opened without `O_DIRECT` and `sync` is an `fdatasync` through the ring. The engine calls it at its durability points. Direct I/O and the other modes: section 25 |

This is the one module of the engine with `unsafe`: where the request
that points into the buffer is put in the ring, in the aligned buffer of
section 25, in the arena of section 28 and where it is registered, and in
the `posix_fadvise` call of `create_with`. Without the feature `uring`,
`lib.rs` forbids `unsafe` in the whole crate. With it, `unsafe` is denied
everywhere but in this module, which also denies an unsafe operation
outside an `unsafe` block, even inside an `unsafe fn`.

Tests: read back and reopen; 600 tasks in flight on a ring of 256
entries; a dropped call, `quiesce` after one, and a drop of the device
after one; and the store itself, run and recovered on a
file through io_uring (`tests/uring.rs`, with only the public API).

## 18. Write cost, measured

`cargo run --release --example bench` runs the shape of the
requirement note's runs: 200,000 objects of three records each (one per
"kind", so they sit in three parts of the tree), 8 KiB pages, eight tasks
committing, the background task making checkpoints. One commit changes
the three records of one object.

It runs on the simulated device, which is memory. **Updates per second
show CPU cost only** and say nothing about a real drive. Bytes and page
reads per update do not depend on the device. One run, on one machine:

| Run | Cache | Payload B | Log B | Tree B | Tree / payload | Page reads per update |
|---|---|---|---|---|---|---|
| Create | larger than the tree | 658 | 1533 | 1339 | 2.0 | 0.00 |
| Overwrite, uniform | larger than the tree | 658 | 1466 | 10215 | 15.5 | 0.16 |
| Overwrite, skewed | larger than the tree | 658 | 1531 | 3956 | 6.0 | 0.00 |
| Overwrite, uniform | a quarter of the tree | 658 | 1872 | 24609 | 37.4 | 2.08 |
| Overwrite, skewed | a quarter of the tree | 658 | 1622 | 9498 | 14.4 | 0.61 |

These are the numbers before leaf deltas. The ones of today are in
sections 22.1, 32.4 and 35.4.

What the numbers say:

- **Creates are cheap.** New ids append, many commits share a page write:
  the tree writes 2.0 times the payload. The reference tree measured 1.4
  to 2.0.
- **Overwrites are not cheap yet.** With the whole tree in the cache, a
  uniform overwrite still writes 15 times its payload. The reference
  measured 1.8 to 2.4 there. The difference is leaf deltas: this tree
  writes every changed leaf whole at each checkpoint, and three records
  in three leaves mean up to three 8 KiB pages for 658 bytes. Leaf deltas
  are the next thing to build.
- **A cache smaller than the tree** costs 37 times the payload and two
  page reads per update, the same shape as the reference's cold case
  (16 to 21 times, 2.2 reads).
- **The log writes 2.2 to 2.8 times the payload.** A unit is padded to
  whole 4 KiB blocks, and with eight tasks few records share a unit.

## 19. Leaf deltas: the formats (17a)

A number in brackets after a heading, here and below, is the item of
[`plan-next.md`](plan-next.md) that the section builds.

The first step of leaf deltas ([`plan-next.md`](plan-next.md) item 17).
The tree does not use them yet.

```
 changes of one leaf:   put: 1 | klen u16 | vlen u16 | key | value      delete: 2 | klen u16 | key

 delta page:   crc | magic | own address | number of entries | bytes in use | entries
 entry:        base address | base checksum | base checkpoint number | length | changes
```

| Rule | Why |
|---|---|
| An entry names its base by address, checksum **and** the number of the checkpoint that wrote it | It can never be applied to another version of that leaf, or to a later page at a reused address |
| Every page is now sealed with the number of its checkpoint (the field was 0) | The same content written later at the same address gets another checksum |
| `apply` does the deletes first, then the puts | A full page can swap entries without overflowing on the way |
| Changes that do not parse or do not fit are an error, never a panic | A delta page is device content |
| A delta page is written once | An entry is never added to a page that is on the device |
| Root slot version 2 names a delta directory (address, checksum, page count) | The directory will be a chain of pages in the format of the bitmap chain. At that time a version 1 slot was read as "no delta pages". Since section 36.2 the slot is version 3 and every other version is refused |

Tests: applying random net changes to a leaf equals a model; a full page
swaps an entry; fuzzed changes and fuzzed delta pages never panic; a
delta page is accepted only as the page that was named.

## 20. Leaf deltas: settling at the freeze (17b)

A leaf with a small change is no longer written whole. The checkpoint
writes only the change, as a delta entry.

### 20.1 In memory

| New state | Meaning |
|---|---|
| `base` of a frame | The version of the page on the device that the page in memory builds on: address, checksum, checkpoint number. Set when a page is installed and when a checkpoint writes it from memory. Lost when the page is copied aside for a running checkpoint |
| `whole` | The page must be written whole. Set by a split, a merge, an unlink, a range delete, a new child, or a fold (section 21.2) |
| `log` | For a dirty leaf with a base: the keys that puts and deletes changed |
| Chains | For each leaf version, its delta entries in order. All in memory, under `Config::delta_cap` (16 MiB by default; 0 turns deltas off) |

### 20.2 The freeze settles

`freeze` first walks the dirty pages, children before parents:

```
 leaf:      has a base, not `whole`, and its changes fit?
              -> build the entry (for each key in the log: its value now, or "gone")
              -> go back to the base address; clean again; the unused new address is free
 interior:  has a base, not `whole`, and no child will be written?
              -> go back to the base address; clean again
 otherwise: the checkpoint writes the page, as before
```

Going back corrects only the entry the walk came through. In a damaged
tree another entry can name the same dirty page. So a page goes back only
through the entry that its own first key leads to. A damaged entry before
that one is passed over: it is left with an address that is free, and a
read through it gives `Corrupt`. The way down for each page that settles
makes the freeze 10% to 35% longer in `examples/bench`.

"Fit" means all of these (`Core::delta_room`):

| What | Limit |
|---|---|
| The entry | At most a quarter page |
| The chain with the entry | At most half a page |
| All chains, with the entries of this freeze | At most `delta_cap` |
| Delta pages | Fewer than four times the cap in pages, and than a sixteenth of the device |
| Free pages | More than the reserve of a checkpoint plus 64 |

Going back restores the parent's entry to exactly the base address and
checksum, and takes the base address out of the retired set. All of this
happens before the freeze takes the bitmap of the checkpoint (its
changed words, section 36.5), so that bitmap is right.

The entries are packed into delta pages: planned in the freeze, filled
while the checkpoint writes (section 34.2). If the set of delta pages
changed, a new directory is written too (a chain of pages in the format
of the bitmap chain, named by the root slot).

The life of one leaf, from this section and the next two:

```mermaid
stateDiagram-v2
    [*] --> Clean: installed, has a base
    Clean --> Dirty: put or delete - new address, the key goes into the log of the leaf
    Dirty --> Dirty: split, merge, range delete or fold - marked whole
    Dirty --> Clean: freeze, it fits - a delta entry, back to the base address
    Dirty --> Written: freeze, whole or no fit - the leaf is written
    Written --> Clean: the write ended - this version is the new base. Its old chain dies when the root slot is durable
    Clean --> [*]: evicted. A load applies the chain of its base again
```

### 20.3 The rest of the life

| Event | What happens |
|---|---|
| A checkpoint writes | Tree pages, then delta pages and directory, then the bitmap or its change list (section 36.1), then the root slot |
| A leaf is loaded | Its base is checked against its parent; then the chain written for exactly that version is applied. A settled leaf is clean, so it can be evicted and loaded again |
| A leaf version's address is freed | Its chain dies. A delta page with no live entry is retired |
| Open | The directory and every delta page are read; entries of free addresses are skipped. A directory that names a page twice, a free page, or a page with a checkpoint number above the one of the root slot, is `Corrupt` |

Applying a chain entry first removes every changed key and then inserts
the puts, so the page never holds more on the way than at the end.

### 20.4 Tests and first numbers

All earlier tests run with deltas on, including the crash-at-every-write
tests of the tree and of the store, checkpoints beside changes, range
deletes and the small cache. New: a hundred small changes cost far less
than a hundred leaves, and read back from memory, after eviction and
after a restart; a lost write of a delta page is found at open; deltas
off writes whole leaves as before.

The benchmark of section 18, tree bytes per update:

| Run | Cache | Before | With deltas |
|---|---|---|---|
| Overwrite, uniform | larger than the tree | 10215 | 6631 |
| Overwrite, skewed | larger than the tree | 3956 | 2599 |
| Overwrite, uniform | a quarter of the tree | 24609 | 10524 |
| Overwrite, skewed | a quarter of the tree | 9498 | 4965 |

Better, but not yet the plan's aim of under 3 KiB for the uniform run in
the cache. Two known reasons, both the next steps of the plan: delta
pages are not cleaned yet, so dead entries keep pages alive until the
bound refuses new entries (17c); and the cap is still the default for
every store size (17d).

## 21. Leaf deltas: cleaning and folding (17c)

### 21.1 Cleaning delta pages

A delta page holds entries of many leaves. Entries die one by one, and a
page with a single live entry still takes a whole page.

```
 at each freeze:
   pick the delta pages in which at most a quarter of the entries is live (at most 16)
   for every chain with an entry in one of them:
       merge all its entries into one (for each key, its last change)
       write that one entry again, in the delta pages of this freeze, marked "restart"
   the picked pages now hold nothing live: they are retired
```

**The restart mark.** A chain may also have older entries in pages that
were *not* picked. Those stay on the device. The merged entry holds
everything since the base, so it is marked: at open, a restart entry
voids every earlier entry of its chain. Without the mark, a reopen would
apply an old entry to a base it was never made for. (ceph-rust marks its
rewritten entries the same way: `delta::RESTART`.)

A chain that gets a new entry in the same freeze is left alone, so a
chain never has two entries in one checkpoint and their order is never in
doubt.

### 21.2 Folding old chains

Before a freeze, chains are folded: the leaf is brought into memory and
marked to be written whole, which ends its chain. There are two reasons
(the first one was changed in section 32.3):

| When | Which chains | How many |
|---|---|---|
| The chains hold more than 75% of the cap | The longest first | Until the rest is under 75% again, at most 4096 per checkpoint |
| The delta pages pass half their bound | The oldest first | At most 64 per checkpoint |

The queue of chains to fold is built anew before each freeze, because
chains die when a checkpoint ends.

### 21.3 A bug this work found: a page that arrives too late

A read of a page can start, and the tree can give that page up before the
read ends (a range delete drops it unread; a change moves it). The page
that arrives is then a version nothing names. `install` used to put it in
memory anyway, under its old address. Since leaves can now go back to an
old address, that stale copy could share an address with a live page, and
evicting it removed the live page from the lookup table.

`install` now refuses a page whose address is free, retired, or in the
list of pages that the running checkpoint will free, or that the store
now uses for a page of its own (section 6.2). The caller runs its step
again and asks for what it needs now.

### 21.4 Tests

- A budget of 64 KiB of chains (so at most 64 delta pages), 400 rounds of
  overwrites with a checkpoint each: delta pages and chain bytes stay in
  the budget, no page leaks, and the tree equals the model in memory and
  after a restart.
- Merging several lists of changes has the effect of applying them in
  order.
- A page handed to `install` after a range delete gave it up stays out.
- The test with changes during 40 checkpoints is what caught the missing
  restart mark.

The benchmark now reports "chains not folded": 0 in every run.

## 22. Leaf deltas: the cap as a setting, and what it buys (17d)

`delta_cap` is now a field of `btree_kv::Config` too, and the store hands it
to its tree. 0 turns leaf deltas off. The tree's `Config::DEFAULT` and the
benchmark keep 16 MiB, the value ceph-rust uses per tree.

### 22.1 The benchmark with three caps

The benchmark of section 18 reads the cap from `BT_DELTA_CAP_MB`. Tree
bytes per update, **bitmap, delta pages and directory included**; the
tree of the run holds about 150 MB of records:

| Run | Cache | No deltas | Cap 16 MiB | Cap 64 MiB | Cap 256 MiB |
|---|---|---|---|---|---|
| Overwrite, uniform | larger than the tree | 10215 | 6725 | 3039 | **2615** |
| Overwrite, skewed | larger than the tree | 3956 | 2430 | 698 | 1271 |
| Overwrite, uniform | a quarter of the tree | 24609 | 9185 | 3964 | 3943 |
| Overwrite, skewed | a quarter of the tree | 9498 | 4279 | 1437 | 1307 |
| Chain bytes in memory at the end | | 0 | 15 MB | 43 to 46 MB | 31 to 40 MB |

What the numbers say:

- **The plan's criterion is met only with a cap that fits the tree.**
  Under 3 KiB per uniform overwrite in the cache needs the 256 MiB cap
  (2615, 4.0 times the payload). 64 MiB misses it by a little (3039).
  The default 16 MiB gives 6725: most leaves get no chain, because the
  cap is full.
- **A sizing rule.** With a cap that never binds, the chains of this
  tree take 31 to 46 MB: about a quarter to a third of the tree. A chain
  is at most half a page, so chains can never take more than half the
  leaves' bytes. A store that wants the full gain sets the cap to about
  a third of its tree; this memory is on top of the page cache.
- **A larger cap is not always better.** The skewed run in the cache
  writes 698 bytes with 64 MiB and 1271 with 256 MiB. This is one run
  each; the reason was not looked for.
- **Page reads do not change.** Deltas save writes, not reads.
- **Updates per second did not change** in a way one run can show (12 K
  to 14 K per second of CPU for the uniform run).

### 22.2 The cost of the freeze step

The freeze is the one step of a checkpoint that every other task waits
for. It used to be free of work. Now it settles leaves and builds their
entries, so its cost grows with the number of dirty leaves. `Stats` has
the longest freeze so far (`freeze_max_micros`).

| Cap | Longest freeze, cache larger than the tree | Longest freeze, quarter cache |
|---|---|---|
| 16 MiB | 85 ms | 33 ms |
| 64 MiB | 145 ms | 34 ms |
| 256 MiB | 110 ms | 37 ms |

(The three runs shared one machine, so the times are somewhat high.)

**This is a real stall.** For about 0.1 s no commit and no read of that
tree runs. It is worst when the cache is large, because then a checkpoint
has the most dirty leaves: about 20,000 leaves settle in one freeze of
this run.

### 22.3 Making the freeze shorter (17e)

Timing the parts of one freeze (20,000 entries) showed where it goes:

| Part of the freeze | Time | What was done |
|---|---|---|
| Asking "is there room?" per leaf | not timed alone | It built the whole bitmap as bytes only to learn its length. Now `Bitmap::byte_len` |
| Building the entries (look up every changed key, copy its value) | 45 ms | Now built **ahead**, see below |
| Packing entries into delta pages, checksums, directory | 28 ms | Not changed |
| Cleaning delta pages | 5 ms | Not changed |

**Entries built ahead.** Before the freeze, the checkpoint goes through
the dirty leaves, 256 per step, and builds each leaf's entry. Other tasks
run between the steps.

```
 draft (many short steps)            freeze (one step)
 for each dirty leaf:                for each dirty leaf:
   build its entry                     entry ready?  use it
   keep it beside the leaf             else          build it now
                                       go back to the base address ...
```

| Rule | Why it is safe |
|---|---|
| A draft changes nothing of the tree | It is only a cache beside the leaf. No address, no bitmap bit, no parent changes before the freeze |
| Any put or delete in the leaf drops its draft | The freeze then builds the entry again, from the leaf as it is |
| Whether the leaf settles is still decided in the freeze | So the rule of section 20.2 holds as before |

This is not ceph-rust's slicing, which settles pages in slices. Settling
early was refused in the plan review: a leaf that changes again after it
went back to its base breaks the retired lists.

Longest freeze of the uniform run in the cache, cap 64 MiB, one run alone
on the machine:

| | Longest freeze | Updates per second (CPU) |
|---|---|---|
| 17d | 145 ms (three runs at once) | 13 K |
| With `byte_len` | 87 ms | 17 K |
| With entries built ahead | **57 ms** | 17 K |

**Still open.** 57 ms is better, not good. What is left is packing (the
delta pages could be built in slices while the checkpoint writes) and the
bookkeeping per leaf. The aim of under 10 ms is not met; it stays in
[`plan-next.md`](plan-next.md) as 17f. (Section 34 took this up: the
usual freeze is under 10 ms now, the longest is not.)

### 22.4 Tests

A store made with cap 0 writes no delta pages; the same work with a cap
writes some; both read back the same after a restart.

An entry built ahead: after the slices every changed leaf has one; a
leaf that changes again loses it; the checkpoint still writes entries and
the tree equals the model in memory and after a restart.

## 23. The checkpoint hook: caller state in the tree (18)

A caller may keep state that follows the batches, such as an allocator's
map, and want it in the tree without logging it. The state is a function
of the batches, so after a crash it can be built again: the state of the
latest checkpoint plus the batches the log replays.

For that to work, **the state in a checkpoint must be the state of
exactly the batches in that checkpoint.** Three calls make it so:

| Call | What it gives |
|---|---|
| `commit_with(batch, at_apply)` | `at_apply(lsn)` runs in the step that applies the batch. The caller changes its state there and nowhere else |
| `set_checkpoint_hook(hook)` | Every checkpoint calls `hook(&mut batch, again)` in the step that freezes the tree. The hook fills the batch with the puts and deletes that bring the state in the tree up to date. They are applied in that step and are not logged |
| `apply_unlogged(&batch)` | Changes the tree without a log record. A caller with much state can put most of it this way, in parts, before a checkpoint, as ceph-rust puts its bitmap chunks in slices |

```
 one step, no await:

   reap, fold                     (section 13.2, 21.2)
   hook(batch, again)             the caller's state as it is now
   apply(batch)  -- a page is missing? --> change nothing, load it, start the step again (again = true)
   freeze                         the checkpoint owns the tree, state included
   at_freeze: note the last LSN   the state is the state of the batches up to this LSN
```

### 23.1 Why the hook belongs to the store, not to one call

The plan had `checkpoint_with(hook)`. That was wrong: the store makes
checkpoints by itself, from `run` and when a commit waits for room. A
checkpoint without the hook would write a tree whose state is older than
its LSN, and replay would start too late for it. So the hook is set once
and every checkpoint calls it.

### 23.2 Why `at_apply`

| When the caller changes its state | What goes wrong |
|---|---|
| Before it calls `commit` | The call may wait (full log, many dirty pages) while a checkpoint runs. That checkpoint has the state of a batch it does not hold; replay adds the batch a second time |
| After `commit` returns | The batch is in the tree long before. A checkpoint in between holds the batch without its state; replay does not bring it, because the batch is before the checkpoint's LSN |
| In `at_apply` | Right: the same step as the tree change |

### 23.3 The hook can be asked again

When a page on the way of the hook's batch is not in memory, nothing is
applied, the page is loaded, and the hook is asked again with `again =
true`. Other tasks ran in between, so the state may have changed. A hook
therefore keeps what it gave until it is asked with `false`:

```rust
fn hook(&mut self, batch: &mut Batch, again: bool) {
    if !again { self.given.clear(); }          // the last answer went into a checkpoint
    self.given.append(&mut self.dirty);        // plus what changed since
    for id in &self.given { batch.put(&key(id), &self.value(id)); }
}
```

The puts must be plain state ("the sum is 7"), not steps ("add 2"): a
batch can be applied and the hook asked once more.

A batch of 4 GiB or more is not applied. The checkpoint fails with
`BatchTooLarge` before it starts, and the store is not poisoned. The next
checkpoint asks with `again = true`, as the last answer went into none.
A call that waited for the refused checkpoint makes one itself, and `run`
goes on.

### 23.4 Tests

The caller of the tests keeps a sum per bucket; each batch puts one key
and adds to one sum.

- Four tasks commit beside checkpoints, with a cache of 64 pages so the
  hook meets missing pages. After a restart, the sums in the tree plus
  the replayed payloads equal the sums of exactly the keys in the tree.
- The same with a crash at every fifth write.
- Both tests fail with the state changed before `commit`, and with a
  hook that forgets what it gave when asked again (checked by hand).
- A put without a log record is visible, is gone after a restart, and
  stays after a checkpoint.
- A checkpoint refuses the hook's batch, with a small limit in place of
  4 GiB. No sum is in the tree, a commit works, and the next checkpoint has
  every sum. A second call that waited gets the error too, and `run` makes
  the checkpoint once the hook's batch is small enough.

## 24. Key prefixes in leaves (19a)

Keys of a storage engine start alike: the pool, the object name, then the
part that differs. A leaf now stores what all its keys share **once**.

```
 page version 1 and interior pages          leaf of version 2
 +--------+----------------+------+         +--------+--------+--------------+------+
 | header | slots ->   <- entries |         | header | prefix | slots -> <- entries |
 +--------+----------------+------+         +--------+--------+--------------+------+
                                              byte 9 of the header: length of the prefix (0..255)
 entry: klen | vlen | key | value            entry: klen | vlen | rest of the key | value
```

A version 1 page is a version 2 page with a prefix of length 0, so
`validate` reads both. A page is stamped version 2 when it is written.
(Stores from before format 2 are not read at all: section 36.) Interior
pages have no prefix. A dense form for them (19b) was put off after
measuring; their search skips the shared start of the keys instead
(section 37.1).

### 24.1 The rules

| Event | What the page does |
|---|---|
| Search | The key must start with the prefix. If not, it is below all keys or above all keys of this leaf; one comparison says which |
| Insert, key starts with the prefix, there is room | Store the rest of the key. Nothing else changes |
| Insert that does not fit as the page is | Write the page again with the **longest** prefix its keys and the new key share. If it fits then, insert. If not, the page is full and unchanged |
| Split | The entries move as they are. Then each half gets the longest prefix of its own keys. This is where prefixes come from |
| Last entry removed | The prefix is forgotten |

**"Fits" does not depend on the prefix a page happens to have.** A set of
keys fits a leaf exactly when it fits with its longest prefix. Two things
rest on this:

- *Delta chains.* A chain is applied to the base page as it is on the
  device, whose prefix may differ from the one the leaf had in memory.
  The result is the same set of keys the leaf held in memory, and that
  set did fit; so applying always fits.
- *Merging two leaves.* They may have different prefixes. The check
  counts both without prefixes, which is never too little.

### 24.2 A key outside the prefix

A put can bring a key that does not share the prefix. It then sorts
before every key of the leaf or after every key.

```
 try: shorten the prefix to what the new key shares, insert        fits?  done
 else: split at that end                                            the key gets a page of its own

   key above all:   [ k k k k k k ]   ->   [ k k k k k k ]  [ new ]
   key below all:   [ k k k k k k ]   ->   [ new ]  [ k k k k k k ]
```

Why not split in the middle as usual? A half of the page, written with
the short prefix the new key needs, may still be larger than a page. A
page for the new key alone always works, and it keeps "one split is
enough". For keys that only grow (a new object name after the last one),
it also leaves the old leaf full instead of half full.

A key that shares the prefix splits in the middle as before. Counted
with the old prefix, the halves are as large as they were without this
change, so the old proof that the insert then fits still holds.

### 24.3 Reading keys

A key in a prefixed leaf is no longer one run of bytes in the page.

| Read | How it gets the key |
|---|---|
| `get_with` | Needs no key: the value is handed out in place, as before |
| `scan` | Puts prefix and rest together in a buffer of the cursor, one copy of the key per entry, no allocation |
| `get_le_with` | A buffer the tree keeps, sized once for the longest key |

The allocation budget (section 16) still holds: no allocation per read.

### 24.4 Tests and numbers

- The page against a model with keys of several families and a few lone
  keys: content, order, every search result, and "never larger than
  without a prefix" after each step.
- A leaf takes exactly what fits with its longest prefix; a key from
  elsewhere that does not fit leaves the page as it was.
- A split in the middle, at the upper end, at the lower end.
- A version 1 page is read; a prefix in a version 1 page or in an
  interior page is refused; damaged prefixed pages never panic.
- The tree against a model with those key families, through splits,
  merges, delta chains, a small cache, scans and restarts.

| 2,000 keys of 70 bytes sharing 64, values of 30 bytes | Pages |
|---|---|
| Before | 109 |
| With prefixes | 39 |

The benchmark of section 18 has keys of 9 bytes that share about 6, in
entries of about 230 bytes, so it gains little (tree bytes per update,
cap 64 MiB): create 1339 to 1317, uniform overwrite in the cache 3127 to
2960, with a quarter cache 4054 to 3780. Prefixes pay with long keys, not
with these.

## 25. Direct I/O in `uring` (20a)

```
 buffered (default)                      direct (Options::direct)
 engine -> page cache -> drive           engine -> drive
 a write is in memory until fdatasync    a write is on the drive when it completes
 any buffer                              the buffer must lie at an aligned address
```

**The buffer.** `UringDevice::Buf` is now `AlignedBuf` in every mode:
zeroed memory aligned to 4096 bytes. This is what `Device::Buf` was made
generic for; the tree, the log and the store did not change by a line.

**The block.** The engine's block is 4 KiB. A drive with 512-byte sectors
takes it as eight sectors. Such a block can tear in a power loss; the
checksums of pages and log units find it, as in ceph-rust.

**When is a completed write durable?** It depends on the drive, so the
caller says which drive it has:

| `Durability` | For | A write | `sync` |
|---|---|---|---|
| `Sync` (default) | Any file, any drive | Plain | `fdatasync` |
| `WriteThrough` | A drive with power-loss protection, or with its write cache off | Plain | Nothing |
| `Fua` | A drive with a volatile write cache | Carries `RWF_DSYNC`: the kernel sends it with FUA, and it is durable when it completes | Nothing |

| Rule | Why |
|---|---|
| `WriteThrough` and `Fua` are refused without direct I/O | Through the page cache a completed write is only in memory |
| `WriteThrough` is meant for a block device, or a file whose blocks were all written once | A file system may hold back its own records for a file that grows. `create` writes a new file once (6.4) |
| For a file, take `Fua` | Correct on any drive, and faster than `Sync`: 488 K against 435 K transactions a second at create (6.4) |
| `open_with` syncs the file once in the modes `WriteThrough` and `Fua` | A run before in the mode `Sync` may have died before its sync (10.4), and `sync` does nothing here |
| The engine still calls `sync` at every durability point | The mode is the device's business. The engine's order of writes is the same on every drive |

The first version of the engine aims at write-through drives. `Fua` is
the simple way to be correct on the others: every write pays for a
flush. Batching flushes instead (the "write cache" mode of the plan) is
a change in the engine, not here.

Buffers registered with the ring: section 28.

Tests: every test of the module `uring` runs in four modes (buffered;
direct with `Sync`, `WriteThrough`, `Fua`; eight with the arena of
section 28), and so does the store in `tests/uring.rs`; the buffer is
aligned and zeroed; modes that would lose writes, and blocks that are not
whole sectors, are refused.

## 26. Buffers to and from `bytes` (21)

A caller between a network and the device wants to pass data on without
copying it. Behind the feature `bytes` (off by default, in `io` and
`uring`), as in ceph-rust:

| Call | Meaning |
|---|---|
| `IoBuf::into_shared(self) -> Bytes` | A buffer that was read becomes shared bytes that no longer change. The memory is freed when the last owner drops the bytes |
| `Device::view(&Bytes) -> Option<Buf>` | A write buffer that uses the memory of the bytes. `None`: this device cannot; the caller copies into a buffer from `alloc` |

| Buffer | `into_shared` | `view` |
|---|---|---|
| `Vec<u8>` (simulated device, file device) | No copy | `None`: a `Vec` must own its memory |
| `AlignedBuf` (`uring`) | No copy: the bytes own the buffer | No copy, if the bytes are whole blocks at an aligned address. Bytes that came from `into_shared` of an `AlignedBuf` are |
| Any other buffer type | The default: one copy | The default: `None` |

**A view is never written.** Shared bytes have other readers. So a view
that is asked for `&mut`, or handed to `read_at`, first becomes a buffer
of its own with a copy of the bytes.

The engine itself does not use these calls: tree pages and log units are
its own. They are for the caller's data path.

Tests: the same memory before and after `into_shared`; the count of live
aligned allocations falls to zero only when the last owner of the bytes
drops them; a write through a view puts the right bytes on the device in
all four modes; a read into a view and a change of a view leave the
shared bytes as they were; bytes that are not aligned or not whole
blocks give `None`. CI runs the lints with the feature on and off, the
tests with it on.

## 27. The benchmark on a real device (22)

The benchmark of section 18 is now one piece of code for any device and
any executor (`examples/common`), with two front ends:

| Example | Device | Executor | Updates per second mean |
|---|---|---|---|
| `cargo run --release --example bench` | Simulated, in memory | The test executor, which polls | CPU cost only |
| `cargo run --release --features uring --example bench_uring -- <path> [buffered\|sync\|write-through\|fua]` | A file or block device through io_uring. **The path is overwritten** (2 GiB, or `BT_STORE_GB`) | Polls every task, and sleeps in `UringDevice::wait` when no task was woken | CPU and device |

Two things the real front end needed:

- `UringDevice` no longer wakes its own task while a request is in
  flight. That kept a waiting executor from ever sleeping. The
  completion wakes the task; an executor that only polls comes back by
  itself.
- A clock of real time, whose sleeps are looked at whenever the device
  completes something.

Both print, to stderr, the seconds each phase took.

**State of the numbers.** The run was checked on a file in memory
(tmpfs) with direct I/O: it works, bytes per update are as on the
simulated device, and the log writes fewer bytes per update (1180 to
1404 against 1460 to 1533), because commits that wait for the device
share log units. Numbers from a disk: section 30.

**Found on the way.** `Tree::check` on a tree that is not in memory took
500 seconds here: it starts its walk again after every page it loads, so
its cost grows with the square of the tree. It is a tool for tests, and
the benchmark no longer calls it. (Section 33 made it load pages as it
goes.)

## 28. A registered arena in `uring` (20b)

With direct I/O the kernel must hold the pages of a buffer while a
request uses it. For a plain buffer it looks them up and pins them at
every request. A buffer **registered** with the ring is pinned once.

```
 Options::arena = N bytes

 at open:     one region of N bytes, registered with the ring as fixed buffer 0
 alloc(len):  a piece of the region, zeroed          no room?  memory of its own, as before
 read/write:  the buffer is a piece of this device's region?
                 yes -> ReadFixed / WriteFixed (buffer 0): no pinning
                 no  -> Read / Write: pinned for this request
 drop:        the piece goes back to the region
```

This is the shape of ceph-rust's kernel backend: one arena as fixed
buffer 0 of each ring, and a plain read or write for every buffer that
is not in it (`crates/nvme/src/kdev.rs`).

| Point | Rule |
|---|---|
| Who gets pieces | Whatever calls `Device::alloc`: tree pages, log units, root slots. The engine did not change |
| The pieces | Whole 4 KiB units. A piece that comes back is kept for the next request of the same length; pieces are never joined. The engine asks for few lengths, and a request with no piece gets memory of its own |
| Zeroed | `alloc` promises zeroes, so a piece that is used again is cleared |
| A buffer of another device | Its piece is not in this ring's fixed buffer: it goes as a plain request |
| A view of shared bytes (section 26) | Plain request |
| `into_shared` of a piece | No copy; the piece goes back to the arena when the last owner drops the bytes |
| A buffer that lives longer than its device | Fine: every piece holds the arena |
| The kernel refuses to register (`RLIMIT_MEMLOCK`) | The device works without an arena; `arena_registered()` says so. All tests of one process share the limit, and the memory of a closed ring may come back a little later, so a test of the arena tries again for up to a second and is skipped if the kernel still refuses |
| Across threads | A ring is used by one thread, and each device has its own arena. The arena's bookkeeping is behind a mutex only so that shared bytes of a piece may be dropped on another thread |

`fixed_requests()` counts the requests that went the fixed way.

Tests: pieces fill the arena exactly, do not overlap, come back and are
zero again; a full arena falls back; pieces go as fixed requests and
other buffers do not, both with the right data; a piece of another
device's arena; a buffer that outlives its device; with `bytes`, the
piece returns with the last owner. Every other test of `uring`, and the
store in `tests/uring.rs`, now runs in eight modes: the four of section
25, each without and with an arena. In the store's run the engine's requests are fixed ones whenever
there is an arena.

What it saves: measured in sections 31.1 and 32.6.

## 29. A checkpoint writes many pages at once

The first run on a real disk (a slow virtual NVMe: 3.8 ms a write)
showed the benchmark at 6 % CPU with two requests in flight. A
checkpoint wrote its pages **one after another**, each waiting for the
one before. On memory that costs nothing; on a drive it wastes the queue
the drive has.

```
 before:  take page 1, write, wait | take page 2, write, wait | ...
 now:     take 1, 2, ... 32 in order, all writes in flight; as one ends, take the next
```

| Question | Answer |
|---|---|
| What must stay in order? | *Taking* the pages: children before parents. Taking a page seals it and puts its checksum into its parent, which is taken later |
| What need not? | The writes. A write's result is noted for its own page only |
| Is a crash still safe? | Yes. These pages go to addresses the previous checkpoint does not use, and nothing durable names them until the root slot is written, which waits for all of them and a sync. Any subset of them on the device is the old tree |
| Changes meanwhile? | As before: a page that is out for its write is busy; a change that needs it waits for that write |
| A failed write? | No more pages are taken; the writes in flight end; the first error is returned |

The delta pages, the directory and the bitmap pages of a checkpoint are
written the same way. The window is 32 requests.

**Testing it.** The simulated device ended requests in the order they
started, so a crash only ever found the *first* few of the writes in
flight done. `SimDevice::delay_up_to(n)` now gives every request a
random number of polls: requests end in any order, and a crash finds any
subset done. The crash-at-every-write test of the checkpoint runs with
and without it, and the store's two crash tests with tasks run with it.

## 30. First numbers from a disk

`bench_uring` on `/dev/nvme0n1` of the test machine c28, raw, with
direct I/O. **This is a virtual machine and the disk is an emulated
NVMe drive: a write takes about 4 ms and a flush 6 to 11 ms.** The
numbers say how the engine behaves on a slow disk with a volatile write
cache. They are not the numbers of an NVMe drive.

64 tasks commit (`BT_TASKS=64`; the default stays 8), delta cap 16 MiB,
with the checkpoint writing 32 pages at once (section 29). Updates per
second:

| Run | Cache | `sync` | `fua` | `write-through` |
|---|---|---|---|---|
| Create | larger than the tree | 3 K | 15 K | 15 K |
| Overwrite, uniform | larger than the tree | 2 K | 3 K | 3 K |
| Overwrite, skewed | larger than the tree | 3 K | 8 K | 10 K |
| Overwrite, uniform | a quarter of the tree | 1 K | 1 K | 1 K |
| Overwrite, skewed | a quarter of the tree | 2 K | 4 K | 3 K |
| The whole run | | 9 min 56 s | 5 min 16 s | 5 min 20 s |

Bytes per update, `fua` (the other modes are within a few percent):

| Run | Cache | Log B | Tree B | Page reads |
|---|---|---|---|---|
| Create | larger than the tree | 759 | 1281 | 0.00 |
| Overwrite, uniform | larger than the tree | 739 | 8565 | 0.16 |
| Overwrite, skewed | larger than the tree | 758 | 1933 | 0.00 |
| Overwrite, uniform | a quarter of the tree | 815 | 9753 | 2.31 |
| Overwrite, skewed | a quarter of the tree | 763 | 5171 | 0.73 |

What they say:

- **The log writes half as much per update as on the simulated device**
  (about 750 bytes against about 1500): 64 commits that wait for the
  disk share log units. The payload is 658 bytes, so the log is now
  close to it.
- **`sync` pays a flush at every durability point**, and on this disk
  that is the cost of the whole run. `write-through` is not correct on
  this disk (its write cache is volatile); it is here to show the speed
  of the path. `fua` is the correct fast mode for it.
- **Uniform overwrites are held back by the disk.** They write 8 to 10
  KiB of tree per update with the default cap; at 4 ms a write the disk
  takes no more. A larger delta cap (section 22) is what would help.
- **`write-through` is not on a drive with power-loss protection here.**
  That run, on a real NVMe drive, is still to do.

### 30.1 What the first runs found

| Found | Sign | Fix |
|---|---|---|
| A checkpoint wrote one page at a time | 6 % CPU, two requests in flight, the disk 96 % busy | 32 writes in flight (section 29) |
| The device made a system call at every poll of every waiting task | Seen in the code | `io_uring_enter` only when a new request is queued (and once for a whole round since section 35.2); completions are read from the memory the ring shares with the kernel. **No effect that this disk can show**: see below |
| Eight committing tasks cannot use a disk | With 10 ms for a log write and a flush, eight tasks make at most 800 commits a second | The benchmark takes `BT_TASKS` |

### 30.2 System time, and the registered arena

Two more `fua` runs, after the system-call fix, without and with an
arena of 700 MiB (enough for the whole cache and the log units):

| | First `fua` run | After the fix, no arena | After the fix, arena |
|---|---|---|---|
| The whole run | 5 min 16 s | 5 min 25 s | 5 min 19 s |
| User time | 1 min 20 s | 1 min 12 s | 1 min 14 s |
| System time | 3 min 05 s | 3 min 24 s | 3 min 10 s |
| Create, updates per second | 15 K | 11 K | 10 K |
| Uniform overwrite in the cache | 3 K | 3 K | 2 K |
| Skewed overwrite in the cache | 8 K | 11 K | 9 K |

- **Runs differ from each other by more than the changes do.** Neither
  the system-call fix nor the arena shows on this disk.
- **System time is 2.5 times user time in every run**, and did not move
  with the fix. So it is not our system calls. A likely reason, **not
  checked**: the disk is emulated, and the time the hypervisor spends on
  each request is counted as system time of the guest. About a million
  requests in three minutes is about 190 microseconds each. A profile on
  that machine, or a run on a real drive, would settle it.
- **The arena's gain is not known.** With 4 ms a write, the pinning it
  saves (well under a microsecond a page) cannot show. It needs a fast
  drive to be measured.

### 30.3 The same disk set to write-through

For a test, the block layer was told that this disk keeps its writes
(`echo "write through" > /sys/block/nvme0n1/queue/write_cache`). It then
sends the disk no flush and no FUA, as for a drive with power-loss
protection. The setting was put back afterwards. Updates per second, 64
tasks:

| Run | Cache | `sync` | `fua` | `write-through` |
|---|---|---|---|---|
| Create | larger than the tree | 16 K | 14 K | 18 K |
| Overwrite, uniform | larger than the tree | 3 K | 3 K | 3 K |
| Overwrite, skewed | larger than the tree | 8 K | 7 K | 7 K |
| Overwrite, uniform | a quarter of the tree | 2 K | 2 K | 1 K |
| Overwrite, skewed | a quarter of the tree | 4 K | 5 K | 2 K |
| The whole run | | 4 min 41 s | 5 min 07 s | 6 min 18 s |

- **`sync` is now as fast as the other modes** (create 3 K to 16 K, the
  whole run 9 min 56 s to 4 min 41 s): its `fdatasync` no longer reaches
  the disk. So on a write-through drive the safe default mode costs
  nothing that these runs can show, and `Durability::WriteThrough` saves
  only the system call.
- **The three modes are the same within the noise of this machine.** The
  differences between columns here are as large as between two runs of
  one mode in section 30.2.
- The uniform overwrites are held back by the disk's 4 ms a write, as
  before. System time is again about 2.5 times user time.

## 31. A profile on a real NVMe drive, and ceph-rust next to it

The machine: 64 CPUs, 62 GB, a Samsung 9100 PRO 2 TB (a consumer drive,
512-byte sectors, no power-loss protection). For the test the block layer
was told that the drive keeps its writes
(`echo "write through" > /sys/block/<drive>/queue/write_cache`), and the
setting was put back afterwards. Everything below is `bench_uring` with
64 tasks and the default 16 MiB delta cap, `sync` mode.

### 31.1 The first run: the CPU is the limit, not the drive

On the virtual disk of section 30 the disk held everything back. Here
the three durability modes ran in 76.2 s, 75.6 s and 75.0 s, with 69 s of
user time each: one core was busy the whole time. `perf` showed where:

| Share of CPU | Where | What it was |
|---|---|---|
| 24% | `Core::dirty_pages` | `Store::commit` asks for the number of dirty pages, and the answer was a walk over every frame of the cache |
| 32% | `page::seal`, `page::validate` | CRC-32C from a table, one byte per step |
| about 10% (of the rest) | `HashMap` of `std` | The lookup of a page's frame by its address, with a hasher made to resist chosen keys |

Three commits fix them, one each:

- the number of dirty pages is a count, kept where the dirty mark changes
  (debug builds compare it with the walk);
- CRC-32C comes from the `crc32c` crate, which uses the CRC instructions
  of the CPU (ceph-rust uses the same crate);
- maps keyed by a page address use one multiplication as the hash
  (`addr.rs`).

Updates per second before and after, on the raw drive:

| Run | Cache | Before | After |
|---|---|---|---|
| Create | larger than the tree | 33 K | 215 K |
| Overwrite, uniform | larger than the tree | 11 K | 48 K |
| Overwrite, skewed | larger than the tree | 17 K | 120 K |
| Overwrite, uniform | a quarter of the tree | 8 K | 24 K |
| Overwrite, skewed | a quarter of the tree | 18 K | 53 K |
| The whole run | | 76 s | 19.6 s |
| User / system time | | 69 s / 6.6 s | 13.8 s / 5.5 s |

The bytes written per update did not change (they are in section 30).

The registered arena of section 28 can now be measured too. With
`BT_ARENA_MB=256` the whole run takes 17.9 s instead of 20.1 s, system
time falls from 6.0 s to 4.7 s, and the create run rises from 213 K to
267 K updates per second.

### 31.2 Where the CPU goes now

After the fixes one update (three puts, with its share of the log and of
the checkpoints) costs 16.7 µs of CPU. The profile is flat:

| µs per update | Share | Where |
|---|---|---|
| 6.1 | 37% | The kernel: `io_uring_enter`, the block layer, pinning the pages of direct I/O |
| 4.1 | 25% | The tree: search and insert in pages 2.1, descent, apply, freeze and settle 2.0 |
| 1.4 | 8% | CRC-32C, now with the CPU's instructions |
| 1.2 | 7% | `memcpy`, `memset`, `memcmp` |
| 1.1 | 7% | `malloc` and `free` |
| 0.5 | 3% | The log |
| 0.5 | 3% | `uring` in user space |
| 0.4 | 2% | Hashing that is left (`std`) |
| 1.4 | 8% | The rest |

The single functions on top: the CRC 8%, `page::search` 6%,
`Wal::check_room` 2.9%, `Core::freeze` 2.9%, `page::suffix` 2.9%.

### 31.3 ceph-rust on the same drive

**Read 31.4 first.** The table here compares two different operations;
31.4 measures the same ones on both engines. This section stays for the
tool and the counts of tree calls.

ceph-rust has no benchmark of its tree alone. The nearest thing is the
store benchmark of `croit-flashstore-tool`, which runs the store in the
process, on one core, without network:

```text
croit-flashstore-tool bench --dev kernel:/dev/loop0 --cold --nobj 200000 \
    --cache-pages 100000 --qds 64 --secs 20 --wal-mib 64
```

It creates 200 000 small objects and then sends transactions to random
objects, 64 at a time. One transaction writes 4 KiB of data, two
attributes, a log key and a trim. The cache holds the whole tree. The
store wants 4 KiB sectors, so it ran on a loop device with direct I/O
over the drive; the `kv` profile of 31.2 was taken on the same loop
device.

| | `kv` (`bench_uring`) | ceph-rust store (`cold4k:64`) |
|---|---|---|
| What one operation is | 3 puts of 200 B values | A 4 KiB data write, 2 attributes, a log key, a trim |
| Operations per second, cache holds the tree | 49 K uniform, 115 K skewed | 37 K to 40 K uniform |
| CPU per operation, all of it | 16.7 µs | 23.1 µs |
| of it in the tree | 4.1 µs | 6.9 µs |
| of it CRC | 1.4 µs | 0.5 µs |
| of it in the kernel | 6.1 µs | 4.0 µs |
| of it in the store above the tree | 0.5 µs (the log) | 5.5 µs (objects, extents, space) |
| Tree calls in one operation | 3 puts | 5.3 puts, 4.1 gets, 0.3 deletes |
| Tree CPU per tree call | 1.4 µs | 0.7 µs |

The tree calls of ceph-rust were counted with `bpftrace` on
`Tree::put_inner`, `Tree::get` and `Tree::del_slot`.

What the numbers say, and what they do not:

- **The two operations are not the same work.** ceph-rust's transaction
  also writes data, finds space for it, and keeps the object layer. So
  the lines "operations per second" and "CPU, all of it" compare two
  stores, not two trees.
- **Per tree call, ceph-rust's tree uses about half the CPU of ours.**
  This is the line that compares the trees, and it is rough: 4 of its 10
  calls are gets, which are cheaper than puts; its keys and values have
  other sizes; and the tree CPU of both sides includes freeze and
  checkpoint work, which depends on how far apart the checkpoints are.
  The shares come from the names of functions, and inlining moves time
  between names.
- **Our CRC costs three times as much per operation.** We write 8 to
  10 KiB of tree per uniform update with the default cap, and check every
  page that is read. ceph-rust's CRC code also uses wider instructions
  (AVX-512).
- **Our kernel time is higher.** The arena removes about a fifth of it
  (31.1); the rest follows the number and size of the writes.

What to look at next, from these profiles: `page::search` and
`page::suffix` (the key compare with a prefix), `Wal::check_room`,
allocations in the commit path, and the freeze.

### 31.4 The same operations on both engines

The table in 31.3 compares two different operations. For a fair
comparison both engines must do the same calls. The part of ceph-rust
that matches `kv` is one **shard**: a tree, a log and checkpoints
behind `Shard::submit` (puts and deletes), `Shard::get` and
`Shard::poll`, with no object layer above. `bench/ceph-rust/kv.rs` adds
a mode to ceph-rust's tool that drives one shard with the workload of
our benchmark:

```text
croit-flashstore-tool bench --kv [--kv-osd] --dev kernel:/dev/loop0 --wal-mib 64
BT_TASKS=64 [BT_WORKLOAD=osd] bench_uring /dev/loop0 sync
```

The same on both sides: the keys and values, 200 000 objects, 200 000
transactions in each run, 64 in flight, a 64 MiB log, 8 KiB pages, a
cache of 65 536 pages or of a quarter of the tree, a checkpoint at the
end of each run inside the measured time, one core, the same loop device
on the drive set to write-through.

**Three puts of 200-byte values** (our usual benchmark):

| Run | Cache | `kv` txn/s | ceph-rust txn/s | `kv` B written / txn | ceph-rust B written / txn |
|---|---|---|---|---|---|
| Create | larger than the tree | 206 K | 399 K to 532 K | 2 040 | 1 504 |
| Overwrite, uniform | larger than the tree | 47 K | 74 K | 9 646 | 5 178 |
| Overwrite, skewed | larger than the tree | 121 K | 188 K | 2 750 | 2 511 |
| Overwrite, uniform | a quarter of the tree | 23 K | 16 K | 10 824 | 8 798 |
| Overwrite, skewed | a quarter of the tree | 50 K | 43 K | 5 985 | 3 548 |
| The whole benchmark | | 20.4 s | 22.5 s | | |

**A transaction shaped like a metadata-only write of an OSD**
(`BT_WORKLOAD=osd`, `--kv-osd`): 6 gets, then 3 puts and 1 delete. The
shape was traced with `bpftrace` from ceph-rust's store benchmark with
its data write turned off: keys of 88, 11, 17, 10 and 34 bytes, values of
251, 33 and 181 bytes, a log of changes for each of 32 groups.

| Run | Cache | `kv` txn/s | ceph-rust txn/s | `kv` B written / txn | ceph-rust B written / txn |
|---|---|---|---|---|---|
| Create | larger than the tree | 138 K | 193 K to 222 K | 1 510 | 1 496 |
| Overwrite, uniform | larger than the tree | 66 K | 72 K | 4 760 | 2 919 |
| Overwrite, skewed | larger than the tree | 113 K | 139 K | 1 369 | 1 872 |
| Overwrite, uniform | a quarter of the tree | 28 K | 9 K | 5 562 | 6 385 |
| Overwrite, skewed | a quarter of the tree | 52 K | 20 K | 2 798 | 3 298 |
| The whole benchmark | | 18.5 s | 37.6 s | | |

Bytes written are log and tree together. Page reads per transaction are
the same on both sides (2.3 and 0.7 to 0.8 with the small cache).

What this says:

- **With the tree in memory, ceph-rust is faster**: 1.5 to 2.5 times
  with plain puts, 1.1 to 1.6 times with the OSD shape. The create run
  shows it best: it does a transaction of three puts in about 2 µs of one
  core, where we need 5.
- **With a small cache, we are faster**: 1.2 to 1.5 times with plain
  puts, about 3 times with the OSD shape. A get or a put that misses a
  page is refused by the shard and tried again after a poll; the
  benchmark spins in between, where an OSD would park the operation. Our
  tasks wait for the page in an `await`. So part of this difference is
  how the benchmark drives the shard, not the tree.
- **ceph-rust writes fewer bytes for uniform overwrites of plain puts**
  (5.2 KiB against 9.6 KiB a transaction). Why is not looked at yet; the
  delta cap and the distance between checkpoints are the first things to
  compare.
- **The two wait in different ways.** ceph-rust's benchmark polls the
  device in a loop and never sleeps. Ours sleeps in `io_uring_enter` when
  nothing is ready, which is 37% of our CPU as kernel time. The profile
  of ceph-rust in this mode is therefore not comparable line by line.
- The create run of ceph-rust differed between the two rounds of one
  process (399 K and 532 K), so its numbers move by that much.

## 32. Closing two gaps to ceph-rust

Section 31.4 left two gaps with the tree in memory: we wrote almost
twice the bytes for uniform overwrites, and our tree was twice as large
after the create run. Three changes, one commit each.

### 32.1 Keys in rising order leave full leaves

A leaf was always split by bytes in the middle. Keys that come in rising
order (a log, ids given one after the other) only ever fill the right
half, so every leaf of such a run stayed half full: twice the pages to
cache, to write and to fold.

`page::split_point` now knows two more cases:

| The new key | Split | Why |
|---|---|---|
| Above every key of the leaf | At the end: the key gets the new page | The leaf stays full, the next keys fill the new page |
| Goes on a run that other keys follow in the same leaf, in the second half | At its place: the keys after it move, the key opens the new page | The same, when the run is not the last thing in the leaf |
| Anything else | By bytes in the middle | As before |

"Goes on a run" means the key shares at least two bytes more with the
key before it than with the key after it. This is ceph-rust's rule
(`run_end_split`). Keys in random order seldom meet it, so they still
split in the middle.

After a split at the key's place the key lies between the two pages and
may go to either. `Core::put_in` sends it to the page with more room; if
that is the right page, the separator is the key itself.

The room is counted with the prefix the page has once the key is in it
(`page::free_space_for`). A left page with a long prefix may look nearly
empty, and be too full when the key cuts that prefix. The right page always
has room: it holds at most half of the bytes, counted with the prefix of the
page before the split, which the key shares.

Tests: one run, and three runs side by side, give leaves that are over
80% full; random order still gives the density of a split in the middle;
the page test checks each case of the table. Small trees with
runs of long shared prefixes and entries near the limit equal a model.

### 32.2 A value of the same length is written in place

A put of a key that is there was a removal and an insert. The removal
leaves a hole in the page. In a full page the insert then finds no
joined free space, and moves every entry of the page to make it. With
full leaves (32.1) this happened at nearly every overwrite.

`page::set_value` writes the new value over the old one when both have
the same length, which is the common case for records of fixed size.
Other lengths go the old way.

Test: every value of a tree with full leaves is overwritten, and no page
is added.

### 32.3 The longest chains are folded before the cap is full

The cap bounds the bytes of all chains together. Folding (21.2) took the
oldest chains, at most 64 per checkpoint. Under uniform overwrites that
was far too few: each checkpoint added thousands of entries, the cap
filled, and then `settle` wrote whole every dirty leaf that found no
room, however short its chain was. A whole leaf written to free a chain
of one entry pays a page for 200 bytes of room.

Now, when the chains hold more than 75% of the cap, the leaves with the
**longest** chains are folded, until what is left is under 75% again. A
whole leaf costs one page whatever the length of its chain, so the
longest chain gives the most room for the write. The cap is then seldom
full, and the fall-back in `settle` seldom runs. The rule for the age of
delta pages is as it was.

Test: one leaf has a long chain and many leaves have short ones; when
the chains pass the mark, the next checkpoint ends the long chain, keeps
a short one, and writes a few whole leaves only.

### 32.4 Numbers

The same runs as in 31.4, on the same drive. Bytes written are log and
tree together.

**Three puts of 200-byte values:**

| Run | Cache | txn/s before | txn/s now | ceph-rust | B / txn before | B / txn now | ceph-rust |
|---|---|---|---|---|---|---|---|
| Create | larger than the tree | 206 K | 249 K | 399 K to 532 K | 2 040 | 1 568 | 1 504 |
| Overwrite, uniform | larger than the tree | 47 K | 60 K | 74 K | 9 646 | 6 230 | 5 178 |
| Overwrite, skewed | larger than the tree | 121 K | 143 K | 188 K | 2 750 | 2 155 | 2 511 |
| Overwrite, uniform | a quarter of the tree | 23 K | 23 K | 16 K | 10 824 | 5 975 | 8 798 |
| Overwrite, skewed | a quarter of the tree | 50 K | 51 K | 43 K | 5 985 | 3 181 | 3 548 |

**The OSD-shaped transaction:**

| Run | Cache | txn/s before | txn/s now | ceph-rust | B / txn before | B / txn now | ceph-rust |
|---|---|---|---|---|---|---|---|
| Create | larger than the tree | 138 K | 148 K | 193 K to 222 K | 1 510 | 1 442 | 1 496 |
| Overwrite, uniform | larger than the tree | 66 K | 84 K | 72 K | 4 760 | 2 421 | 2 919 |
| Overwrite, skewed | larger than the tree | 113 K | 119 K | 139 K | 1 369 | 1 217 | 1 872 |
| Overwrite, uniform | a quarter of the tree | 28 K | 20 K | 9 K | 5 562 | 3 905 | 6 385 |
| Overwrite, skewed | a quarter of the tree | 52 K | 41 K | 20 K | 2 798 | 2 043 | 3 298 |

- **Bytes written are now at ceph-rust's level or under it** in every run
  but uniform overwrites of plain puts (6.2 KiB against 5.2 KiB).
- **With the tree in memory, plain puts are 20% to 30% faster than
  before** (the OSD shape gains 5% to 27%), and
  ahead of ceph-rust in one run (uniform, OSD shape). ceph-rust still
  leads the others, by 1.2 to 2 times.
- **The OSD shape with a small cache got slower** (28 K to 20 K, 52 K to
  41 K), while it writes fewer bytes. Section 32.5 finds the reason and
  removes it.

### 32.5 Replaying a delta onto a full leaf

The small-cache runs of the OSD shape were slower after 32.1 to 32.3.
Two things had changed, so they were taken apart:

- "A quarter of the tree" is a quarter of a smaller tree now (15 162
  pages, before 18 306), so the cache had fewer pages. `BT_CACHE_PAGES`
  gives both builds the same cache. The new build was still slower: 21 K
  against 26 K transactions a second with 3 790 pages.
- A profile of both builds showed `page::rebuild` at 11% of the CPU in
  the new one and 1% in the old one.

The cause is the one of 32.2, in another place. When a leaf is loaded,
the entries of its chain are replayed onto it (`delta::apply`): every
changed key is removed, then the puts are inserted. In a full leaf the
first insert must move every entry to join the holes. With a small cache
nearly every transaction loads leaves, so this ran all the time.

`delta::apply` now writes a put in place in its first pass when the
value there has the same length. The check for a key that is put twice
in one list still holds for different values.

The OSD shape with a cache of 3 790 pages, transactions a second:

| Run | Before section 32 | After 32.3 | Now |
|---|---|---|---|
| Overwrite, uniform | 26 K | 21 K | 29 K |
| Overwrite, skewed | 48 K | 42 K | 49 K |

Test: two values are replayed onto a full leaf with a hole; only the
bytes of the two values change.

### 32.6 The create run, profiled alone

A create run of a million objects on each engine
(`BT_CREATE_ONLY=1 BT_OBJECTS=1000000`, `--kv --nobj 1000000`): one
transaction cost us 4.6 µs of CPU and ceph-rust 2.4 µs.

| µs per transaction | `kv` | ceph-rust |
|---|---|---|
| Kernel | 1.72 | 0.53 |
| Tree: search and insert in pages | 0.86 | 0.57 |
| Tree: descent, apply, cache | 0.38 | 0.33 |
| The log | 0.62 | 0.02 |
| `memcpy`, `memset`, `memcmp` | 0.37 | 0.35 |
| The rest | 0.65 | 0.60 |

- **The log** was one function: `Wal::check_room`, which every append
  calls, added up the blocks of all units in the ring. The sum is now
  kept as a count. The create run went from 249 K to 281 K transactions a
  second.
- **The kernel** is not one thing. We make 0.2 to 0.3 `io_uring_enter`
  calls a transaction, and we sleep in them when nothing is ready, so the
  scheduler and the wake-up are in our profile. ceph-rust's benchmark
  polls in a loop and never sleeps. Page faults for fresh buffers are in
  it too; the registered arena takes those away (`BT_ARENA_MB=256`: 365 K
  a second).
- **Search in a page** (`page::search`, `page::suffix`, `memcmp`) is a
  fifth of what is left, and the next thing to look at.

### 32.7 Where the comparison stands

Transactions a second on the same drive; ceph-rust's numbers are those
of 31.4. "Arena" is `BT_ARENA_MB=256`.

**Three puts of 200-byte values:**

| Run | Cache | 31.4 | Now | Now, arena | ceph-rust |
|---|---|---|---|---|---|
| Create | larger than the tree | 206 K | 281 K | 365 K | 399 K to 532 K |
| Overwrite, uniform | larger than the tree | 47 K | 59 K | 68 K | 74 K |
| Overwrite, skewed | larger than the tree | 121 K | 156 K | 171 K | 188 K |
| Overwrite, uniform | a quarter of the tree | 23 K | 24 K | 27 K | 16 K |
| Overwrite, skewed | a quarter of the tree | 50 K | 53 K | 60 K | 43 K |

**The OSD-shaped transaction:**

| Run | Cache | 31.4 | Now | Now, arena | ceph-rust |
|---|---|---|---|---|---|
| Create | larger than the tree | 138 K | 163 K | 185 K | 193 K to 222 K |
| Overwrite, uniform | larger than the tree | 66 K | 85 K | 92 K | 72 K |
| Overwrite, skewed | larger than the tree | 113 K | 141 K | 138 K | 139 K |
| Overwrite, uniform | a quarter of the tree | 28 K | 30 K | 32 K | 9 K |
| Overwrite, skewed | a quarter of the tree | 52 K | 49 K | 53 K | 20 K |

With the arena we are within 10% to 25% of ceph-rust on plain puts with
the tree in memory, level or ahead on the OSD shape, and ahead with a
small cache. The small-cache numbers of ceph-rust depend on how the
benchmark drives a shard after a miss (31.4), so that lead is the least
sure of these.

### 32.8 The same settings on both sides

Two settings of our benchmark did not match ceph-rust's:

| Setting | ceph-rust's benchmark | Ours so far | Like for like |
|---|---|---|---|
| Waiting for the device | Looks at it in a loop, never sleeps | Sleeps in `io_uring_enter` | `BT_POLL=1`: `UringDevice::poll` in a loop |
| Flush | None: it takes only drives that keep their writes | `sync` mode: an `fdatasync` at every durability point | `write-through` mode |
| Buffers | A registered arena | The heap | `BT_ARENA_MB=256` |

`UringDevice::poll` is new: it takes the completions that are there and
does not block, for an executor that never sleeps.

What each setting is worth, create run of plain puts, transactions a
second:

| Mode | Arena | Sleeps | Looks in a loop |
|---|---|---|---|
| `sync` | no | 281 K | |
| `sync` | yes | 365 K | 371 K |
| `write-through` | yes | 418 K | 423 K |

- **Looking in a loop gains nothing.** The benchmark is busy all the
  time and seldom sleeps, so the sleep and the wake-up were not what the
  kernel time was. The default stays the executor that sleeps.
- **The flush was the difference.** On a drive set to write-through the
  flush does nothing on the drive, but it is still a request that goes to
  the kernel and comes back at every durability point.

### 32.9 A faster compare in the search of a page

`page::search` is a binary search, and each step compared two keys as
bytes, through a call. It was a fifth of the user time of a create run.

Now the first eight bytes of the key that is looked for are taken once as
a number that sorts as the bytes do (big-endian, a short key filled with
zeros). Each step reads eight bytes of the page the same way and compares
two numbers. Only when the numbers are equal are the keys compared as
bytes: they are then the same in their first eight bytes, or differ only
by zeros at the end.

Three runs of the benchmark before and after (`write-through`, arena):
create 414 K to 440 K transactions a second, uniform overwrites 76 K to
79 K, skewed 182 K to 195 K. The runs with a small cache did not change.

Test: for random keys of 0 to 12 bytes from small alphabets (with zeros,
`0x7f`, `0x80` and `0xff`), in leaves and interior pages, the search
gives what a plain compare of the keys gives.

### 32.10 Where the comparison stands now

Like for like (32.8): `write-through`, arena, the same loop device.
ceph-rust's numbers are those of 31.4. Transactions a second:

**Three puts of 200-byte values:**

| Run | Cache | 31.4 | Now | ceph-rust |
|---|---|---|---|---|
| Create | larger than the tree | 206 K | 440 K | 399 K to 532 K |
| Overwrite, uniform | larger than the tree | 47 K | 79 K | 74 K |
| Overwrite, skewed | larger than the tree | 121 K | 195 K | 188 K |
| Overwrite, uniform | a quarter of the tree | 23 K | 26 K | 16 K |
| Overwrite, skewed | a quarter of the tree | 50 K | 59 K | 43 K |

**The OSD-shaped transaction:**

| Run | Cache | 31.4 | Now | ceph-rust |
|---|---|---|---|---|
| Create | larger than the tree | 138 K | 236 K | 193 K to 222 K |
| Overwrite, uniform | larger than the tree | 66 K | 98 K | 72 K |
| Overwrite, skewed | larger than the tree | 113 K | 162 K | 139 K |
| Overwrite, uniform | a quarter of the tree | 28 K | 33 K | 9 K |
| Overwrite, skewed | a quarter of the tree | 52 K | 55 K | 20 K |

The numbers of 31.4 were taken in `sync` mode without the arena, so the
first column is not only the code of that day. The plain-put rows are the
mean of three runs; the OSD rows are one run.

We are now level with ceph-rust on plain puts with the tree in memory,
and ahead in the other runs. The lead with a small cache is the least
sure, as said in 31.4. On the raw drive, without the loop device, the
plain-put runs give the same numbers (create 444 K).

## 33. `Tree::check` on a tree that is on the device

`Core::check` walks the tree in memory and stops at the first page that
is not there. `Tree::check` loaded that page and started the walk again
from the root. On a tree that is mostly on the device that is one walk
for every page: 500 s for the tree of the benchmark, which is why the
benchmark stopped calling it (section 27).

Now the tree is brought in first, level by level. `Core::absent` lists
the pages that are not in memory while their parent is; `Tree::check`
reads them all, 32 at a time, and asks again, once for each level. The
walk that checks then finds every page. It still loads a page it misses,
because a call that ran meanwhile may have changed the tree.

Test: a tree of over 3 000 pages and three levels is checked after a
reopen. Each page is read once, and it takes 0.2 s where it took 11 s.

## 34. The freeze step, again (17f)

Section 22.3 left the freeze at 57 ms. Since then the checksum got the
CPU's instructions (31.1), which took most of the packing time. Timed
again on the machine of section 31, in the benchmark on the simulated
device, a usual freeze took 10 to 14 ms and the longest 25 ms:

| Part of the freeze | Usual time | What it does |
|---|---|---|
| Settle | 5 to 7 ms | For each dirty leaf: back to its base address, or stay to be written whole |
| Clean delta pages | 2 to 3 ms | Take the live chains out of the emptiest delta pages |
| Pack | 2 to 6 ms | Copy the entries into delta pages, sum them, write the directory |
| The rest | 1 ms | The order of the pages to write, the copy of the bitmap (no copy since section 36.5) |

### 34.1 Cleaning looks only at the chains it needs

`clean_delta_pages` picks at most 16 delta pages, and then went through
**every** chain in memory, about 20 000, to find those with an entry in
a picked page.

Now `Core::dbases` keeps, for each delta page, the addresses of the leaf
versions with an entry in it. It is filled where an entry joins a chain
and dropped with its delta page. An address may stay in a list after its
chain is gone; cleaning then finds no chain, or a chain with no entry in
that page, and passes on. Debug builds check after each cleaning that no
chain with an entry in a picked page was missed.

Cleaning now takes 0.3 to 1 ms.

### 34.2 Delta pages are planned in the freeze and filled later

The freeze must decide which entries exist and where they go, because
the bitmap of the checkpoint is taken there. It need not copy their
bytes.

```
 freeze (one step)                       while the checkpoint writes
 for each delta page:                    for 32 delta pages at a time:
   which entries go into it (by size)      copy its entries into a buffer
   give it an address                      sum it, note the checksum
   add each entry to its chain             write it
 give the directory its addresses        then the directory, with the checksums
```

| Rule | Why it is safe |
|---|---|
| The addresses are given in the freeze | The bitmap of the checkpoint has them, as before |
| The bytes of an entry are taken from its chain when the page is filled | A chain keeps the changes of each entry in memory, and loses entries only when a checkpoint ends or in the next freeze. One checkpoint runs at a time |
| The directory is built after the last delta page | It holds their checksums. Its addresses are known in the freeze, because their number follows from the number of delta pages |
| The root slot is written after all of them | It names the head of the directory, which is known by then |

The order of the writes on the device is the same as before, so the
crash tests of sections 20 and 21 cover it unchanged.

### 34.3 Where the freeze is now

The same benchmark, the same machine, one run of each workload:

| | Before | Now |
|---|---|---|
| A usual freeze | 10 to 14 ms | 8 to 9 ms |
| The longest freeze | 25 ms | 20 ms |
| Settle, usual | 5 to 7 ms | 6 ms |
| Clean | 2 to 3 ms | 0.3 to 1 ms |
| Pack, now plan | 2 to 6 ms | 1 to 2 ms |

**The aim of 17f is met for the usual freeze and not for the longest.**
What is left is settling: 0.6 µs for each dirty leaf, most of it waiting
for memory (the leaf's frame, the map of addresses twice, the retired
set, the chain, the parent). A freeze with 18 000 dirty leaves takes over
10 ms whatever else is done. Two ways are open, and neither is small:

- give a dirty leaf a new address only when the freeze decides to write
  it whole, so that the leaves that get a delta entry, which are most,
  need no flip at all;
- bound the dirty leaves of one checkpoint, by making a commit wait
  earlier.

## 35. Five changes from a profile on NVMe

A profile of each run of the benchmark, taken on its own with call
stacks, on a Samsung 9100 PRO set to write-through (the machine and
the settings of 32.10: `write-through`, arena, 64 tasks, one core; here
with a million commits in each measured run, `BT_UPDATES=1000000`). Each row of the table is
one thing the profile showed and what was done about it. No format
changed.

| What the profile showed | Share | The change |
|---|---|---|
| Every put went down the tree twice: once to see that its pages are in memory, once to change them | 15% of an in-cache run was the search of interior pages | The prepare phase keeps each way it found. The apply phase goes that way again while the shape of the tree is the one it was found in |
| Every request called the kernel in the poll that started it | 18% to 25% was the kernel | That poll no longer calls the kernel. The requests of all tasks that run before the executor waits go to it in one call |
| A delta entry was built in a vector that grew as it was filled | 5% in `malloc` and `realloc` | It is built in a buffer the core keeps, and copied once at its size |
| The queue of chains to fold asked for the age of every chain, a look-up the order by length does not use | 12% with a small cache, where there are a hundred freezes a second | The order by length looks at each chain and at nothing else |
| A buffer was cleared and then filled by a read | 4% with a small cache | `Device::alloc_for_read`: a buffer whose content is not defined. `uring` hands a piece of its arena out again without clearing it |

### 35.1 The way of the prepare phase is used again

`Core::apply` has two phases (section 5). Both went from the root to the
leaf of every key. Nothing changes between the two, so the second
descent found what the first had found.

```
 prepare:  for each put and delete:  locate(key)  ->  keep the path (the interior pages and the entry
                                                      followed in each) and the leaf
 apply:    for each put and delete:  shape of the tree as it was?   yes -> take the kept path
                                                                    no  -> locate(key) again
```

`Core::shape` counts the changes of the tree's shape: a page added or
dropped, and a range delete, which removes entries of interior pages.
A page that gets a new address when it is first changed keeps its
frame, so a kept path stays right across that. After the first split
of a batch the rest of its operations go down again; overwrites and
most inserts never get there.

Test: one batch of 2 000 operations that splits leaves and interior
pages many times, and deletes and overwrites between the splits, equals
the model, also after a restart.

### 35.2 One call to the kernel for the requests of a round

`UringDevice` called `io_uring_enter` in every poll of a request,
the first one included. With 64 tasks that is one call for each page
read and each log write.

Now the poll that puts a request in the ring returns without the call.
The request goes to the kernel with the next call that is made anyway:
`UringDevice::wait`, which an executor calls when no task can run;
`UringDevice::poll`; or the next poll of any request, so an executor
that only polls in a loop still works. `UringDevice::kernel_calls`
counts the calls.

Test: sixteen writes are started and no call is made; one `wait` makes
one call; all sixteen complete and read back.

This was the largest of the five: uniform overwrites in the cache went
from 85 K to 105 K transactions a second with it.

### 35.3 A queue that was kept, and was worse

The first try for the fold queue kept it across freezes, so that it was
seldom built. That saved the time and lost more: a queue that is a few
freezes old names chains that are no longer the longest. Folding those
frees less room for each leaf that is read and written, so more leaves
are folded. Page reads went from 2.31 to 2.61 for each update and the
run with a small cache from 28 K to 23 K. The queue is built for every
freeze again, only cheaper.

### 35.4 Numbers

Transactions a second, the mean of two runs before and three after.
Bytes written and page reads for each update did not change.

**Three puts of 200-byte values:**

| Run | Cache | Before | After | |
|---|---|---|---|---|
| Create | larger than the tree | 456 K | 502 K | +10% |
| Overwrite, uniform | larger than the tree | 80 K | 104 K | +30% |
| Overwrite, skewed | larger than the tree | 210 K | 229 K | +9% |
| Overwrite, uniform | a quarter of the tree | 28 K | 33 K | +17% |
| Overwrite, skewed | a quarter of the tree | 66 K | 76 K | +16% |

**The OSD-shaped transaction** (one run each):

| Run | Cache | Before | After | |
|---|---|---|---|---|
| Create | larger than the tree | 236 K | 255 K | +8% |
| Overwrite, uniform | larger than the tree | 104 K | 112 K | +8% |
| Overwrite, skewed | larger than the tree | 163 K | 175 K | +7% |
| Overwrite, uniform | a quarter of the tree | 35 K | 40 K | +14% |
| Overwrite, skewed | a quarter of the tree | 60 K | 69 K | +15% |

### 35.5 The page size and the delta cap, measured

The same benchmark with other settings (`BT_PAGE_SIZE` is new in the
benchmark; the cache keeps its size in bytes). After the changes above,
one run each; tree bytes for each update in brackets.

| Pages | Delta cap | Create | Uniform, in cache | Skewed, in cache | Uniform, quarter cache | Skewed, quarter cache |
|---|---|---|---|---|---|---|
| 4 KiB | 64 MiB | 459 K | 84 K (2088) | 194 K (577) | 32 K (3000) | 69 K (1484) |
| 8 KiB | 16 MiB | 504 K | 105 K (5912) | 231 K (1027) | 33 K (5275) | 76 K (2444) |
| 8 KiB | 64 MiB | 502 K | 94 K (2097) | 223 K (579) | 30 K (3098) | 69 K (1702) |
| 16 KiB | 64 MiB | 547 K | 107 K (2140) | 251 K (579) | 28 K (3261) | 72 K (1854) |

- **A larger cap writes far fewer bytes**: 2.1 KiB against 5.9 KiB for a
  uniform overwrite in the cache. A cap of 256 MiB writes the same as
  64 MiB: the chains of this tree do not grow past 34 MiB.
- **It is no longer faster.** Before the changes of this section the
  cap of 64 MiB was also 10% faster (87 K against 79 K). Now it is 10%
  slower (94 K against 105 K): the time that the bytes cost is gone, and
  the larger set of chains costs more to settle and fold. The cap is a
  choice between bytes on the drive and transactions a second.
- **Large pages are faster when the tree is in the cache**, and small
  pages are not. Papers measure 4 KiB as the best page for NVMe, for
  engines that wait for the drive. This engine waits for its one core:
  fewer, larger pages mean fewer pages to settle, fold and look up.
- **With a small cache the page size hardly matters** for the rate, and
  4 KiB pages write the fewest bytes.

What the research behind this section found, and what it proposes for
the format, is in [`improvements.md`](improvements.md).

## 36. Format 2

The format was broken once, on purpose and early, so that later changes
need not break it. Stores of the formats before are not read: there are
none to keep.

| Part | Before | Now | Section |
|---|---|---|---|
| Bitmap | Written whole at every checkpoint | A list of what changed; the whole bitmap when the lists are as long | 36.1 |
| Bitmap in memory | Copied at every freeze | The words that changed are kept; nothing is copied or compared | 36.5 |
| Root slot | Version 2, 84 bytes | Version 3, 128 bytes: the change lists, a word of feature bits, room | 36.2 |
| Superblock | Version 1, 40 bytes, one copy | Version 2 (now 3, for the copies of the root slots: section 8.1), 128 bytes, in blocks 0 and 1: three words of feature bits, where the log and the tree start, room | 36.3 |

### 36.1 The bitmap is written as change lists

**Why.** The bitmap has one bit for each page of the device, so writing
it whole costs by the size of the device, not by what changed:

| Tree area, 8 KiB pages | Bitmap | Written at every checkpoint, before |
|---|---|---|
| 2 GiB (the benchmark) | 31 KiB | 4 pages |
| 256 GiB | 4 MiB | 514 pages |
| 1 TiB | 16 MiB | 2 056 pages |

A checkpoint that changed ten pages wrote all of them.

**What is on the device.**

```
 root slot --> whole bitmap:  page -> page -> ... -> page          as some checkpoint wrote it
          \
           --> change lists:  list n -> list n-1 -> ... -> list 1  one for each checkpoint since

 the bitmap of the slot  =  the whole bitmap, with the bits of every run in every list turned over
```

| Item | Rule |
|---|---|
| A run | 8 bytes: the first page in the low 48 bits, the count less one in the high 16 |
| What a run means | "These bits are the other way round now". Not "taken" or "freed": so the lists can be applied in any order, and a list is the plain difference of two bitmaps |
| A list | The runs where the bitmap of this checkpoint differs from the bitmap of the one before. Its pages are in use, so they are in it too |
| Pages | The page format of the bitmap chain. The last page of a new list names the first page of the list before it |
| A list or the whole bitmap? | A list, if all lists together then take no more pages than the bitmap. Else the whole bitmap, and the old bitmap and every list are given up |

```mermaid
flowchart TD
    c["a checkpoint is ready to save its free space"] --> changed{"any bit changed?"}
    changed -- no --> none([nothing is written])
    changed -- yes --> first{"is there a whole bitmap<br/>on the device yet?"}
    first -- no --> whole
    first -- yes --> fits{"pages of all lists so far<br/>+ pages of the new list<br/><= pages of the bitmap?"}
    fits -- yes --> list["write the new list;<br/>its last page names the list before it"]
    fits -- no --> whole["write the whole bitmap;<br/>the old bitmap and every list are given up"]
```

| Bound | Value |
|---|---|
| A checkpoint writes | At most as many pages as the bitmap has |
| Open reads | At most twice the pages of the bitmap. No walk of the tree |
| Memory | One more copy of the bitmap: as the latest checkpoint left it (`Core::saved`) |
| Work in a checkpoint | Follows the words of the bitmap that changed (section 36.5). At first the two bitmaps were compared word by word |

New pages get addresses one after the other, so they make few runs. The
pages a checkpoint gives up lie anywhere, and make about one run each.
A checkpoint that writes `n` pages has a list of roughly `n` runs: 8
bytes for each 8 KiB page written.

**Two other ways, not taken.**

| Way | Why not |
|---|---|
| Write only the bitmap pages with a changed bit | One bitmap page covers 510 MiB. The pages given up lie anywhere, so most bitmap pages change at every checkpoint |
| Write nothing, and build the bitmap at open from the tree | Open then reads the whole tree. A storage daemon must be back fast after a crash |

No setting chooses between a list and the whole bitmap: the rule above
takes whichever is smaller over time.

Tests: the runs between two random bitmaps turn one into the other; a
run past the last page changes nothing; forty checkpoints of a tree
whose bitmap has three pages write lists and, in between, whole bitmaps,
and after each one a restart finds the bitmap of the tree in memory
(`check` counts every page in use); a damaged list page is `Corrupt` at
open, and so is a slot with more list pages than bitmap pages, a list
that frees a page of the bitmap, and a page in two chains. The crash tests cover it as they cover every write of a
checkpoint.

### 36.2 Root slot, version 3

| Offset | Field | New |
|---|---|---|
| 0 | `crc`, `magic`, `version` 3, `page_size`, `seq` | |
| 24 | `incompat` | Yes |
| 32 | `root`, `height`, `pages` | Moved |
| 56 | Bitmap chain: address, checksum, pages | Moved |
| 72 | Change list chain: address, checksum, pages | Yes |
| 88 | Delta directory chain: address, checksum, pages | Moved |
| 104 | `meta_len`, then zero up to 128 | Room is new |
| 128 | `meta` | |

`incompat` has one bit for each feature of the tree's format that a
reader must know. A slot with a bit this code does not know is not a
slot it can use, like a slot of another version. No bit is defined. A
change such as "a reference counts units" or "a page header has flags"
will be a bit here, and old code will refuse the store instead of
reading it wrong.

The tree keeps its own word because it does not know the superblock:
that belongs to `kv` (section 36.3).

Tests: slots of versions 1, 2 and 4 and slots with a feature bit are
refused; the room after the header is not looked at.

### 36.3 Superblock, version 2

The fields are in [`disk-format.md`](disk-format.md) section 3. What
changed, and why:

| Change | Why | Seen in |
|---|---|---|
| Three words of feature bits: `compat`, `ro_compat`, `incompat` | One version number can only say "newer". A bit says which change, and its word says what old code may still do | ext4, XFS, btrfs |
| `header_len`, and zero bytes up to 128 | A field can be added without moving the others. The checksum covers the length the superblock states | |
| A copy in block 1 | Block 0 was the one block whose loss lost the store. The copy is at a fixed early block, so it need not move if the store grows | Every file system keeps more than one |
| `log_start`, `log_blocks`, `tree_start` | The store says where its parts are. Open takes them from the superblock, not from arithmetic on the `Config` | |
| `block_size`, `checksum_type` | The store says what it was made with | |

| A bit this code does not know, in | Open |
|---|---|
| `compat` | Goes on |
| `ro_compat` | Refused: there is no read-only open yet |
| `incompat` | Refused |

No bit is defined, and no field is written "for later" with a value
that readers must then carry for ever: spare bytes are zero and mean
nothing.

```
 create:  ... log, tree, two checkpoints ...   then block 1, sync, block 0, sync
 open:    quiesce, sync, then: block 0 whole (magic, checksum)?   yes -> use it      no, or not readable -> block 1
          then: version, feature bits, checksum type, the caller's Config, places inside the device
```

A block 0 that is whole but says another version or an unknown feature
is refused even when block 1 would pass: the copy is there for damage.

**Not done, and why it can wait.** The research also proposed a count
of units in every reference and a flags byte in every page header.
Neither has a use yet, and each would be read by nobody today. With the
feature bits they are no longer a reason to break the format now: the
change that needs one sets a bit.

Tests: block 1 equals block 0; with either damaged the store opens, with
both it is not a store; an unknown bit in `compat` opens, in the other
two words it is refused; a longer `header_len` opens; another version or
checksum type is refused; places outside the device or over each other
are refused without a panic.

### 36.4 Numbers

The benchmark of section 35.4 (three puts of 200-byte values, 64 tasks,
write-through, a million commits in each run), on the same drive, with
the device of the store set to 256 GiB (`BT_STORE_GB`, new in the
benchmark). The data is the same as on 2 GiB; only the bitmap grows,
from 4 pages to 514. One run each. "Before" is the commit before the
change lists.

**Tree bytes written for each update:**

| Run | Cache | Before | After | |
|---|---|---|---|---|
| Create | larger than the tree | 913 | 808 | -12% |
| Overwrite, uniform | larger than the tree | 6 098 | 5 930 | -3% |
| Overwrite, skewed | larger than the tree | 1 124 | 1 059 | -6% |
| Overwrite, uniform | a quarter of the tree | 10 172 | 5 250 | -48% |
| Overwrite, skewed | a quarter of the tree | 4 520 | 2 456 | -46% |

**Transactions a second:**

| Run | Cache | Before | After |
|---|---|---|---|
| Create | larger than the tree | 468 K | 489 K |
| Overwrite, uniform | larger than the tree | 105 K | 101 K |
| Overwrite, skewed | larger than the tree | 227 K | 226 K |
| Overwrite, uniform | a quarter of the tree | 29 K | 31 K |
| Overwrite, skewed | a quarter of the tree | 67 K | 71 K |

- **With a small cache the bytes are halved.** There a checkpoint comes
  a hundred times a second and each one wrote 4 MiB of bitmap. Now the
  bytes for each update are those of the store of 2 GiB (5 256 and
  2 433): the size of the device no longer shows in what is written.
- **With the tree in the cache little changes**: checkpoints are few,
  so the bitmap was a small part.
- **The rate gains less than the bytes**, 6% with a small cache. This
  engine waits for its one core, not for the drive.
- **On 2 GiB nothing changed**, rate and bytes, within the noise of one
  run (33 K and 32 K, 76 K and 76 K; 5 276 and 5 256 bytes).

**What still grows with the device.** The rate on 256 GiB stays a
little under the rate on 2 GiB (31 K against 32 K, 71 K against 76 K).
Each freeze copies the bitmap in memory, as before, and each checkpoint
now also compares two of them: 4 MiB each, a hundred times a second.
Keeping the words that changed since the last checkpoint, in place of
the copy and the comparison, takes that away: section 36.5.

### 36.5 The words that changed are kept

After 36.1 the bytes written no longer grew with the device, but the
work in memory did:

| Step | Work, for each checkpoint | On 256 GiB |
|---|---|---|
| The freeze copied the bitmap (so since section 8) | The whole bitmap | 4 MiB |
| The checkpoint compared its copy with the bitmap of the one before | Two whole bitmaps | 8 MiB |

With a small cache there are a hundred checkpoints a second.

Now the bitmap notes each word that changes, once, in a list
(`Bitmap::take_changed`; one mark bit for each word keeps a word from
being listed twice). A checkpoint's bitmap is not a copy any more. It
is `Changes`: the bitmap of the checkpoint before, plus the words that
differ.

```
 set, clear, alloc:   change the word, note its index if it is not noted yet

 freeze:              take the noted words, as they are now        (no copy of the bitmap)
 checkpoint:          clear the retired pages and set its own pages, in those words;
                      a word that was not noted is taken from the bitmap of the checkpoint before
                      the runs of the change list = those words XOR the same words before
 root slot durable:   write those words into the bitmap of the checkpoint before   (`Core::saved`)
```

| Point | Detail |
|---|---|
| Why the noted words are enough | Every change of the bitmap goes through `set` and `clear`. A word that is not noted is as the latest checkpoint left it |
| A word that changed and changed back | Is noted, and adds no run |
| A checkpoint with nothing to write | Leaves the noted words in place for the next one |
| The whole bitmap, when it is due | Built from the bitmap before and those words. That is the size of the bitmap, as the write is |
| The format | Not touched. The same lists are written |

Test: thirty rounds of random takes, frees and retired pages on maps
from 1 to 300 000 pages; in each round the runs, the bytes and the
bitmap that come from the changed words equal those of a full copy
compared word by word.

The benchmark of 36.4 on 256 GiB, cache a quarter of the tree, one run
each:

| Run | Compare (36.1) | Changed words | The store of 2 GiB |
|---|---|---|---|
| Overwrite, uniform | 30 K | 33 K | 32 K to 33 K |
| Overwrite, skewed | 71 K | 76 K | 76 K |
| Longest freeze | 13.6 ms | 8.6 ms | |

The size of the device no longer shows in the rate. Bytes written are
the same. With the tree in the cache nothing changed (103 K and 227 K).

## 37. The page module, written again

`page.rs` was the one file whose shape followed the page of ceph-rust
closely: the layout comment, the names of the header fields, the helper
that places a slot. It is written again here from the format, and the
magic of a tree page is now the bytes `BT`. Two things changed in
behaviour on the way (37.1 and 37.2).

| Change | Detail |
|---|---|
| Header fields have names | `page::field` holds every offset. No function reads `p[7]` or writes offset 12 by number |
| Magic | `0x5442`, the bytes `BT`, like the start of every other magic. A page with the old magic is not read (`disk-format.md` 10.1) |
| An entry is written in one call | `put_leaf` and `put_child` write the lengths, the key and the value or child one after the other |
| Search of an interior page | Leaves out the bytes its keys share (37.1) |
| Remove | The bytes of the lowest entry go back to the gap (37.2) |

### 37.1 The search leaves out what the keys of an interior page share

The compare of section 32.9 decides a step by the first eight bytes of
the two keys. A leaf stores the shared start of its keys once, so those
eight bytes differ. An interior page stores whole keys: with keys like
`obj/0000...` the first eight bytes are the same in every entry, and
each step falls back to a compare of bytes.

```
 keys of the page:   ""   obj/00000117   obj/00000291   ...   obj/00000964
                          '--------- share "obj/00000" ---------'
 search for obj/00000500:   it starts with "obj/00000" too
                            -> compare from byte 9 on, in the entries 1 to n-1
```

| Point | Rule |
|---|---|
| What is shared | What the second and the last key share. The keys are sorted, so every key between them shares it |
| The first key | Left out: it is often empty. If the search ends below the second key, one compare with the first key gives the answer |
| The key does not start with the shared bytes | The search runs as before, over all entries |
| Fewer than three entries | As before |
| The format | Not touched |

One search, in a loop over 4096 keys in random order, half of them in
the page (8 KiB pages, best of 25 rounds):

| Page | Before | After |
|---|---|---|
| Interior, 203 keys that share 15 bytes | 64 ns | 52 ns |
| Interior, 203 keys that share nothing | 41 ns | 42 ns |
| Leaf, 37 entries with values of 200 bytes | 26 ns | 26 ns |
| Leaf, 354 entries with values of 8 bytes | 46 ns | 47 ns |

Two other forms were measured and dropped. The binary search of the
standard library does not stop at a hit and took 38 ns where the loop
takes 30 ns on the first leaf. A search of the numbers alone, without a
branch, followed by a compare of bytes, was no faster on leaves and
slower on interior pages.

Test: the search of interior pages of 1 to 50 entries, with an empty
first key and with first keys that share some, all or none of the shared
bytes, equals a search that goes through the keys one by one.

### 37.2 Remove gives the bytes of the lowest entry back

A removed entry left a hole, always. An insert that needed the hole then
moved all entries together. Now, if the removed entry is the lowest of
the heap, the heap just starts higher.

The lowest entry is the one put last. So a value that is written again
with another length is the lowest from its second write on: each write
uses the bytes of the one before, and the page is left with one hole.
(A value of the same length is written in place and never gets here.)

Test: a value written a thousand times with other lengths leaves one
hole, and the entries are never moved together.

### 37.3 Numbers

`bench_uring` on the drive of section 31 (`write-through`, 64 tasks,
arena), two runs before and two after, in turn:

| Run | Cache | Before | After |
|---|---|---|---|
| Overwrite, uniform | larger than the tree | 103 K, 102 K | 102 K, 102 K |
| Overwrite, skewed | larger than the tree | 222 K, 225 K | 229 K, 225 K |
| Overwrite, uniform | a quarter of the tree | 32 K, 33 K | 33 K, 33 K |
| Overwrite, skewed | a quarter of the tree | 74 K, 76 K | 76 K, 77 K |
| OSD workload, uniform | larger than the tree | 112 K, 111 K | 113 K, 114 K |
| OSD workload, skewed | a quarter of the tree | 69 K, 68 K | 69 K, 69 K |
| Create of 1 M objects, six runs | | 430 K to 436 K | 427 K to 434 K |

Nothing moves outside the spread of the runs, and the bytes written are
the same. The tree of the benchmark has two levels and values of one
length, so neither change has much to do in it. The gain of 37.1 is for
deeper trees with long shared keys; that of 37.2 for values that change
their length.

## 38. The shares that start a checkpoint are settings

`Store::run` started a checkpoint when half of the log ring was in use,
or when an eighth of the cache was dirty pages. Both numbers were fixed.
They are now two fields of `Config`:

| Field | Range | Usual value | Was |
|---|---|---|---|
| `checkpoint_log_percent` | 1 to 100 | `Config::LOG_SHARE`, 50 | 50 |
| `checkpoint_dirty_percent` | 1 to 50 | `Config::DIRTY_SHARE`, 25 | 12.5 |

A value outside its range is `BadConfig` at create and at open. Neither
is stored on the device. At half the cache dirty a commit waits for a
checkpoint in any case (15.2), which is why the second ends at 50.

### 38.1 What the two shares do

`bench_uring` on the raw drive of section 31 (`write-through`, 64 tasks,
arena, 1 M updates of three puts). The tree is in the cache: 19 705
pages in a cache of 65 536.

| Log | Dirty share | Uniform txn/s | Uniform tree B/txn | Skewed txn/s | Skewed tree B/txn | Longest freeze |
|---|---|---|---|---|---|---|
| 64 MiB | 1/8 | 105 K, 106 K | 5 900 | 227 K, 231 K | 1 065 | 21 ms |
| 64 MiB | 1/4 | 110 K, 110 K | 5 670 | 228 K, 228 K | 1 080 | 21 to 24 ms |
| 64 MiB | 1/3 | 155 K | 2 545 | 228 K | 1 080 | 28 ms |
| 256 MiB | 1/8 | 104 K | 5 920 | 258 K | 393 | 48 ms |
| 1 GiB | 1/8 | 105 K | 5 990 | 270 K | 158 | 83 ms |
| 1 GiB | 1/3 | 205 K | 322 | 283 K | 158 | 76 ms |

The share is a whole percent in the code. In this table 1/8 is the
fixed share from before this section, 1/4 is 25 and 1/3 is 33.

With a cache of a quarter of the tree no row moved: 32 K to 33 K and
75 K to 76 K transactions a second, about 5 250 and 2 440 tree bytes,
whatever the log and the share.

| What the numbers say | Detail |
|---|---|
| Uniform overwrites meet the dirty share first | Keys spread over all leaves make pages dirty fast: an eighth of the cache after about 3 600 transactions, long before the log is half full |
| A dirty leaf costs 2.6 to 5.7 KiB in its checkpoint, not the 230 bytes of its change | The chains of 19 705 leaves do not fit the delta cap of 16 MiB, so most leaves are written whole |
| So the bytes for each transaction are dirty pages × that cost ÷ transactions in the checkpoint | Twice the share is twice the pages and about three times the transactions: 5 900 B to 5 670 B, and 5% more transactions |
| The step at a third is not the share | A third of this cache is 21 845 pages, more than the tree has. The share is then never reached and the log starts the checkpoints, about 44 000 transactions apart. All leaves are dirty by then, and more transactions add no page |
| Skewed overwrites meet the log first | Few pages are dirty. A larger log lets more changes of one leaf go into one checkpoint |
| A larger log costs | Recovery replays up to the share of the log in use; the freeze grows from 21 ms to about 80 ms |

### 38.2 The usual values

`DIRTY_SHARE` is a quarter now: 5% more uniform overwrites with the tree
in the cache, the same freeze, and nothing changed with a small cache.
`LOG_SHARE` and the log of the benchmark stay as they were: what a
larger log buys, it buys with recovery time, and that is for the caller
to choose.

What would cut the bytes of uniform overwrites most is not a share. It
is the cost of a dirty leaf: a larger delta cap (section 22), or fewer
leaves written whole.

Test: a load that uses a part of the log and makes a part of the cache
dirty starts a checkpoint with a low share of either, and not with high
shares of both; shares outside their range are refused at create and at
open.

The benchmark takes `BT_LOG_MB`, `BT_CKPT_SECS`, `BT_CKPT_LOG_PCT` and
`BT_CKPT_DIRTY_PCT`.

## 39. One crate, and what it makes public

The four layers are modules of one crate, `btree-kv` (section 1, and
`plan.md` section 2). Inside one crate, an item that `kv` needs from
`tree` can be `pub(crate)`. So the public API is only what a caller of
the store uses, and only that is a promise once the crate is published.

### 39.1 The paths

| Path | Public | What is there |
|---|---|---|
| `btree_kv::{Store, Config, Error, Result, WriteBatch, ScanCursor, Stats, Lsn}` | Yes | The store and the types of its calls |
| `btree_kv::io` | Yes | `Device`, `Clock`, `IoBuf`, `Geometry`, `IoResult`, `Error`, `Result`, `file::FileDevice` |
| `btree_kv::sim` | Yes | The simulated device, clock and executor: the module `io::sim` |
| `btree_kv::uring` | With the feature `uring` | `UringDevice` |
| `kv`, `tree`, `wal` | No | |

`Slice`, `Event`, `crc32c` and `file::fill` of `io` are for the layers
above, so they are `pub(crate)`. Methods of the tree and the log that
only tests call are `#[cfg(test)]`. `WriteBatch` keeps `as_bytes`, whose length is the size
of the batch; `into_bytes` and `ops` are for the store only.

A re-export at the root is one more way for a lower layer to name a
higher one: `crate::Error` in `tree` is `kv::Error`, and it compiles.
`tests/layers.rs` reads the re-exports of `lib.rs`, and counts a path
from the crate root as naming the layer its item comes from. A chain of
`super::` that climbs to the root counts as `crate::`, and a `use` over
several lines is read as one.

### 39.2 One error type

`Error` was `Tree(tree::Error)`, `Log(wal::Error)` and four variants of
its own, so a caller had to know the layers to match it. It is now one
flat enum, with a variant for each thing a caller can act on:

| Inside | `Error` |
|---|---|
| tree: `KeyTooLong`, `EntryTooLarge`, `BatchTooLarge`, `NoSpace`, `Corrupt`, `Io`, `BadConfig`, `Poisoned` | The same name |
| tree: `BadBatch` at a commit | `BadBatch`: a put inside an earlier range delete of the batch, or two range deletes that overlap |
| tree: `BadBatch` in replay | `Corrupt`: the record was a good batch when it was logged |
| tree: `BatchTooLarge` in replay | `BadConfig`: the cache is smaller than when the batch was committed (section 40) |
| log: `Full` | `LogFull`: the batch does not fit even after a checkpoint |
| log: `TooLarge` | `BatchTooLarge` |
| log: `BadDevice` | `BadConfig` |
| log: `Io` | `Io` |

The enums inside stay. Each layer reports in its own words, and only
`kv` turns them into `Error`.

### 39.3 Room to grow

`Error`, `io::Error`, `Config` and `Stats` are `#[non_exhaustive]`: a
minor release may add a variant or a field. Outside the crate, a `match`
on an error needs a `_` arm, and a `Config` starts from
`Config::default()`:

| Field | Default |
|---|---|
| `page_size` | 8192 |
| `cache_pages` | 1024 |
| `delta_cap` | 16 MiB |
| `log_blocks` | 1024 |
| `id` | 1; set your own for each format of a device |
| `checkpoint_interval` | 5 s |
| `checkpoint_log_percent` | `Config::LOG_SHARE`, 50 |
| `checkpoint_dirty_percent` | `Config::DIRTY_SHARE`, 25 |

These are the values of the first program in `getting-started.md`.

Test: a batch that breaks a rule of batches fails with `BadBatch`,
changes nothing and is not logged; each error inside maps as in the
table of 39.2; `tests/uring.rs` and `tests/budget.rs` use only the paths
at the root.

## 40. Two errors at open

Both were found by a review of section 39.

### 40.1 A store formatted again with the same id

Replay of a new store starts at `Position::START`: block 0 of the ring,
LSN 1, previous checksum 0. `Wal::create` wrote nothing. So when a store
was formatted again with the same `id` and opened before its first
commit, the first unit of the old log matched, and its records came
back. With `Config::default()` every store has `id` 1, which made this
likely.

| Step of `Store::create` | Now |
|---|---|
| 0. The checks | `Tree::check_create` and `Wal::check_create` refuse a bad `Config` or device before the first write, so an older store stays whole |
| 1. An older superblock | Block 0 and its copy are written with zeroes, then a sync. A crash before that leaves the older store as it was. After it there is no store until step 3 |
| 1a. The log | `Wal::create` writes block 0 of the ring with zeroes and syncs |
| 1b. The rest of the ring | Written with zeroes; the first sync of the tree covers that |
| 2. The tree | Its first checkpoint, then the store's: "nothing to replay" |
| 3. The superblock | Its copy, then block 0, each with a sync |

For replay, block 0 is the only one to clear. Every later unit must carry
the checksum of the unit before it, and a unit of the old log does not
carry the checksum of a unit of the new one. The `id` stays: it is a
second guard, and the one that tells logs apart in the middle of the
ring. The rest of the ring is cleared for the search after a damaged root
slot (section 10.4), which does not follow the chain: an old unit would
look like a lost one.

### 40.2 A log that a smaller cache cannot replay

`cache_pages` may change from one open to the next. A batch that touched
more pages than half of a smaller cache was committed with the larger
one; replay with the smaller one is refused with `BatchTooLarge`, whose
advice ("make it smaller") the caller cannot follow for a batch already
in the log. In replay it is now `BadConfig`, saying the cache is too
small to replay the log. Opening with the earlier cache works.

Test: a store created again with the same id has none of the old
store's records, both in the log alone and in the store; a log written
with a large cache and opened with 64 pages is `BadConfig`, and opens
with the cache it was written with.

## 41. What goes to crates.io

The crate sits at the root of the repository (`plan.md` section 2).
What a release uploads, and what tells a user about it:

| Item | Where | Why |
|---|---|---|
| The package | `include` in `Cargo.toml`: `src/`, `tests/`, `examples/`, `README.md`, `CHANGELOG.md`, the licenses. Not the TLA+ models (`src/*/model/`) | `docs/` holds diagrams and plans; nothing builds from them, nor from the models |
| Crate docs | `README.md`, which `lib.rs` includes with `include_str!`, then a table of paths and one of the layers | One text for GitHub, crates.io and docs.rs. Its example is a doctest, so `cargo test` keeps it compiling. Its links are absolute: relative ones break on docs.rs |
| docs.rs | `all-features = true`, one Linux target | It documents `uring` too |
| Versions | `CHANGELOG.md`, with a `Format:` line for each release | The on-disk format has its own version (`SB_VERSION`, now 3). A new format is a breaking release, and `Store::open` refuses a store of another format |
| Oldest Rust | `rust-version = "1.88"` | `if let` chains (1.88), `is_multiple_of` (1.87). The plan said 1.85, the first with edition 2024; the code already needed more |
| Search | Keywords `btree`, `key-value`, `storage`, `async`, `io-uring`; categories database implementations, data structures, asynchronous | |

Clippy's `incompatible_msrv` lint reads `rust-version` and flags a call
into the standard library that is newer. A newer language feature shows
only in a build with 1.88 itself.

Test: the README example runs as a doctest in every `cargo test`;
`cargo doc` has no warnings with and without features; 1.88 builds
every target with every feature. CI runs `cargo publish --dry-run`,
which builds the package from its own files, so a file that `include`
leaves out fails there and not at the release.

## 42. Verus: the proofs of `Geometry`

[Verus](https://github.com/verus-lang/verus) checks a contract against
the body of a Rust function, for every input. Two functions of `Geometry`
have a proof; sections 42.1 and 42.2 are about `Config::check` and
`Layout::of`:

| Function | What goes through it |
|---|---|
| `Geometry::check` | Every read and write of the crate's own devices |
| `Geometry::check_region` | `Slice::new`: the log and the tree each get a region of one device, and it must end inside that device |

| Proved of `check` | |
|---|---|
| `Ok` exactly when | `len > 0`, `block_size > 0`, `len` is a whole number of blocks, the block count is at most `max_transfer`, and `block + count <= blocks`. So a valid transfer is never refused |
| On `Ok(n)` | `n == len / block_size` |
| Always | No overflow, no division by zero, no panic |

| Proved of `check_region` | |
|---|---|
| `Ok` exactly when | `start + blocks`, a sum that cannot wrap, is at most the device's `blocks` |
| Always | No overflow, no panic |

Which error comes back is not proved; the unit tests in `device.rs`
check it. `Slice::new` itself is not proved. Its two lines call `check_region`
and build the slice. `read_at` and `write_at` of a slice are not proved
either.

| Part | Where |
|---|---|
| The functions, as they ship, each with one attribute line that names the contract | `src/io/device.rs` |
| The contracts, and what Verus must know of the types | `src/io/device/proof.rs` |
| The switch | The internal feature `verify`. It brings in `vstd`, the library of Verus; a normal build does not have it. `--all-features` (CI, docs.rs) builds it too |

To run it:

```sh
scripts/verus.sh
#   verification results:: N verified, 0 errors     (for btree-kv; vstd has a line of its own)
```

The script checks the Verus on the `PATH` and its Rust against
`scripts/verus.env`, then runs `cargo verus verify --features verify`. On
a mismatch it stops and says what to install; it installs nothing.

Verus changes weekly, so its release is fixed. The Verus binary and the
`vstd` version in `Cargo.toml` move together, by choice. CI runs the
proof in the job `verus`; `ci.yml` names the release, its checksum and
its Rust version.

What the proof trusts:

| Trusted | Note |
|---|---|
| `vstd`'s contracts for `is_multiple_of`, `checked_add`, `u64::from`, `u32::try_from` and `Result::unwrap_or` | They describe the standard library |
| `usize` has 32 or 64 bits | Verus assumes it. With 16 bits, `block_size as usize` would cut the value |
| Verus, its solver Z3, and rustc | |

`cargo fmt` reads the proof file but leaves the inside of `verus! { }`
alone: format that part by hand, in the style of `verusfmt`.

Test: a wrong body is refused. With `<` for `<=` in the check against
`blocks`, in either function, Verus says `postcondition not satisfied`;
without `len == 0` in `check`, also `possible division by zero`. If an
attribute line is lost, the proof file no longer verifies, because it
calls both functions and relies on their contracts.

### 42.1 `Config::check`

The check of the settings, before a store is created or opened. The
contract and what Verus must know of the types are in
`src/kv/proof.rs`.

| Proved | |
|---|---|
| `Ok` exactly when | `checkpoint_log_percent` is 1 to 100 and `checkpoint_dirty_percent` is 1 to `100 / DIRTY_LIMIT` |
| Always | No overflow, no division by zero, no panic |

The constant `DIRTY_LIMIT` has an attribute line too: Verus reads
nothing outside `verus! { }` that is not marked. The body needs no hint.

Which error comes back is not proved. Its text says "1 to 50", and Verus
does not read it. The examples in the proof file use that 50, so another
`DIRTY_LIMIT` fails the proof: change the text and the docs of `Config`
together with the examples. The proof also trusts `vstd`'s contracts for
`RangeInclusive::new` and `contains`.

Test: a wrong range in the body, `0..=100` or `1..=101`, is refused with
`postcondition not satisfied`.

### 42.2 `Layout::of`

`Layout::of` decides where the log and the tree of a new store lie. A
wrong answer would put one over the other. It takes a `Geometry`, not the
device, so it needs nothing of the trait `Device`.

| Proved | |
|---|---|
| On `Ok(layout)`, the places | The superblock and its copy, the log and the tree lie in this order and do not overlap. The log has `log_blocks` blocks |
| On `Ok(layout)`, the tree | It has at least one block and ends at or before `blocks` |
| On `Ok(layout)`, the sizes | `page_size` is a whole number of device blocks, and a block holds the superblock |
| Always | No overflow, no division by zero |

Not proved: that a configuration that fits is accepted, which error comes
back, and that no block is left unused. The tests of `kv` check the exact
places on one device, and that a log too large for the device is refused.

The contract is in `src/kv/proof.rs` too. Beside the line that names it,
Verus needs one line on `impl Layout`, because `of` has no `self`, and
one on each of the constants `SB_LEN` and `SB_BLOCKS`.

`of` calls `Config::check`, which section 42.1 proves. The proof also
trusts `vstd`'s contracts for the operations used.

Test: a wrong body is refused. With `<=` for `<` in the check against
`blocks`, a log that starts at block 0, or no check of the page size,
Verus says `postcondition not satisfied`.

### 42.3 The root slot and the bitmap pages

`Slot::decode` reads the first page of the tree at open, and
`decode_bits` reads every chain page the slot leads to. Both get bytes
from the device, so no content may make them panic. The tests try random
damage; the proof covers every content.

| Proved, for a page of at least `MIN_PAGE` bytes | |
|---|---|
| Always | No panic, no index out of bounds, no overflow |
| `Slot::decode` gives `Some(slot)` | Exactly when the checksum, the magic, the version, the feature bits and the page size are right, the meta has at most `MAX_META` bytes and the height is 1 to `MAX_HEIGHT`, which is 128. Each field is the number at its offset |
| `decode_bits` gives `Some((bits, next))` | Exactly when the page is the one that `named` names. `bits` are the bytes right after the header, at most `bits_per_page` of them |

Section 48 proves that both read back what the encoders wrote.

Seven small functions beside them check what the slot and the delta
directory say. All but `copy_of` ask nothing of the caller, so no numbers and no
bytes make them panic:

| Function | Proved |
|---|---|
| `Slot::newer` | `true` exactly when the slot has the greater checkpoint number |
| `Slot::next_to` | `true` exactly when the two checkpoint numbers differ by 1 |
| `Slot::bitmap_counts_ok` | `true` exactly when there are no more change list pages than bitmap pages, and no more bitmap pages than pages |
| `Slot::delta_count_ok` | `true` exactly when there are no more pages of the delta directory than pages |
| `in_tree` | `true` exactly when the address is 2 or more, so no root slot, and below the last two pages of the page count it is given, so no copy of one |
| `copy_of` | For slot 0 or 1 and at least 2 pages, the page of its copy: on the device, and not `in_tree`. `Tree::open` asks for `MIN_PAGES` first |
| `dir_entry` | `Some` exactly when the entry has its 20 bytes and names a page that is `in_tree`. Then it gives the checkpoint, the address and the checksum at their offsets |

The page count is the one that the slot states. `Tree::open` compares it
with the device before it follows any chain (section 60).

The callers in `tree.rs` are async and not proved: they read pages of
`Config::page_size`, which `Core::blocks_per_page` has checked, and rely
on the device to give back a buffer of that length.

| Part | Where |
|---|---|
| The contracts | `src/tree/meta/proof.rs` |
| Trusted: `crc32c_append` of the `crc32c` crate returns for every input, and gives the same checksum for the same bytes. Nothing is said about the value | `src/io/trusted.rs` |
| Trusted: `to_vec` of a slice gives a clone of each element. `vstd` has no contract for it | `src/tree/trusted.rs` |

`vstd`'s own contracts, here for `from_le_bytes`, `u8::try_from` and
slices, are trusted as in section 42.

Verus reads only what is marked for it, so each constant a contract or a
proved body names has an attribute line too, and so has the `impl` block
of `Slot`.

Test: without `meta_len > MAX_META` in `Slot::decode`, Verus says
`precondition not satisfied` at the slice of the meta; without
`height == 0`, `postcondition not satisfied`.

### 42.4 The decisions of `Store`

Verus does not read `Store`: its calls are async, or borrow a `RefCell`.
So three of its decisions are functions on plain numbers, beside
`decode_meta` in `src/kv.rs`. The contracts are in `src/kv/proof.rs`.

| Decision | Function | Proved |
|---|---|---|
| A checkpoint is due | `due`, for dirty pages and, through `log_due`, for the log | `true` exactly when `used * 100 >= total * percent`. No overflow, for any numbers |
| The replay reaches the checkpoint | `replay_reaches`, before and after `open` reads the log | `true` exactly when the replay starts at most one batch after the checkpoint, and the log, once it is read, does not end before it |
| The record can never fit | `never_fits`, when the log is full | `true` exactly when the checkpoint covers the last batch |

What the callers must keep:

| Asked of the caller | Why it holds |
|---|---|
| `replay_reaches`: the start is 1 or more, so that `start - 1` cannot wrap | `decode_meta` refuses the LSN 0. `meta_then_replay` in the proof file makes the calls of `open` in their order, and Verus checks them |
| `log_due`: no more blocks are free than the log has | `Wal::free_blocks` takes the used blocks from the blocks of the ring, and the ring has `log_blocks` blocks. Verus does not check this caller |

The products of `due` are `u128`, because `cache_pages` has no upper
limit. Verus needs one hint in its body for them. Not proved: that `Store`
calls the functions at the right place, with the right numbers. The tests
of `kv` check that, but for one side of `never_fits`: no test has a commit
that fails with `LogFull`.

Test: a wrong body is refused. With `<` for `<=` in `replay_reaches`, `>`
for `>=` in `due`, or no check of LSN 0 in `decode_meta`, Verus says
`postcondition not satisfied`.

## 43. Verus: the batch, proved whole

At recovery every log record goes through `decode`, so its input is
bytes read from the device. The proof covers `take`, `take_len`,
`next_op` and `decode`, for every byte string. Every other function that
ships in the file has a contract too, and `tests/proved.rs` keeps it so.

| Proved | |
|---|---|
| Always | No panic, no index out of bounds, and the loop of `decode` ends |
| `take(b, n)` | `Some` exactly when `n <= b.len()`; then the head has the first `n` bytes and `b` is the rest |
| `next_op(b)` | `Some` exactly when `b` begins with a whole operation; its slices are the bytes right after the lengths, and `b` is the rest |
| `decode(bytes)` | `Ok` exactly when `bytes` is a payload and then whole operations up to the last byte; payload and operations are those parts of `bytes` |
| After `Ok` | Every key and value that `next_op` gives lies inside `bytes`, and it never gives `None` before the bytes end |
| `Ops::next` | The first of the operations, and the others are left, in order. `None` only at the end. Its `debug_assert!` holds |
| `new`, `default` | An empty payload, no operation, and the limit of 4 GiB, which `put`, `del`, `del_range` and `clear` leave as it is |
| `clear` | The same payload and no operation, whatever the operations were |
| `is_empty` | `true` exactly when there is no operation, for a batch in which no length was cut |
| `into_bytes` | The bytes of the batch |
| `ops` | All operations of the batch, or `BatchTooLarge` exactly when it is over its limit |

`next` is a method of a trait, so it cannot ask anything of its caller.
What it needs is a type invariant of `Ops` instead: its bytes are whole
operations. Verus checks that in `decode` and `ops`, which make one, and in
`next`, which changes it. `next` also meets the contract that `vstd` has
for every iterator.

Section 48 proves that `decode` gives back what `put`, `del` and
`del_range` wrote. Not proved: the derived `clone` of `Batch` and `Ops`.
A slice in Verus is its bytes and not its address, so "lies inside
`bytes`" means "is equal to a piece of `bytes`".

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each, and one hint line in `next` | `src/tree/batch.rs` |
| The contracts, the format as spec functions, the invariants of the loop and of `Ops` | `src/tree/batch/proof.rs` |

The invariant is an attribute on the loop, and stable Rust takes no macro
attribute there. So that line, and the nightly feature it needs in
`lib.rs`, sit behind `cfg(verus_only)`, which `cargo verus` sets. A build
with `--all-features` does not see them.

It trusts what section 42 lists, and `vstd`'s contracts for
`split_at_checked`, `is_empty`, `is_none`, `u32::from_le_bytes`,
`Vec::truncate`, the index of a slice, and `?` on an `Option`, and its axiom
that two slices with the same elements are equal; the proof file also uses
`unwrap`.

Test: a wrong body and a weaker contract are refused.

| Mistake | Verus says |
|---|---|
| `take` uses `split_at` for `split_at_checked` | `precondition not satisfied` |
| `decode` leaves its loop at a bad operation instead of returning the error | `loop invariant not satisfied`, and `constructed value may fail to meet its declared type invariant` |
| `ops` does not check the limit, or gives the whole buffer; its contract asks nothing | The same words on the type invariant |
| `clear` cuts at 0 or not at all; `new` has a payload; `is_empty` looks at the whole buffer; `into_bytes` gives other bytes | `postcondition not satisfied` |
| `next` does not move on, or always gives `None` | `postcondition not satisfied`, in the contract of `vstd` |
| The contract of `clear` says nothing | `assertion failed`, in `a_cleared_batch_is_empty` |

## 44. Verus: a proof of the room rule of the log

A commit is applied only if it can be logged, and `check_room` decides
that (section 9.5). The proof covers `State::needed` and
`State::check_room`, the two helpers they call, the methods of `State`
that change the ring or the waiting groups, the one that ends a write, and
the getters that compute.

| Proved | |
|---|---|
| `check_room(len)` is `Ok` exactly when | The record fits into a unit, and the blocks in use and the worst case for all waiting records, with this one, fit into the ring |
| It is `TooLarge` or `Full` exactly when | The first, or only the second, does not hold. No other error comes back |
| `needed` | Is that worst case: twice the blocks of each waiting unit |
| A new state has `state_ok`, and every step keeps it | See the next table |
| `position_after(lsn)` | Gives the place of the first unit whose last LSN is after `lsn`, or the head if there is none. No record after `lsn` is skipped that the ring still has |
| `release(pos)` | Gives back the units before the first one that starts at `pos`, and no other. If none starts there, all |
| The worst case is enough | A write takes at most the blocks that `needed` counted for its group, a pad unit included, wherever the head is |
| Always | No overflow, no division by zero, no index out of range |

`state_ok` is what the log keeps true between two steps:

| `state_ok` says | |
|---|---|
| The ring | The head is a block of it, and `used` is the sum of the blocks of its units |
| The chain | Each unit has a block and lies inside the ring, and its LSNs go on from the unit before it. The next unit starts at the block where it ends, or at block 0 if that is the end of the ring. The head is behind the last unit |
| The room | `used` and the worst case for the waiting groups are no more than the blocks of the ring |
| Each waiting group | It has a record, counts the bytes that its records take, and is no larger than a unit |
| The LSNs | The waiting groups hold those from the head up to `next_lsn`, in order and with no gap |

While a group is written, it is neither waiting nor in the ring yet. For
that time, `kept` is `state_ok` with some blocks set aside:

```
 state_ok --next_group--> 2 * blocks of the unit set aside
          --put_pad-----> less the blocks of the pad, only if the unit does not fit
          --put_unit----> state_ok
```

A pad is shorter than the unit that did not fit, so what is left is enough
for the unit.

| Method | Its contract says |
|---|---|
| `State::new` | `state_ok`, for a head inside the ring |
| `State::replayed` | It keeps `state_ok`, as long as nothing waits. The unit, which starts at the head, goes in exactly when the ring has room for it. The head then chains to the checksum in the bytes of the unit |
| `State::append` | It keeps `state_ok`, for a record that `check_room` took |
| `State::next_group`, `put_pad`, `put_unit` | The steps above |
| `State::push` | Its unit is the last one in the ring, and `used` counts its blocks. The head has moved before, so its callers prove the chain |
| `State::release` | It keeps `state_ok`, `used` does not grow, and it stops as said above |
| `State::position_after` | It changes nothing, and gives the place said above |
| `State::end_write` | It keeps `state_ok`. `durable` changes only on success, and then to the last LSN of the unit. A failure is kept in `failed`. No write runs any more, and nothing else changes |
| `State::free_blocks` | The blocks of the ring less those of its units. `state_ok` makes sure that this does not wrap |
| `State::total_blocks` | The blocks of the units, added up: what `free_blocks` compares `used` with in a debug build. So that check never fails |
| `State::bytes_written`, `last_lsn` | `written` times the block size, and `next_lsn - 1`. `state_ok` makes sure that `next_lsn` is 1 or more |
| `Shape::of` | The sizes are `shape_ok`: blocks of 512 bytes or more, at most 64 in a unit |

`append` asks `check_room` first and has no other way to fail. So after an
`Ok`, an `append` of that length on the same state is not `Full` and not
`TooLarge`. `Wal::check_room` and `Wal::append` themselves are not under
Verus: they borrow the `RefCell`.

| Part | Where |
|---|---|
| The functions, as they ship, each with one attribute line, and one on the constants `HDR` and `MAX_UNIT_BLOCKS` | `src/wal/ring.rs` |
| One attribute line on `Position`, so that the proof can say what `==` means there. Verus checks the derived `eq` against that | `src/wal.rs` |
| The contracts, the lemmas, and what Verus must know of the types | `src/wal/ring/proof.rs` |
| One line on the loops of `needed`, `total_blocks`, `position_after` and `release`, which names the invariant | `src/wal/ring.rs`, behind `cfg(verus_only)`, as in section 43 |
| One line that calls a lemma in `Shape::of`, `push`, `append`, `next_group` and `release`: a sum over a queue needs an induction | `src/wal/ring.rs`, behind `cfg(feature = "verify")` |

Every function in `src/wal/ring.rs` has a contract, and `tests/proved.rs`
keeps it so. `Wal`, in `src/wal.rs`, calls them, and itself sets no field
of `State`.

What the proof trusts, besides what section 42 lists:

| Trusted | Note |
|---|---|
| The contract of `usize::div_ceil` in `src/wal/trusted.rs` | `vstd` has none: the quotient, rounded up |
| `vstd`'s contracts for `VecDeque` (`new`, `iter`, `len`, index, `push_back`, `pop_front`), `Vec::push`, `vec!`, `Option::expect` and `u32::min` | They describe the standard library |

What the callers must keep. They are methods of `Wal`, which are not under
Verus, so it does not check them:

| Asked of the caller | Why it holds |
|---|---|
| `Shape::of`: the device has fewer than `u64::MAX - 128` blocks | No device is that large |
| `Shape::of`: a block has at most 16 MiB, so that the bytes of a unit fit their 32-bit field | `Store` gives the log a device only after the tree took the block size, and a block is no larger than a page, at most 32 KiB |
| `State::new`: the LSN is 1 or more, and the block is in the ring | `Position::START` is so. `decode_meta` refuses the LSN 0, and `read_unit` fails at a block past the end, so `open` gives no log back |
| `State::replayed`: the unit is one that `check_unit` returned for the head, and `b` is the buffer it was in | `open` calls the two in this order, on what `read_unit` returned |
| `State::append`: `check_room` was `Ok` for this record on this state | `Wal::append` calls the two with no `.await` between them |
| `next_group`, then `put_pad` if it says so, then `put_unit`, with a group waiting and buffers of one block and of the blocks of the unit | `Wal::next_unit` does this with no `.await` between them. `durable` calls it only for a record that is not durable while no write is in flight, and relies on the device to give buffers of the length asked for |
| An LSN is left for each record, and `written` does not overflow, nor does the same in bytes | A checkpoint refuses an LSN above 2^63 (section 48), and `written` counts from `open` on: no run writes 2^64 bytes to its log |
| `end_write`: the unit is the one whose write ended | `Wal::durable` passes the unit that `next_unit` gave it |
| `free_blocks`, `last_lsn`: `state_ok` holds | The steps above keep it, and no borrow of the state ends between `next_group` and `put_unit` |
| No other code changes the ring or the groups | The other fields, `durable`, `writing`, `failed` and `written`, are not in `state_ok` |

A checkpoint calls `position_after`, writes its root slot, and then calls
`release` with that position. That `release` gives back exactly the units before
it follows from the chain: no two units start at the same block. Only the head
can be at the block of a unit, the oldest one, when the ring is full:

| The ring is full, and | `release(head)` |
|---|---|
| A unit in it holds a record | Gives back all units: the LSN of the head is a later one |
| No unit in it holds a record, and the checksum in the head is the one in the oldest unit's place | Gives back nothing: the two places are the same |

The log never writes the second state: only a pad unit has no record, it goes
only where a unit does not fit, and at block 0 every unit fits. Only bytes that
something else made can bring a replay there, such as a pad unit at block 0 over
the whole ring, or a ring full of units with no record and no pad flag.

The chain here is of blocks and LSNs. The checksums that join the units on the
device are not in it, because a unit in memory does not keep its own.

The functions `a_replay_keeps_state_ok`, `an_append_keeps_state_ok`,
`a_write_keeps_state_ok` and `a_release_keeps_state_ok` in the proof file
call the methods in these orders, `a_position_skips_no_record` calls
`position_after`, and two more call `end_write` and the getters. The test
`the_worst_case_always_fits_into_the_ring` looks at the same state after
random steps of a whole log.

Test: a wrong body is refused, as in section 42: a pad one block larger,
a `release` that leaves `used` as it is, or an `append` that does not count
the bytes. So is an `end_write` that moves `durable` after a failure or drops
the failure, and a `free_blocks` that is one off. So is a
`position_after` with `>=` for `>` or that always gives the head, and a
`release` that never stops, stops at once, or compares only the block.

## 45. Verus: a proof of the unit check of the log

Replay after a crash reads the first block of each unit, and
`Shape::check_header` decides from it how many blocks to read next. The
block is whatever the device has. The proof covers `check_header`,
`u32_at` and `u64_at`, for every content of the block.

| Proved, for a whole block and a position inside the ring | |
|---|---|
| Always | No panic, no index out of bounds, no overflow |
| On `Some(n)`, the ring | `n >= 1` and `at.block + n <= blocks`: the unit does not cross the end of the ring |
| On `Some(n)`, the bytes | The header states at most `max_unit` bytes of records, and the header and those bytes fit into `n` blocks |
| `Some` exactly when | The magic, the log id, the LSN and the checksum of the unit before are the expected ones, and the two rows above can be kept; a pad unit also has no records |

`read_unit`, `later_unit` and `open` are not under Verus, because they are
async.

`Shape::check_unit` then checks the whole unit: its checksum, and that the
records fill it. The proof covers every content of the buffer:

| Proved of `check_unit` | |
|---|---|
| Always | No panic, no index out of bounds, no overflow, and the loop over the records ends |
| `Some` exactly when | The unit is whole: the header is the expected one and covers these blocks, the checksum is the one of the header and the records, the records that the header counts fill the bytes that it states, and their LSNs fit a `u64` |
| On `Some(unit)` | The unit starts at `at`, lies inside the ring, and counts its records from `at.lsn` on |
| On `Some(unit)`, the next one | There is an LSN after its last one, as `Shape::after` needs |

Records fill a run of bytes if each is four bytes of length and then that many
bytes, one behind the other, and the last ends where the run ends. Section 48
proves that a unit that `encode` wrote is whole.

At replay, `deliver` cuts the records of a unit and hands each to the
caller's function `f`. It asks for a unit that `check_unit` returned for the
same bytes, so the cut rests on the table above and assumes no bound:

| Proved of `deliver` | |
|---|---|
| Always | No panic, no index out of bounds, and the loop ends |
| What `f` gets | Only records of the unit, each with its own LSN |
| At the end | `f` has taken every record of the unit |

The contract does not name the order of the calls, nor how often `f` gets a
record. The loop counts the LSNs up, and the tests see that each record comes
once and in order. Verus takes what `f` asks for and gives as fixed: it
does not depend on what `f` keeps between two calls.

Three small functions read the header for `read_unit` and `later_unit`:

| Function | Proved, for a buffer that holds a header |
|---|---|
| `header_at` | The position has the block given, and the LSN and the checksum that the header states |
| `behind` | The blocks of the unit behind its first, or 0 for a pad unit. It asks for a unit of at least one block, as `check_header` returns. After that, a skip over them ends inside the ring |
| `same_header` | True exactly when the two headers have the same bytes |

`read_unit` reads a unit of more than one block, unless it is a pad, a
second time, as a whole, and takes the number of bytes from that second
read. `check_unit` calls `check_header` on that read too, and takes the
unit only if it covers the same `n` blocks. So the proof holds for both
reads, and the number of bytes fits the buffer before it is used (#42).

The contracts and the lemmas are in `src/wal/ring/proof.rs`, as in section
44. `check_unit` and `deliver` have two lines in their bodies: one calls a
lemma, one names the invariant of the loop.
The proof trusts what sections 42 and 44 list for the operations used, and
`vstd`'s contracts for `from_le_bytes`, `checked_add`, `checked_sub`, `==`
of two slices and a `for` over a range, also one with `..=`. It also relies on what `check_header_pre` and
`check_unit_pre` ask of the caller. The last row is what `deliver` asks
of `open`:

| Asked of the caller | Why it holds |
|---|---|
| `shape_ok`: blocks of 512 bytes or more, so that a block holds the header, and at most 64 of them in a unit | `Shape::of` makes it so, which is proved (section 44) |
| `b` is a whole block, and for `check_unit` all the blocks of the unit, unless it is a pad | `read_unit` and `later_unit` allocate them, and rely on the device to give back a buffer of that length |
| `at.block < blocks` | The first position comes from the root slot, that is, from the device. `read_unit` reads the block at `at.block` first, and a device refuses a block past its end. `later_unit` takes the block modulo `blocks` |
| `deliver` gets a unit and the buffer that `check_unit` took it in | `read_unit` returns the two together, and `open` changes neither |

Test: a wrong body is refused with `postcondition not satisfied`: a
`check_header` without `blocks <= to_end`, or without the check against
`max_unit`; a `check_unit` that does not compare the checksum, does not ask
that `rest` is empty at the end, takes `<=` for `<` where it compares the
length of a record, or refuses everything. So is a `behind` that
counts the blocks of a pad unit, a `same_header` that compares fewer bytes, and a
`header_at` that reads another field. A `deliver` that leaves out the last record,
or gives `f` another LSN or other bytes, breaks the invariant of its loop.

## 46. TLA+: a model of commit, checkpoint, crash and replay

Verus proves one function at a time. The order in which the tree and the
log are written is about many tasks and every interleaving, so it gets a
model in [TLA+](https://github.com/tlaplus/tlaplus). TLC visits every state
that the model can reach and checks the rules in each.

| Part | Where |
|---|---|
| The model, and what TLC checks | `src/kv/model/Kv.tla` and `Kv.cfg` |
| Deliberate mistakes that TLC must report | `src/kv/model/Kv.mistakes` |
| What the crash tests did, replayed against the model | `src/kv/model/trace/KvTrace.tla` and `KvTrace.cfg`; `src/kv/tests/tape.rs` records it |
| Changed traces that TLC must refuse | `src/kv/model/trace/KvTrace.mistakes` |
| The release of TLC, and the checksum of its `tla2tools.jar` | `scripts/tla.env` |
| The command | `scripts/tla.sh`: one TLC run for each `src/*/model/*.cfg`, one for each mistake, one for the traces of each crash test, and one for each changed trace. The same for the model of section 56 |

To run it:

```sh
scripts/tla.sh
#   Model checking completed. No error has been found.
#   119263 states generated, 41571 distinct states found, 0 states left on queue.
#   mistake reported by VisibleBeforeDurable: commit returns before its record is durable
#   ... each mistake with the steps that lead to it
#   accepted by the model: 173 traces of a_crash_at_any_write_keeps_every_acknowledged_commit
#   ... the traces of each crash test
#   changed trace refused at <<"ret", 1>>: commit returned before its unit was synced
#   ... each changed trace
```

It needs cargo, a Java and the pinned jar, at `~/.cache/tla2tools-<release>.jar`
or where `TLA_JAR` says. If one is missing, it stops and says what to get;
it installs nothing. No build or package sees the models, and the tests
only write a trace for them when the script asks. CI runs the same script
in the job `tla`, with the jar that `tla.env` names.

### The steps

A step of the model ends where the code awaits. A step of a
commit, a step of the checkpoint and a crash can follow each other in any
order that the code allows.

| Step | In the code |
|---|---|
| `Apply` | `Store::commit_with`: the batch goes into the tree and gets its place in the log |
| `StartUnit`, `FinishUnit` | `Wal::durable`: all waiting records go out as one unit; its write and sync come back |
| `Return` | `commit` returns |
| `Freeze` | The step that starts a checkpoint: its tree is the tree of now |
| `WritePages`, `SyncPages` | `Tree::write_pages` |
| `WriteSlot` | The log is durable up to the checkpoint: `Wal::position_after`, then the writes of the root slot and its copy, in one step: a crash after it can leave either alone |
| `SyncSlot` | The root slot and its copy are durable, and `Wal::release` |
| `Crash` | The power is lost, then `Store::open` with its replay. The repair of a root slot is left out: the slot that counts is the same without it |
| `Die` | Only the process dies: the device keeps every write. Then `Store::open`, which syncs before it reads |

The device keeps two values for each place: what a read returns, and what a
sync covered. A power loss keeps, loses or tears each write that no sync
covered, each alone. The simulated device of the tests is stronger: there, a crash
never loses a write that came back.

### The rules

| Rule | What TLC checks |
|---|---|
| `VisibleBeforeDurable` | What is durable is in the tree in memory. A commit that returned is durable |
| `Order` | The log on the device and the records that wait hold the batches of the tree in the same order, with no gap, also after a replay |
| `Recovery` | After a crash, the tree is a prefix of the tree before it, and holds every commit that returned |
| `Release` | Whatever root slot a crash would leave now, the ring still holds the place where its replay starts |

### The mistakes

A rule that nothing can break says nothing. So the script puts each mistake
of `Kv.mistakes` into a copy of the model, and fails unless TLC reports the
rule that belongs to it. For the root slot before its pages, the steps are
`Freeze`, `WritePages`, `SyncPages` (which now makes nothing durable),
`WriteSlot`, `Crash`: the crash keeps the slot and tears the pages it names.

### The traces

TLC checks the model, not the code. To tie the two, the three crash tests
of `kv` record what the store did, and TLC must find each trace to be a
behavior of the model. A trace that it refuses is a bug in the code or in
the model.

```text
Store -> Taped -> SimDevice     Taped notes each write when it is called, and each sync that came back,
                                but not the clear of a torn unit or the sync in open
  |        |
  test ----+--> trace --> TLC: is it a behavior of Kv?
  notes: a batch applied, a commit returned, a store opened
```

| Event | Recorded | Step of the model, with the numbers of the real run |
|---|---|---|
| `apply` | `at_apply` of `commit_with` | `Apply`: the LSN |
| `unit`, `usync` | A log unit is written, and synced | `StartUnit`: its place, its first LSN, and that it holds all waiting records. `FinishUnit` |
| `ret` | `commit` returned | `Return`: the LSN |
| `freeze`, `pages` | Both at the first write or sync of a checkpoint | `Freeze`, `WritePages` |
| `psync` | The pages are synced | `SyncPages` |
| `slot`, `ssync` | A root slot is written, and synced. The recorder checks that its copy, with the same bytes, is written before the sync | `WriteSlot`: its page, its number, its LSN, and where replay starts. `SyncSlot` |
| `open` | `Store::open` returned | `Crash`: the LSN of the checkpoint, and the last LSN after the replay |

Each event is one step, or none for a `ret` that came with an earlier
one, so all that TLC has to choose is the device that a
crash leaves. TLC checks the four rules on these states too. Each change
of `KvTrace.mistakes` goes into a real trace, such as a unit without its
sync, and TLC must refuse it at the event that the line names.

This is evidence, not proof: it speaks of these runs only. A trace does not
show the blocks of a unit, the clear of a torn one, a pad unit, a ring that
wraps, the sync in `open`, what is in a page or a record, the checksum where
replay starts, changes without a log record, what happens between the freeze
and the first write of a checkpoint, or when the code calls `Wal::release`.
The header of `KvTrace.tla` lists this. Section 56 has the traces of the log
alone, with the blocks, the clear and the pad.

### What the result does not say

| Not covered | Note |
|---|---|
| The code | TLC checks the model; the traces tie it to the code for the runs of the crash tests only. Change the order in `Store`, and the model must change too |
| A larger store | TLC looks at 3 batches, a ring of 2 units, 2 checkpoints and 2 crashes |
| That a batch is applied and appended in one step | The model takes it from `Store::commit_with`, where no `.await` is between the two |
| Page contents, leaf deltas, the bitmap | The pages of a checkpoint are one place on the device, and the tree is a list of batches |
| Units of more than one block | Each unit takes one block, so none needs a pad, and no later unit can make a torn one whole. The model of section 56 has these |
| Errors, bad reads, changes without a log record (`Store::apply_unlogged`, the checkpoint hook) | Not in this model. Its header lists all that is left out, and why |

## 47. Verus: a proof of the delta page decoders

`Tree::open` gives every delta page to `delta::entries`, so its input is
bytes read from the device. The proof covers `take`, `take_u16`,
`next_change` and `entries`, for every content of the page.

| Proved | |
|---|---|
| Always | No panic, no index out of bounds, no overflow, and the loops end |
| `take(b, n)` | `Some` exactly when `n <= b.len()`; then the head has the first `n` bytes and `b` is the rest |
| `take_u16(b)` | `Some` exactly when `b` has 2 bytes; then `b` is shorter by 2 |
| `next_change(b)` | `Some` exactly when `b` begins with a whole change; key and value are the bytes right after the lengths, and `b` is the rest |
| `entries(p, named)` gives `Some` | The changes of each entry are a piece of `p` ("piece" as in section 43), and whole changes up to their last byte |

A page that the writers of a delta page made is accepted, and every entry
comes back as it was: section 62. Not proved: that a page is refused if it
is not the one `named` or if its entries do not end where it says. Two
other functions call `next_change`: `pass`, the helper of `apply`, has
section 55, and `merge` is not under Verus.

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each, and one on each constant they name and on each loop | `src/tree/delta.rs` |
| The contracts, the format as spec functions, the invariants of the loops | `src/tree/delta/proof.rs` |

It trusts what sections 42.3 and 43 list, and `vstd`'s contracts for
`u16::from_le_bytes`, `usize::from`, `Vec::new`, `Vec::push` and a `for`
over a range. One thing is asked of a caller:

| Asked of the caller | Why it holds |
|---|---|
| `has_header`: `p` has at least 24 bytes, the header | `Tree::open` is the only caller. It reads pages of `Config::page_size`, which `Core::blocks_per_page` has checked, and relies on the device to give back a buffer of that length |

Test: a wrong body is refused. With `split_at` for `split_at_checked` in
`take`, Verus says `precondition not satisfied`; if `entries` skips the
changes instead of parsing them, `invariant not satisfied at end of loop
body`.

## 48. Verus: what is written is read back

The proofs above are about reading: no bytes do harm. This one joins the
two sides: what an encoder writes is what its decoder reads. Each row is a
function in a proof file that calls the encoder and then the decoder, as
they ship.

| Written by | Read by | Proved | Function |
|---|---|---|---|
| `Slot::encode` | `Slot::decode` | `Some`, with every field and the meta | `a_slot_round_trips` in `src/tree/meta/proof.rs` |
| `encode_bits` | `decode_bits` | `Some`, with the bits and the next page, if the page is named by its address and the checksum that `encode_bits` returned | `a_chain_page_round_trips`, there too |
| `delta::start`, `append`, `seal` | `delta::entries` | `Some`, with the same entries in the same order, for any number of them (section 62) | `a_delta_page_round_trips` in `src/tree/delta/proof.rs` |
| `Layout::of`, `superblock` | `superblock_whole`, `read_superblock` | The same layout | `a_superblock_round_trips` in `src/kv/proof.rs` |
| `encode_meta` | `decode_meta` | The same LSN and replay position | `a_meta_round_trips`, there too |
| `wal::encode` | `Shape::check_unit` | `Some`, with the same position, blocks and number of records, for a pad unit and for a unit of records | `a_pad_round_trips`, `a_unit_round_trips` in `src/wal/ring/proof.rs` |
| `put`, `del`, `del_range` | `decode`, `Ops::next` | The payload, the operations the batch had before, then these three in order | `put_del_del_range_come_back` in `src/tree/batch/proof.rs` |

An encoder writes each number with `put_u32` or `put_u64`, the other side
of `u32_at` and `u64_at`. With all the slice copies in the body of
`Slot::encode`, Verus gives up (`resource limit exceeded`).

The contract of `wal::encode` also says where each record of a log unit lies,
with its length and its bytes.

Not proved: that `Wal::open` hands out these same records. `deliver` is proved
(section 45), but no lemma ties the records it finds in the bytes to the ones that
`encode` wrote, and Verus does not read `open`. Nor is the async code that carries
the bytes to the device and back.

What it trusts, besides what the sections above list:

| Trusted, in `src/io/trusted.rs` | Note |
|---|---|
| `crc32c_append` gives the same checksum for the same bytes | A reader compares the stored checksum with one it computes |
| `to_le_bytes` of `u32` and `u64` | `from_le_bytes` reads the bytes back as the number |
| `fill` keeps the length of the slice | No decoder reads the zero bytes, so nothing is said about them |

They are in the file of `io`, the one layer that `tree`, `kv` and `wal`
all may name, because Verus takes one contract for a function only.

What the callers must keep. Verus does not check them, but for `wal::encode`:
there the proof of section 44 checks its two callers, `put_pad` and
`put_unit`, for buffers of the length that `next_unit` asks for.

| Function | Asked | Why it holds |
|---|---|---|
| `Slot::encode` | A page of `MIN_PAGE` to `u32::MAX` bytes | `Core::ckpt_slot_page` allocates `page_size` bytes, 4 KiB to 32 KiB as `Core::blocks_per_page` checks, and relies on the device to give a buffer of that length |
| | At most `MAX_META` bytes of meta | `Tree::checkpoint` and `checkpoint_end` refuse more |
| | A height of 1 to `MAX_HEIGHT` | A new tree has 1, `Slot::decode` gives no 0, and `collapse_root` stops at 1. `Tree::freeze_step` refuses to start a checkpoint of a higher tree |
| `encode_bits` | A page as above, with room for the bits | Each caller in `core.rs` cuts the bytes into chunks of at most `bits_per_page` |
| `superblock` | `b` is a block, from `SB_LEN` to `u32::MAX` bytes | `Store::create` allocates one. `Layout::of` refuses a smaller one, and a block size is a `u32` |
| | `page_size` fits a `u32` | `Tree::check_create` comes first and refuses more than 32 KiB |
| `encode_meta`, for the round trip | The replay position has an LSN from 1 to `MAX_START_LSN` | `Position::START` has 1, and the LSNs count up from there. `Store::checkpoint_now` refuses a higher one before it writes |
| `wal::encode` | `b` has room for the header and the records | `next_unit` allocates `unit_blocks(group.bytes)` blocks, and `append` adds `4 + len` to `group.bytes` for each record; a pad has one block |
| | The bytes and the number of the records fit a `u32` | A group has at most `max_unit` bytes. That is less than 64 blocks, and a block is no larger than a page, at most 32 KiB |
| | For the round trip: `at.block < blocks` | `Position::START` has block 0, `Shape::after` takes the block modulo `blocks`, and `read_unit` could read the block at a position from the root slot |
| | For the round trip: a unit of records ends before the ring does, and a pad unit takes the rest of the ring | `State::next_group` says if the unit does not fit, and `next_unit` then writes a pad unit of `blocks - at.block` blocks first, with `State::put_pad` |
| | For the round trip: `b` has all blocks of a unit of records | `next_unit` allocates them, and relies on the device to give a buffer of that length |
| | For the round trip: `at.lsn` is 1 or more, and there is an LSN after the last record | Section 44: `state_ok` has the first, and an LSN is left for each record |
| `with_payload`, `put`, `del`, `del_range` | Each slice is shorter than 4 GiB | They do not check it, and a longer one has its length cut. But it makes the whole batch 4 GiB or larger, and `Batch::ops`, the only way to the operations, refuses such a batch with `BatchTooLarge`. So no commit, unlogged apply or checkpoint reads it |
| `put`, `del`, `del_range`, for the round trip | The batch was a payload and whole operations before | `with_payload` and the three keep it so, which is proved. `clear` leaves the payload and no operation, which is proved too. The fields are private |
| `Batch::ops` | A batch within its limit is a payload and whole operations | The two rows above: `with_payload`, `put`, `del`, `del_range` and `clear` keep it so, unless a length was cut, and then the batch is over its limit |

Test: a wrong body is refused with `postcondition not satisfied`: the
change list chain and the delta directory swapped in `Slot::encode`, the
length of the value before that of the key in `put`, or `at` for
`at - HDR` in `wal::encode`. A `wal::encode` that writes 0 for the length of a
record, or does not copy its bytes, is refused with `invariant not satisfied`.

## 49. Verus: a proof of `validate`

A page read from the device goes through `page::validate` before anything
else reads it. The spec function `valid_page` says what a page is, and the
proof ties the two: if `validate` gives `Ok`, the page is valid. The proof
covers `validate`, `take` and the readers that `validate` calls.

| Proved of `validate`, for any bytes | |
|---|---|
| Always | No panic, no index out of bounds, no overflow, and the loops end |
| `Ok`: the header | The page has 4 KiB to 32 KiB, kind and level agree, only a leaf has a prefix, and an interior page has an entry |
| `Ok`: the slot array | It lies below the heap |
| `Ok`: each entry | It lies inside the heap, and its key with the prefix is at most `max_key` long |
| `Ok`: two entries | They share no byte |
| `Ok`: the keys | They rise strictly |
| `Ok`: the heap | The entries and the holes fill it |
| `Ok`: the image | The header names the address that was asked for, and holds the checksum of the bytes after it |

| Proved of the functions it calls | |
|---|---|
| `take(bits, from, to)` gives `true` | No bit of `from..to` was set before, all are now, and every other bit is as it was |
| `kind`, `nslots`, `slot`, `entry_len`, `suffix`, ... | Each returns what the spec function of the format says |

Not proved: that every valid page is accepted, which error comes back, and
that magic and version are right. `valid_page` leaves out these two, the
checksum and the address: they are about the image on the device, and a
page that changes in memory has an old checksum until `seal`.

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each, one on each constant they name and on each loop, and three hint lines | `src/tree/page.rs` |
| `valid_page`, the contracts, the invariants of the loops, the lemmas | `src/tree/page/proof.rs` |
| Trusted: `std` orders two byte slices by the first byte that differs; if there is none, the shorter one is below (`std_orders_bytes`) | `src/tree/trusted.rs` |

It also trusts `crc32c_append` (section 42.3) and `vstd`'s contracts for
the other operations used, such as `from_le_bytes`, `copy_from_slice`,
slices of slices and a `for` over a range.

What the callers must keep. Verus checks them only in callers that have a
contract: most of `page.rs`, and outside it `delta::apply` (section 55).
`validate` and `max_key` ask nothing, and only `validate` calls `take`:

| Function | Asked | Why it holds |
|---|---|---|
| The readers of the header, such as `kind`, `nslots` and `heap` | `has_header`: `p` has at least 32 bytes | Every page has `Config::page_size` bytes, at least 4 KiB as `Core::blocks_per_page` checks. `Core` allocates it so and refuses another length after a read. It relies on the device for the length of a new buffer, and of one that comes back from a write |
| `bytes`, `u16_at` | The bytes lie in `p` | They are in the header, in a slot or in an entry of a valid page, or `search` got them from `p.get` |
| `slot` | Slot `i` lies in `p` | `i < nslots(p)`, and the slot array of a valid page lies below the heap |
| `entry_len` | The 4 bytes at `off` lie in `p` | `off` is the slot of an entry. In a valid page an entry has at least 4 bytes and lies in the page |
| `suffix` | Slot `i` lies in `p`, and entry `i` is as `valid_page` says | `i < nslots(p)` of a valid page |

A page in memory comes from `validate`, or from `init` and the functions
of `page.rs` that change it; the device gives it back unchanged after a
write. That those functions keep it valid is proved only for `rebuild`,
for `clear` of a leaf (section 51), for the two inserts (section 52), for
`set_value`, for `remove` unless it takes the only entry of an interior
page (section 53), and for `split` unless it leaves an interior page
without an entry (section 54); for the others, the model tests call
`validate` after the changes. Outside `page.rs`, it is proved
only for `delta::apply` that the caller passes `i < nslots(p)`.

Test: a wrong body is refused. If `validate` does not look at the result
of `take`, or lets equal keys pass, Verus says `invariant not satisfied at
end of loop body`; if its last check lets the entries and the holes be
less than the heap, `postcondition not satisfied`. If `valid_page` leaves
out one of its points, `assertion failed`.

## 50. Verus: a proof of the read accessors of a page

`validate` promises that no accessor can panic on a page it accepts. The
proof of section 49 says what such a page is. This one covers the
accessors that read it, and shows that `search` finds the right place.

| Function | Proved |
|---|---|
| Each function named below | No panic, no index out of bounds, no overflow, and the loops end |
| `prefix`, `key`, `key_into`, `value`, `child`, `free_space`, `used` | Each returns what the spec function of the format says |
| `search(p, k)` gives `Ok(i)` | The key of entry `i` is `k`, every key before `i` is below `k`, and every key after it is above |
| `search(p, k)` gives `Err(i)` | Every key before `i` is below `k`, and every key from `i` on is above it |
| `route(p, k)` | The last entry whose key is not above `k`, or entry 0 if there is none |
| `head`, `shared`, `shared_start` | `head` is the number of the first eight bytes, filled with zeros. `shared` is the length of the common beginning. What `shared_start` leaves out, `k` and every key from entry 1 on start with |

`readers_keep_their_contracts` in the proof file puts it together: on a
page for which `valid_page` holds, each reader may be called for every
entry, and `search` and `route` for any key.

How the proof of `search` goes:

1. Neighbours rise on a valid page, so any earlier key is below any later
   one.
2. Two keys that start with the same bytes order as their rests do. So the
   prefix of the page, and what the keys of an interior page share, can be
   left out of each compare.
3. Keys whose `head` numbers differ order as the numbers do. The word read
   from the page, with what lies after a short key set to zero, is the
   `head` of that key.
4. The loop keeps: the keys before `lo` are below `k`, and those from `hi`
   on are above. If the first key was left out, it is compared at the end.

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each, one on each loop, and four hint lines: one in `head`, three in `search` | `src/tree/page.rs` |
| The spec functions, the contracts, the lemmas | `src/tree/page/proof.rs` |
| Trusted, new: `u64::from_be_bytes` returns the number whose bytes, the highest first, are the 8 bytes given (`be64`). `vstd` has no contract for it | `src/tree/trusted.rs` |

It also trusts the order of byte slices (`std_orders_bytes`, section 49)
and `vstd`'s contracts for the other operations used, such as
`starts_with`, `get` with a range and `extend_from_slice`.

What the callers must keep. Verus checks them only in callers that have a
contract: most of `page.rs`, and outside it `delta::apply` (section 55).
Each line follows from `valid_page(p)`, `i < nslots(p)` and, for `value` and
`child`, the kind of the page:

| Function | Asked | Why it holds |
|---|---|---|
| `prefix` | The header and the prefix lie in `p` | A page has at least 4 KiB, and the two take at most 287 bytes |
| `gap`, `free_space` | The slot array ends at or below the heap | It does in a valid page, and in one that `init` just made. `open_entry` and `split` also call them on a page they are building, whose header is right at each of these calls |
| `used` | The header is as `valid_page` says | Its callers, `core.rs`, `split_point` and `full_used`, have a page between two changes |
| `key`, `key_into` | Slot `i` and entry `i` are as `valid_page` says | `i` is below `nslots(p)`: it comes from a loop, or from `search` or `find_le` with no change of the page since, or it is the first or last entry of a page known to have one |
| `value` | The same, and `p` is a leaf | The page is at level 0, and `validate` ties kind to level. On the way down the tree, a page of another level than its parent says is refused: by `install` when it comes from the device, by `resident` and `resident_for_scan` when it is in memory already. `delta::apply` gets a leaf, because `install` refuses a chain on any other page. For a page found in another way, the kind is not shown here |
| `child`, `child_at` | The same, and `p` is an interior page | The page is above level 0, by the same checks and with the same limit. `i` can also come from `route`, be the entry before that one or a neighbour checked against `nslots(p)`, or be the place in its parent that a checkpoint noted for a page: the parent is copied before it changes. `del_range_in` reads `child` after it removed entries, but only entries above `i` and below `j`: `i` stays in its place, and entry `j` moves down to `first` |
| `search`, `route` | The header is right, and the entries are as `valid_page` says | A page between two changes. An interior page without an entry is allowed: then `search` gives `Err(0)` and `route` gives 0 |
| `child(p, route(p, k))` | The interior page has an entry | `validate` refuses one without, and the tree drops a page in the step that empties it |
| `joined` | The two lengths can be added | Only `key` calls it |
| `ChildRef::read` | 12 bytes | Only `child` calls it |
| `shared_start` | As `search` | Only `search` calls it |

That a page stays valid when it changes is proved only for `rebuild`, for
`clear` of a leaf (section 51), for the two inserts (section 52), for
`set_value`, for `remove` unless it takes the only entry of an interior
page (section 53), and for `split` unless it leaves an interior page
without an entry (section 54). Outside `page.rs`, it is proved
only for `delta::apply` that the caller passes an `i` in range and a page of
the right kind. `split_point` reads a page too and has no contract yet.
`ChildRef::write` is marked `external`: Verus does not look at it, and
nothing proved here calls it.

Test: a wrong body is refused. If `value` starts at the key, if `search`
takes equal numbers as equal keys, or if `route` gives `i` for `Err(i)`,
Verus says `postcondition not satisfied`; if `search` does not invert the
mask of a short key, `invariant not satisfied at end of loop body`; if it
sets `lo = mid`, `decreases not satisfied at end of loop`. If the contract
of `search` lets the key at `i` be `k` after `Err(i)`, `assertion failed`.

## 51. Verus: a page as a map, kept by `rebuild` and `clear`

Sections 49 and 50 are about a page that is only read. This one is about
the first two functions that change one. The others call them: an insert
and a split may go through `rebuild`, a split and the last remove through
`clear`. Section 52 goes on with the inserts, section 53 with `remove`
and `set_value`, section 54 with `split`.

The proof needs a word for what a page holds:

| Spec function | Says |
|---|---|
| `view_of(p)` | The page as a map. Each key leads to the bytes of its entry after the key: the value in a leaf, the 12 bytes of the child in an interior page. `rest_is_value_or_child` proves that these are what `value` and `child` return |
| `same_entries(old, new)` | Entry `i` of `new` has the key of entry `i` of `old`, and the same bytes after it, for every `i`. The two maps are then equal |
| `whole_page(p)` | `valid_page(p)` without one point: an interior page may have no entry |

| Function | Proved |
|---|---|
| `le16(v)`, `put_u16(p, at, v)` | The two bytes hold `v`, if it is at most 65535, and `put_u16` changes no other byte |
| `rebuild(p, q)` | A whole page stays whole, and a valid page valid. The prefix has `q` bytes, those that the keys share; there are no holes, and the size and the other header fields stay. Each entry keeps its index, its key and the bytes after it, so the map stays too |
| `clear(p)` | The page is whole and has no entry, no prefix and no holes. Its map is empty; the size and the other header fields stay. A leaf is then valid |

`clear` does not give a valid interior page, because `valid_page` and
`validate` refuse one without an entry.

`writers_keep_their_contracts` in the proof file uses both as `open_entry`
and `remove` do, on any valid page with an entry.
`rebuild_takes_any_prefix` calls `rebuild` with any prefix that it allows,
as `insert_leaf` and `tidy`, the last step of a split, do.

How the proof of `rebuild` goes:

1. The first loop packs the entries into `heap`, one after the other. Entry
   `j` starts at the sum of the lengths before it (`packed_of`).
2. `heap` goes to the end of the page in one piece.
3. The second loop gives each slot the place of its entry. It finds the
   next one by the length it reads from the page.
4. An entry whose key lost bytes to the prefix, or got bytes back from it,
   has the same key with the new prefix and the same bytes after it. Two
   keys that lose or get the same bytes at the start order as before.

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each, one on each loop and one on `MAX_PREFIX`, one for the solver budget of `rebuild`, and four hint lines: one in `put_u16`, three in `rebuild` | `src/tree/page.rs` |
| The spec functions, the contracts, the invariants of the loops, the lemmas | `src/tree/page/proof.rs` |
| Trusted, new: `u16::to_le_bytes`, in the words that section 48 has for `u32` and `u64` | `src/io/trusted.rs` |

It also trusts `to_vec` (section 42) and `vstd`'s contracts for the other
operations used, such as `extend_from_slice`, `truncate`,
`copy_from_slice` and slices of slices.

What the callers must keep. Verus checks it at each call, because the
callers have contracts too (sections 52 to 54); only the call of `put_u16`
in `init` is read from the code. `clear` asks for a right header: `remove`
calls it on a valid page, and `tidy` on a whole one. `put_u16` asks that the
two bytes lie in the page: its callers write to the header, or to a slot of
a page that has the room for it. `rebuild(p, q)` asks what the table says:

| Asked | `open_entry`, with the prefix the page has | `insert_leaf`, with `best_prefix(p, Some(k))` | `split`, with `best_prefix(p, None)` |
|---|---|---|---|
| The page is whole | Its callers pass a page between two changes, one that `init` made, or one just rebuilt. The page that `split` fills has no holes and never gets to `rebuild` here | The page is valid, and `open_entry` was not called or gave `None` before it wrote | Left: the entries that moved away are counted as holes. Right: whole entries were copied to an empty page, in order |
| `q` is at most `MAX_PREFIX` | The length is read from one byte | `best_prefix` ends with that limit | The same |
| Only a leaf has a prefix | The header is right | `best_prefix` gives 0 for an interior page | The same |
| A longer prefix: every key starts with it | It is not longer | The keys are sorted, so what the first and the last share, all share | The same. With one entry `q` is 0 |
| The slots and the entries fit | They take what they take now | It counts them on the line before | With two entries or more the prefix gets no shorter, so no entry grows. One entry grows by the bytes that the prefix loses |

Not proved: anything about `init`. `remove` and `set_value` have section 53,
`split` has section 54.

`rebuild` has a line that gives the solver four times its usual budget.
With Verus 0.2026.12.20 the proof takes two thirds of the usual one, and
lemmas that it does not use can push it over.

Test: a wrong body is refused.

| Mistake | Verus says |
|---|---|
| `rebuild` writes the old key length, or leaves the bytes that went into the prefix in the entry, or does not put the old prefix back | `invariant not satisfied at end of loop body` |
| `rebuild` gives every slot the first entry | The same |
| `rebuild` leaves the holes counted | `invariant not satisfied before loop` |
| `clear` keeps the prefix or the holes, or changes the magic | `postcondition not satisfied` |
| `put_u16` writes one byte further | `precondition not satisfied` |
| The contract of `rebuild` leaves out the entries or the map, or that of either leaves out the other header fields | `assertion failed` |
| The contract of `rebuild` promises the entries or the map only if the prefix stays | `postcondition not satisfied` |
| The contract of `clear` calls an interior page without an entry valid | `postcondition not satisfied` |
| `view_to` leaves out the last entry | `postcondition not satisfied` |

## 52. Verus: one entry more, by `insert_leaf` and `insert_child`

Both inserts keep a page valid and add one entry to its map, or return
`false` and leave every byte as it was.

| Function | Proved |
|---|---|
| `insert_leaf`, `insert_child` give `false` | The page is unchanged, byte for byte |
| They give `true` | The page is valid and has one entry more. Entry `i` has the key and the value, or the child. Every other entry keeps its key and what follows it, at the same index below `i` and at the next one from `i` on. The map is the old one with the new key. The size, the kind, the level and the other header fields stay |
| When `insert_child` gives `true` | Exactly if `free_space(p)` has room for the entry and its slot |
| When `insert_leaf` gives `true` | At least if the entry fits with the prefix that the page has |
| `open_entry(p, i, len)` | `None` exactly if the room is not there; the page is then unchanged. After `Some(off)`, slot `i` names `len` free bytes at `off`, and every other entry is in its place |
| `best_prefix(p, extra)` | A prefix that the page may get, and that `extra` starts with. Not that it is the longest |
| `used_with(p, q)`, `full_used(p)` | The bytes that `rebuild(p, q)` leaves in use; the bytes in use if every key had the prefix in it |
| `put(p, at, part)` | The bytes of `part` lie at `at`, and no other byte changes |
| `len16`, `put_leaf`, `put_child` | The lengths, the key and the value or child lie at `off` as an entry, and no other byte changes |

How the proof goes:

```
 valid page --open_entry--> opened: the slot is there, --put_leaf / --> valid page,
     ^                      the entry is not written     put_child      one entry more
     |
     +-- rebuild with the best prefix, if the entry does not fit as the page is
```

1. `opened` says what the page is between the two steps. It is not valid
   then: slot `i` names bytes that are no entry yet.
2. `written_in` closes the gap: bytes of an entry with the key `k`, written
   into that room, make the page whole again. It asks for the bytes, not
   for the function that wrote them.
3. The keys still rise, because `i` is the place of `k` as `search` gives
   it. So the caller must pass that place.
4. `insert_leaf` has two ways to the same end. `rebuilt_from` covers both:
   the page as it was, or as `rebuild` wrote it with another prefix.

Three functions in the proof file use the contracts as the tree does.
`a_leaf_takes_a_key_at_its_place` gives `insert_leaf` the place that
`search` returned. `a_new_root_takes_two_children` fills an interior page
without an entry; there is room for both children.
`a_full_parent_stays_as_it_is` is the refused insert before a split.

| Part | Where |
|---|---|
| The ten functions of the table, as they ship, with one attribute line each, and ten hint lines | `src/tree/page.rs` |
| The spec functions, the contracts, the lemmas | `src/tree/page/proof.rs` |
| Trusted | Nothing new. The proof uses `to_le_bytes` (`src/io/trusted.rs`), the order of byte slices (section 49) and `vstd`'s contracts, such as that of `copy_within` |

What the callers must keep. Verus checks them for `delta::apply` only
(section 55); the other reasons are read from the code:

| `insert_leaf` asks | `put_in` | `delta::apply` | `merge` |
|---|---|---|---|
| A valid leaf | A leaf in memory: `validate` accepted it, or `init` made it, and only `page.rs` changed it. `remove` and `split`, which may run before, keep a leaf valid (sections 53 and 54) | The same: its first pass calls only `set_value` and `remove` | The same; each turn of its loop is an insert |
| A key of at most `max_key` bytes | `check_entry` refuses a longer one before the batch changes anything | It returns an error for a longer one | It is a key of a valid page of the same size |
| A value of at most 65535 bytes | `check_entry`: key and value take less than a quarter of a page | Its length was read from two bytes | It lies in a page |
| `i` is the place of the key, and the key is not there | `Err(i)` of `search`; or `Ok(i)`, and `remove` took that entry away; or `expect_err` of `search` after a split | `Err(i)` of `search` | `i` is the end of the left leaf, and the keys of the right one rise. That they are above those of the left one is the order of the tree. **A damaged interior page can break it** (issue #112): the left leaf is then not sorted |

| `insert_child` asks | `add_child`, for a new root | `add_entry` |
|---|---|---|
| An interior page as `valid_page` says. It may have no entry | `init` just made it, at a level of 1 or more | An interior page in memory, as above. `add_child` may have removed entry 0 |
| A key of at most `max_key` bytes | The empty key, and a key of the tree or of the put | A key of the tree or of the put |
| `i` is the place of the key, and the key is not there | The empty key goes first. The second is above it: it is never empty, because the left half has a lower key or gets one | The place after the child that was split: its keys lie between its own separator and the next one, as `locate_in_range` checked before the batch changed anything. Entry 0 goes back below the others, under a lower key. After a split of the parent: `expect_err` of `search` |

`full_used` asks for a right header: `merge` passes two leaves in memory.
One test breaks the third row on purpose: it builds a damaged tree
(`the_check_finds_a_child_that_holds_keys_of_the_next_one`).

`split` calls two of the helpers, `open_entry` and `best_prefix`. Section 54
proves that it gives them what they ask for.

Not proved: that the other callers keep this, the order of the tree among them;
`init`; that `best_prefix` finds the longest prefix, and so that
`insert_leaf` gives `false` only if no prefix makes the entry fit. The
`assert!`s of the tree that an entry fits after a split rest on the tests.

Test: a wrong body and a weaker contract are refused.

| Mistake | Verus says |
|---|---|
| `put_leaf` writes the value length first; `open_entry` keeps the old count, does not move the slots, leaves the heap start, or gives the slot another place | `postcondition not satisfied` |
| `put_child` writes the checksum before the address | `precondition not satisfied`, at the hint |
| `open_entry` forgets the two bytes of the slot, or does not rebuild a page with holes | `precondition not satisfied` |
| `insert_leaf` counts the header as room, or cuts the old prefix from the key after `rebuild` | `precondition not satisfied` |
| `insert_leaf` rebuilds before it counts and then gives `false`, does not look at the prefix, or inserts at the next index | `postcondition not satisfied` |
| `insert_child` makes the room and writes nothing | `postcondition not satisfied` |
| `best_prefix` has no limit, asks the second key and not the last, or ignores the new key; `used_with` adds the product; `full_used` counts the prefix twice | `postcondition not satisfied` |
| The contracts of the inserts leave out the map, the later entries, the other header fields, the child, or that `false` changes nothing | `assertion failed` |
| The contract of `insert_child` forgets the slot | `postcondition not satisfied` |
| `insert_leaf` does not ask for the place of the key, or for its length | `precondition not satisfied`, at the hint |

## 53. Verus: `remove` and `set_value` keep a page valid

Two more changes of entries, on the spec functions of section 51.

| Function | Proved |
|---|---|
| `remove(p, i)` | The map loses the key of entry `i` and nothing else |
| `remove(p, i)`, more than one entry | The entries before `i` keep their index, those after it move down by one. The free space grows by the entry and its slot. Size, kind, level, the prefix and the other header fields stay |
| `remove(p, i)`, the only entry | The page is as `clear` leaves it: no prefix, the whole body free |
| `set_value(p, i, v)` gives `true` | `v` is as long as the old value. The map has `v` at the key of entry `i`. No byte outside the value changed, and each entry keeps its index |
| `set_value(p, i, v)` gives `false` | `v` has another length, and no byte of the page changed |

The page is valid after both, with one exception: an interior page that
lost its last entry. `valid_page` and `validate` refuse one, so for it the
contract gives `whole_page`, as that of `clear` does.

Two functions in the proof file use the contracts as a caller does.
`set_value_and_remove_keep_their_contracts` tries `set_value` on a valid
leaf and removes the entry if that gives `false`, as `put_in` and
`delta::apply` do. `remove_takes_any_page` removes any entry of any valid
page.

How the proof goes:

1. An entry whose bytes did not change, and that starts where it did, has
   the same key and the same bytes after it, whatever its index is
   (`stays`).
2. The slots lie below the heap, and entries share no byte. So `remove`
   touches no entry, and `set_value` none but entry `i`.
3. `remove`: each slot from `i` on is the old slot after it. The keys still
   rise where entry `i` was, because any earlier key is below any later
   one. If entry `i` was the lowest of the heap, every other entry starts
   at or above its end, so the heap may start there.
4. Two entries of a page have different keys, so the map loses or changes
   one key only.

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each, and four hint lines: three in `remove`, one in `set_value` | `src/tree/page.rs` |
| The contracts and the lemmas | `src/tree/page/proof.rs` |
| Trusted, new | Nothing. `copy_within` and `copy_from_slice` have a contract in `vstd` |

What the callers must keep. Verus checks them for `delta::apply` only
(section 55). Both ask for a valid page and an `i` below `nslots(p)`, and
`set_value` for a leaf. A page in memory is valid between two changes: it
comes from `validate`, or from `init` and the functions of `page.rs`
(section 49).

| Caller | Why it holds |
|---|---|
| `put_in`, both | The path to a key ends at a leaf, and `i` is what `search` found in it. `remove` runs only after `set_value` gave `false`, so the page did not change |
| `delta::apply`, both | `install` calls it on a page that passed `validate`, and refuses a chain on a page that is not at level 0. `i` is what `search` found. Both are called in the first pass only, where nothing else changes the page. From the second list of a chain on, the page is what the inserts of the first left, and they keep it valid (section 52) |
| `del_in` | `i` is what `search` found in the leaf |
| `del_range_in`, a leaf | `i` goes down from at most `nslots(p)`, so each `i` is still an entry. A leaf without an entry is valid |
| `del_range_in`, an interior page | `i` goes down from at most `nslots(p)`. The page is on the way to at least one end of the range, and the entry of that child stays, so the page is never without an entry |
| `add_child` | It has just read entry 0 of the parent. If that was the only one, the page is not valid until `add_entry` puts one in, which is the next step |
| `merge` | It takes only neighbours below `nslots` of the parent |
| `unlink` | `index` is the entry through which the path went down, and the page did not change since. If that empties the page, `unlink` drops it |

Not proved: that the other callers keep this, and anything about `init`.

Test: a wrong body or contract is refused.

| Mistake | Verus says |
|---|---|
| `remove` does not lower the count, does not move the slots, or moves one slot too few | `precondition not satisfied` |
| `remove` does not count the hole, does not move the heap start, or takes an entry that is not the lowest for the lowest | The same |
| `set_value` does not compare the lengths, writes over the key, or gives `true` and writes nothing | The same |
| `set_value` changes a byte and then gives `false` | `postcondition not satisfied` |
| The contract of `remove` calls an interior page without an entry valid, or leaves out the entries, the map, the free space or the other header fields | The same |
| The contract of `set_value` leaves out the map, the entries, or that `false` leaves the page as it was | `assertion failed` |

## 54. Verus: one page becomes two, by `split`

`split(left, right, at)` moves the entries of `left` from index `at` on to
the empty page `right`. No entry is lost.

| Function | Proved |
|---|---|
| `split`: the pages | Both are whole. Both are valid, but for an interior page that got no entry: the left one if `at` is 0, the right one if `at` is the number of entries. The size, the kind, the level and the other header fields of each stay |
| `split`: the entries | The left page keeps the entries below `at`. The right one has the others, in their order. Each has its key and what follows it |
| `split`: the maps | Every key of the left is below every key of the right. The two maps together are the map before |
| `tidy(p)` | The page stays whole and has no holes. Every entry keeps its index, its key and what follows it, so the map stays |
| `best_prefix(p, None)`, new | With two entries or more, the prefix is no shorter than the one the page has |

How the proof goes:

```
 left:  whole --------------- count and holes --> whole --tidy--> no holes
          | entries at..n, one each turn
          v
 right: empty --the prefix--> whole, one entry more each turn --tidy--> no holes
```

1. The loop keeps (`moving`): the left page is as it was, and the right one
   is whole and holds the entries `at..i` under the same prefix. So the
   bytes of an entry can be copied as they are.
2. Each turn is an insert at the end: `open_entry` makes the room, and
   `written_in` of section 52 says that the page is whole with the entry in
   it. The room is there, because the left page held all these entries.
3. The left page then has fewer slots, and the bytes that moved away are
   counted as holes. It is whole again (`halves`).
4. `tidy` calls `rebuild`, which asks that the result fits. With two entries
   or more no entry grows, because the prefix gets no shorter. One entry
   grows by what the prefix loses.

`tidy` was the body of a loop over both pages. Verus takes a loop over an
array of `&mut`, but cannot prove anything through it.

Two functions in the proof file use the contract as the tree does.
`a_full_leaf_is_split` searches both halves for a key and inserts it, as
`put_in` does with one of them. `a_full_parent_is_split` splits an interior
page: both halves are valid if `at` lies between two entries.

| Part | Where |
|---|---|
| `split` and `tidy`, as they ship, with one attribute line each, one on the loop, and four hint lines | `src/tree/page.rs` |
| The spec functions, the contracts, the lemmas | `src/tree/page/proof.rs` |
| Trusted | Nothing new |

What the caller must keep. Verus does not check it; the reasons are read
from the code. The one caller is `split_page`, for `put_in` and
`add_entry`:

| `split` asks | Why it holds |
|---|---|
| `left` is a whole page | A page in memory: `validate` accepted it or `init` made it, and only `page.rs` changed it. The insert just before gave `false` and changed nothing (section 52). `remove`, which may run before that, leaves a whole page (section 53) |
| `at` is at most the number of entries | It comes from `split_point` on the same page, which gives 0, the number of entries, or a place between them |
| `right` has a right header, no entry, no prefix and no holes, and its heap starts at the end of the page | `new_page` just made it with `init` |
| `right` has the size and the kind of `left`, and a level that fits | `split_page` passes the kind and the level of `left` to `new_page`, and all pages of a tree have one size |

Not proved: that the caller keeps this; `init` and `split_point`; that
`add_entry` never gets an empty half, whose first key it would read; that an
entry fits after one split.

Test: a wrong body and a weaker contract are refused.

| Mistake | Verus says |
|---|---|
| The loop of `split` starts at `at + 1` | `invariant not satisfied before loop` |
| `split` copies an entry from one byte too low | `invariant not satisfied at end of loop body` |
| `split` does not copy the prefix, does not set the new count of the left page, or does not count the holes | `precondition not satisfied`, at a hint |
| `split` does not tidy the right page; `tidy` does not clear a page without an entry | `postcondition not satisfied` |
| `tidy` writes the page without a prefix | `precondition not satisfied`: it may not fit |
| The contract of `split` turns the order of the keys, or calls the left page always valid | `assertion failed`, in `halves` |
| The contract of `split` leaves out the map, or the other header fields | `assertion failed`, in `a_full_leaf_is_split` |
| `split` does not ask for the limit of `at`, or where the heap of the right page starts | `postcondition not satisfied`, in `split_begins` |
| The contract of `best_prefix` leaves out its new line | `requires not satisfied`, in `tidy_fits` |

Before the proofs of section 53 were in the file, a contract that calls the
left page always valid also made the proof of `view_with_one_more` fail, a
lemma of the inserts that does not use it. Section 55 says what keeps such
an edit from breaking it now.

## 55. Verus: a list of changes applied to a leaf, by `delta::apply`

When a leaf is read, `Core::install` applies the entries of its delta chain
to it with `delta::apply(p, changes)`. The changes are bytes that came from
the device.

| | Proved, for a valid leaf `p` and any bytes `changes` |
|---|---|
| Always | It returns: no panic, no index out of bounds, no overflow, and the loops end |
| `Ok`: the page | It is a valid leaf of the same size |
| `Ok`: the list | It is whole changes up to its last byte |
| `Ok`: the map | A key that no change names is as it was. A key that a change puts has the value of that put. Any other key that a change names is gone |
| `Err` | Nothing about the page: it must not be used |

For a list that names each key once, this is the old map with the changes
applied. The tree writes only such lists: `entry_changes` drops repeated
keys, and `merge` keeps the last change of each key. A list that names a key
more than once can only come from outside, and the contract covers it too.
That `Ok` comes back is read from the code; what holds after it is proved,
and that the second list never gives `Ok`:

| List | `apply` gives, if the changes fit |
|---|---|
| Two puts of one key, with the same value | `Ok`: the key has the value |
| Two puts of one key, with different values | `Err` |
| A delete and a put of one key | `Ok`: the key has the value, **also if the delete is the later one** |
| Two deletes of one key | `Ok`: the key is gone |

How the proof goes:

```
 old map --pass 1: remove, or write in place--> a named key: nothing, or the value of a put --pass 2: insert--> new map
```

1. `pass` is one pass over the list, and `passing` is what holds in it.
   The first pass leaves of a named key nothing, or the value of one of its
   puts. The second only adds puts, and the map has every put it has read.
   The contract of `apply` follows from the two.
2. Before a change is read, `reads_one` says what may follow: whatever
   `search` finds, the page functions may be called, and with the page that
   each of them leaves, `passing` holds for the rest of the list.
3. A proof in `delta` cannot read the contracts of `set_value`, `remove` and
   `insert_leaf`, because they name private constants of `page`.
   `leaf_changes`, in the proof file of `page`, says them again in the words
   of the map.

`pass` was the body of a loop over `[false, true]`. Verus takes that loop,
but an invariant cannot say which of the passes has run.

Two functions in the proof file use the contract.
`apply_keeps_its_contract` applies two lists one after the other, as
`install` does for a chain. `applied_examples` shows that a list of one
change leaves one possible map, and that a put wins over a later delete.

| Part | Where |
|---|---|
| `apply` and `pass`, as they ship, with one attribute line each, one on the loop, and one hint line | `src/tree/delta.rs` |
| The contract, the invariant, the lemmas | `src/tree/delta/proof.rs` |
| `leaf_changes` | `src/tree/page/proof.rs` |
| Trusted | Nothing new |

What the caller must keep. The one caller is `install`, and Verus checks it
there (section 64):

| `apply` asks | Why it holds |
|---|---|
| `p` is a valid page | For the first list of a chain: `validate` has just accepted it, and `install` only read it since. For a later one: `apply` gave `Ok` for the list before, or `install` has returned the error |
| `p` is a leaf | `install` refuses a page of another level than its parent says, and a chain on a page that is not at level 0. `validate` ties kind to level |

Not proved: that `apply` gives `Ok` for whole changes that fit, because the
contract says only what holds after an `Ok`; that the changes fit; that the tree names each key once in a list; anything about
`merge`.

Test: a wrong body and a wrong contract are refused.

| Mistake | Verus says |
|---|---|
| The first pass removes nothing, or the second compares only the lengths of the values | `invariant not satisfied at end of loop body` |
| `pass` does not check the length of a key | `precondition not satisfied`, at `insert_leaf` |
| `apply` runs only the first pass, or the passes in the other order | `postcondition not satisfied` |
| Damaged changes end the pass with `Ok` | `postcondition not satisfied` |
| The contract promises the same on `Err`, or that the map did not change | `postcondition not satisfied` |
| The contract does not ask for a leaf | `invariant not satisfied before loop` |
| The contract leaves out the values of the puts | `assertion failed`, in `applied_examples` |
| `leaf_changes` leaves out that the map has no key that `search` did not find | `assertion failed`, in `reads_one` |

`lands`, a lemma of `rebuild`, and `view_with_one_more`, one of the inserts,
lie near the limit of the solver: edits that have nothing to do with them
made them fail. Verus now checks each in a solver of its own
(`spinoff_prover`).

## 56. TLA+: a model of the log ring

The model of section 46 says what the log and the tree do together, and
takes a unit of the log as one block. This one looks inside the log, in
`wal` alone: units of several blocks, the pad unit before a wrap, a torn
unit and its clear, the chain of checksums, and release.

| Part | Where |
|---|---|
| The model, and what TLC checks | `src/wal/model/Wal.tla` and `Wal.cfg` |
| Deliberate mistakes that TLC must report | `src/wal/model/Wal.mistakes` |
| What the crash tests of `wal` did, replayed against the model | `src/wal/model/trace/WalTrace.tla` and `WalTrace.cfg`; `src/wal/tests/tape.rs` records it |
| Changed traces that TLC must refuse | `src/wal/model/trace/WalTrace.mistakes` |
| The command | `scripts/tla.sh`, which runs both models |
| The model names no layer above `wal` | `tests/layers.rs` |

```sh
scripts/tla.sh
#   821362 states generated, 129118 distinct states found, 0 states left on queue.
#   mistake reported by Torn: the first unit after a torn one is written without the clear
#   ... each mistake with the steps that lead to it
#   accepted by the model: 64 traces of a_crash_does_not_bring_back_a_record_that_the_crash_before_lost
#   ... the traces of each crash test
#   changed trace refused at <<"durable", 1>>: `durable` returned before its unit was synced
#   ... each changed trace
```

TLC needs about 10 seconds for the model, and half a minute more for its
mistakes.

### A block, and a torn unit

A power loss keeps or loses each block that no sync covered, each alone.

| On the device | In the model |
|---|---|
| The first block of a unit | Its LSN, the checksum of the unit before, its records, and what each later block must hold. This is what the checksum covers |
| A later block | A fill. With the one fill of `Wal.cfg`, the later blocks of all units are the same |
| A pad unit | One block, though it covers the rest of the ring |
| The checksum | A value that two units share only if all their bytes are the same |

A unit is whole if its later blocks hold what the first one says. So a torn
unit can become whole: a later unit at its place has the same fill in the
block that was lost.

```text
block             0          1        2
unit A, torn      header A   fill     (lost)      the crash kept blocks 0 and 1
unit B            header B   fill     fill        written at the same place
after a crash     header A   fill     fill        only block 2 of B was kept: A is whole
```

The code clears the header of A, and syncs that, before it writes B.

### The steps

| Step | In the code |
|---|---|
| `AppendRecord` | `Wal::append`: the record starts a group or joins the last one, if `State::needed` finds room |
| `StartUnit` | `Wal::durable` takes the oldest group, and a pad unit if the unit does not fit before the end of the ring |
| `Clear`, `SyncClear` | `Wal::clear` of a torn unit, before the first write after an open |
| `WriteUnit`, `Sync` | The write of the pad unit and its sync, then those of the unit |
| `Take` | `Wal::position_after`, for an LSN that is durable. The caller holds the position from then on |
| `Release` | `Wal::release` up to a position that the caller holds. It gives up those before it |
| `Crash` | The power is lost, then `Wal::open` from any position that the caller holds |
| `Create` | `Wal::create` over an old log with the same id. Without this step a replay by LSN alone would pass, and the chain would be there for nothing |

### The rules

| Rule | What TLC checks |
|---|---|
| `Replay` | Whatever blocks a crash keeps, and from whatever held position the log is opened: the records from there on come back in order, with no gap and none that the log did not have, and every durable one is there |
| `Position` | `Wal::position_after` a durable LSN skips no record, also while a unit is written |
| `Torn` | A unit that an open found torn is not whole in any later state |

The position in a root slot is one that the caller holds. So by `Position`
and `Replay`, a replay from any slot's position gives what the slot needs.
The model does not say who the caller is.

### The mistakes

| Rule | The mistake |
|---|---|
| `Torn` | The unit after a torn one is written without the clear, or before the clear is synced |
| `Replay` | A unit is written before its pad unit is synced |
| `Replay` | A unit counts as durable before its sync |
| `Replay` | Replay does not compare the checksum of the unit before |
| `Replay` | The room for a record leaves out the pad unit |
| `Position` | Release gives back every unit, also the one that is being written |
| `Replay` | A new log does not clear the first block |
| `Position` | A position taken while a unit is written skips that unit |

### The traces

The three crash tests of `wal` record their runs, as those of `kv` do. The
numbers are the real ones: rings of 256 and 1024 blocks, units of up to 60.

| Event | Recorded | Step of the model |
|---|---|---|
| `append` | By the test: the LSN, the records of the last group, the blocks of its unit | `AppendRecord` |
| `start` | At the first write for a unit | `StartUnit` |
| `clear`, `csync` | A block of zeroes is written, and synced | `Clear` of that block, `SyncClear` |
| `pad`, `unit` | A unit is written: its block, its LSN, its records, and a CRC-32C of 31 bits for each later block | `WriteUnit` |
| `sync` | The sync after it came back | `Sync` |
| `durable` | By the test: `Wal::durable` returned | None: the LSN is durable in the model |
| `take`, `release` | By the test: the position, and how many blocks are in use after the release | `Take`, `Release` |
| `open` | By the test: the blocks that the crash kept, where the replay started and ended, and the torn block | `Crash` |

The recorder finds the blocks that a crash kept: of those written since the
last sync, the ones whose bytes are on the device. TLC has nothing to
choose, so a trace is one path, also with 1024 blocks.

The model led to one mistake in the code. A release can come while a torn
unit is cleared. `Wal::durable` then looked for the pad unit in the ring,
where it was no longer, and panicked. Now it keeps the block of the pad unit.

### What the result does not say

| Not covered | Note |
|---|---|
| The code | The traces tie the model to it for the runs of the crash tests only. In them one caller does one thing at a time, and no log is created over another |
| A larger ring | TLC looks at 6 blocks, units of up to 3, 4 records, 2 crashes and 2 logs |
| Bytes | The size of a unit, the numbers in a header and the records in a unit are not in the model. Sections 44 and 45 have proofs of the first two |
| What the caller must do | It opens only from a position that it holds, and syncs the device before it opens a log that a dead process left |
| Two logs that start with the same unit | No two records are the same in the model. A log created over an old one with the same id and the same first unit would get the rest of the old one: `Config::id` asks for a new number each time |
| Bad reads, errors, a crash during `Wal::create`, another log id | Not in this model. Its header lists all that is left out, and why |

## 57. Verus: the bitmap, proved whole

`src/tree/alloc.rs` says which pages are in use. A wrong bit there gives out
a page that still holds data. Every function written in the file that ships
has a contract, and `tests/proved.rs` keeps it so.

The model of a map is the set of its pages in use. The model of `Changes`
is the same set, seen through its base.

| Function | Proved |
|---|---|
| `new` | No page is in use |
| `set`, `clear`, `toggle` | Exactly the named pages change. `toggle` gives `false` for a run that ends outside the map, and changes nothing |
| `toggle_runs` | For any bytes, no index is out of range. `true` exactly for whole runs of pages of the map, and then each run is turned over. After `false` the map is still a valid one of the same size |
| `alloc` | A free page of the map, which is in use then. `None` only if every page is in use |
| `first_free` | A free page of the map. `None` only if every page in the words it was given is in use |
| `is_set`, `free`, `pages`, `eq` | What the model says. Two maps are equal if they have the same size and the same words |
| `to_bytes`, `byte_len`, `from_bytes` | `from_bytes` takes exactly the bytes of a map of that many pages, and gives the map with these words |
| `mark`, `take_changed` | Each word that `set`, `clear`, `toggle` or `alloc` changed since the last call is in the list. `apply` notes nothing. `take_changed` gives these words as they are, and empties the list |
| `run`, `unpack_run`, `runs_of` | A run reads back as it was packed. The runs cover exactly the bits that are set |
| `Changes`: `word`, `set`, `clear`, `apply` | They do to the changed bitmap what the calls of the map do, and `apply` makes the base that bitmap |
| `Changes::to_bytes`, `Changes::runs` | The bytes of the changed bitmap, and the runs of pages in which it differs from its base |

Functions in the proof file use the contracts as the tree does. Three of
them state what a checkpoint and a reopen rely on:

```
 checkpoint:  map --take_changed--> changes, on the saved bitmap = the map --apply--> saved = the map
 whole:       map --to_bytes--> bytes --from_bytes--> the same map
 change list: changes --runs--> runs, each one toggled in the base = the changed bitmap
```

| Function in the proof file | States |
|---|---|
| `changed_words_are_the_map` | The first line, with an `alloc` and a `clear` before it |
| `bytes_give_the_map_back` | The second line, for every valid map |
| `runs_turn_the_base_into_the_bitmap` | The third line, for one change list. `toggle` takes every run |

How the proof goes:

1. **The notes.** The invariant `inv` says that a word in the list is a word
   of the map, and that a word with a mark is in the list. `notes_grow` says
   that a change notes its word and drops no other. So `noted(map, saved)`,
   every word that differs is in the list, stays true while the map changes.
   Then the words of the list, put on `saved`, are the map.
2. **The bytes.** `words_in` reads bytes as words, 8 bytes each. The last
   word may have no bit past the last page: that is the one thing
   `from_bytes` checks beside the length.
3. **The runs.** `turned(runs, a)` says that page `a` is in an odd number of
   the runs, which is what toggling them does. `runs_of` keeps for each page
   that it has looked at: the packed runs and the open one turn the page over
   exactly if its bit is set.

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each, one on each loop, and hint lines where a bit operation or a loop needs a lemma | `src/tree/alloc.rs` |
| The model, the contracts, the lemmas | `src/tree/alloc/proof.rs` |
| Trusted | Nothing new. As before: `u64::div_ceil` and `u64::to_le_bytes`, and what `vstd` says of `std` |

What the caller must keep. Verus does not check it; the reasons are read
from the code of `core.rs`:

| Asked | Why it holds |
|---|---|
| `set` gets a free page of the map, `clear` a page in use | An `assert!` in each stops the program otherwise |
| Every word in which the map differs from `saved` is noted when `take_changed` is called | A new tree starts with both empty and nothing noted. A load clears the notes and copies the map to `saved`. A checkpoint applies its changes to `saved` when it is done; what changed in the map since its freeze was noted then |
| The changes are used with one base, from `take_changed` to `apply` | `saved` changes only in `ckpt_done`, and one checkpoint runs at a time |
| `runs`: at most 2^48 pages | Nothing checks it but a `debug_assert!` in `run`. With pages of 4 KiB that is a device of 2^60 bytes |
| `to_bytes`, `byte_len`: the bytes fit a `usize` | Always, with 64 bits |

Not proved:

- that the callers keep this;
- that a reopen may toggle several change lists in any order. It reads the
  newest first; toggling is an XOR, so the order does not count;
- anything about the derived `Changes::default`, which only a checkpoint with
  nothing to write uses;
- that the list has each word once, and that the runs are in order and as
  long as they can be.

`diff` is test code.

Test: a wrong body and a weaker contract are refused.

| Mistake | Verus says |
|---|---|
| `mark` sets no mark, or does not list the word; `take_changed` does not empty the list | `postcondition not satisfied` |
| `take_changed` leaves a mark, or takes another word | `invariant not satisfied at end of loop body` |
| `eq` does not compare the number of pages | `postcondition not satisfied` |
| `toggle_runs` does not look at the length of the last run | `precondition not satisfied`, at `u64_at` |
| `toggle_runs` goes on after a run that `toggle` refuses | `invariant not satisfied at end of loop body` |
| `to_bytes` or `Changes::to_bytes` writes another word | `invariant not satisfied at end of loop body` |
| `from_bytes` does not check the last word | `precondition not satisfied`, at a hint |
| `from_bytes` refuses a last word with any bit set | `postcondition not satisfied` |
| `runs_of` makes a run longer than an entry holds, or joins two runs over a gap | `invariant not satisfied at end of loop body` |
| `runs_of` leaves out the last run | `postcondition not satisfied` |
| `Changes::runs` takes the word itself, not what differs | `invariant not satisfied at end of loop body` |
| The contract of `set` leaves out the notes | `postcondition not satisfied`, in `alloc` |
| The contract of `from_bytes` says nothing about `None` | `assertion failed`, in `bytes_give_the_map_back` |
| The contract of `runs` does not say that each run has only pages that differ | `assertion failed`, in `runs_turn_the_base_into_the_bitmap` |
| `runs` does not ask for the limit of 2^48 pages | `assertion failed`, in `changed_bits` |

## 58. Verus: the type that holds the tree's steps

`Core<D: Device>` in `src/tree/core.rs` holds every step of the tree that
does not wait. Verus can put a contract on a method only if it knows the
type of `self`, and the traits and types in it. Now it does. Two functions of
the cache, `check_entry` and the functions on the plain numbers of `Core`
have contracts.

The page cache is a type of its own, `Cache<B>` in `src/tree/core/cache.rs`:
the frames, the map by address, the free places, the count of dirty frames
and the clock. `Core` has it in one field and reaches it only through its
functions. It names no `Device`. What also needs the bitmap or the running
checkpoint stays in `Core`. `frame` and `buf` are functions of `Cache`, the
others here are functions of `Core`. The cache has an invariant and more
contracts since: section 63. `Core::install` has one too: section 64.

| Function | Proved |
|---|---|
| `frame(f)` | It gives the frame in place `f`, and does not panic |
| `buf(f)` | Neither `expect` in it fails, nor the index. Nothing about the bytes |
| `check_entry(key, val)` | `Ok` exactly if the key has at most `psz / 8` bytes, and key and value together at most `psz / 4 - 32`. Otherwise `KeyTooLong` or `EntryTooLarge`, the key first, with the length and the limit that it passed |
| `height`, `seq`, `meta`, `page_size`, `fold_skipped` | They give their field |
| `checkpoint_began`, `has_dead` | `true` exactly if there is a checkpoint, or a dead subtree |
| `delta_stats` | The number of entries of the map of delta pages, and the bytes of the chains |
| `free_pages` | What `Bitmap::free` gives (section 57). Outside `alloc.rs` that contract and the validity of the bitmap are closed names: a proof in `core.rs` that needs more needs a lemma of `alloc` first |
| `block_of(addr)` | The address times the blocks of a page, and the product fits in a `u64` |
| `thin` | A third of a page after its header. The difference does not go below zero |
| `dir_page_bytes` | The most whole directory entries that fit in a page after its header, in bytes. At least one, so its callers do not divide by zero |

The last three rest on an invariant of three numbers, `sized` in
`src/tree/core/proof.rs`. `Core::with` sets them, and nothing changes them
after it:

| What holds | Why |
|---|---|
| The page size is between `MIN_PAGE` and `MAX_PAGE` | `blocks_per_page` refuses any other |
| A page has at least one block | `blocks_per_page` refuses a page that is not a whole number of blocks |
| The pages times the blocks of a page fit in a `u64` | The pages are the blocks of the device divided by the blocks of a page |

A lemma proves that these follow from what `blocks_per_page` checks and
`with` computes. That the two functions do so is read and not proved: they
have no contract.

What Verus had to be told:

| Of | Said |
|---|---|
| `IoBuf`, `Device` | That they exist, with `Buf`, `geometry`, `alloc` and `alloc_for_read`. The `async fn`s are left out |
| `AsRef`, `AsMut` | The same, and since `install` has a contract, the bytes of an `IoBuf`: section 64. `std` gives them a bound that stable Rust cannot name, so `lib.rs` turns on a second nightly feature, `sized_hierarchy`, behind `cfg(verus_only)` |
| `Core`, `Cache` | One attribute on each type |
| `Frame`, `Base`, `PageState`, `Want`, `Chain`, `Ckpt`, `Frozen` | Their fields and variants |
| The other types in a field of `Core` | Only that they exist. No contract can speak of their fields. A proof that needs one opens the type first |

| Part | Where |
|---|---|
| The types and the functions, as they ship, with one attribute line each | `src/tree/core.rs`, `src/tree/core/cache.rs` |
| The contracts of the functions of `Core`, `sized`, and the types in the fields | `src/tree/core/proof.rs` |
| The contracts of `frame` and `buf` | `src/tree/core/cache/proof.rs` |
| The traits | `src/io/device/proof.rs` |
| Trusted | `as_ref`, `as_mut`, `geometry`, `alloc` and `alloc_for_read` return for every input, whatever type a caller brings: Verus takes that of a declared member. Of the results, only what section 64 says of `as_ref` and `as_mut` |

**Two impls that Verus does not see.** Verus panics on the impls that
forward `Device` for `&D` and for `Rc<D>`
([verus-lang/verus#3455](https://github.com/verus-lang/verus/issues/3455)).
In `src/io/device.rs` they sit behind `cfg(not(verus_only))`. Every other
build has them, and no body differs. When Verus is fixed, the `cfg` goes
away. Until then `cargo verus` warns that the macro `forward_device` is not
used.

What the caller must keep. Verus does not check it, because no caller has a
contract yet:

| Asked | Why it holds |
|---|---|
| `frame`, `buf`: the invariant of the cache (section 63) | Every function of `Cache` keeps it, `frame_mut` and `pair_mut` if the caller does its part. Of the steps of `Core` that use it, only `install` has a contract |
| `frame`, `buf`: frame `f` holds a page | The index or the `expect` in `frame` stops the program otherwise |
| `buf`: its buffer is not out for a device write | An `expect` in `buf` stops the program otherwise |
| `check_entry`: a page has at least `MIN_PAGE` bytes | `Core::with` calls `blocks_per_page`, which refuses a smaller one |
| `check_entry`: the two lengths add up to a `usize` | No slice of bytes is longer than `isize::MAX`. Verus does not know it |
| `thin`, `dir_page_bytes`: `sized` | The table above |
| `free_pages`: the bitmap is valid | Every function of `alloc.rs` is proved to keep it valid (section 57) |
| `block_of`: the product fits in a `u64` | A lemma proves it from `sized` for every page of the device. `Tree` asks only for such pages: `in_tree` checked the address of a page to read, and the address of a page to write comes from the bitmap or is that of a root slot or its copy |

Not proved: every other function of `core.rs` but `install`, and what `buf`
returns. Four functions on plain numbers are among the first:

| Function | Why it has no contract |
|---|---|
| `max_delta_pages` | `4 * delta_cap` can overflow: section 60 |
| `skip_fold`, `ckpt_reserve` | The contract would ask for a bound that no code keeps, or not far enough: section 60 |
| `blocks_per_page` | It calls `usize::is_power_of_two`, for which `vstd` has no contract. It would need one more trusted line |

Test: a wrong contract and a wrong body are refused.

| Mistake | Verus says |
|---|---|
| `max_entry_of`, in the contract of `check_entry`, has `psz / 4 - 31` | `postcondition not satisfied` |
| `check_entry` refuses an entry of exactly the limit | `postcondition not satisfied` |
| `frame` gives another frame | `postcondition not satisfied` |
| The contract of `frame` does not ask that the frame holds a page | `precondition not satisfied`, at its `expect` |
| The contract of `buf` does not ask for the buffer | `precondition not satisfied`, at its `expect` |
| `buf` loses its attribute line | `cannot use function`, in the proof file |
| `height`, `seq`, `meta`, `page_size` or `fold_skipped` gives something else than its field | `postcondition not satisfied` |
| `checkpoint_began` or `has_dead` gives the opposite; `delta_stats` gives its two numbers the other way round | `postcondition not satisfied` |
| `free_pages` gives one more | `postcondition not satisfied`, and `possible arithmetic underflow/overflow` |
| `block_of` gives the address | `postcondition not satisfied` |
| `block_of` does not ask that the product fits | `possible arithmetic underflow/overflow` |
| `sized` does not bound the pages times the blocks of a page | `postcondition not satisfied`, at the lemma for `block_of` |
| `thin` is a half; `dir_page_bytes` is not a whole number of entries | `postcondition not satisfied` |

## 59. Verus: a page that arrives from the device

`Core::install` takes a page from the device into memory (section 6.2). Its
check uses no state of `Core` but the page size, so it is a function of
bytes: `page::arrives(p, psz, child, level)`. `install` skips a page it does
not want, calls `arrives`, applies the delta chain and adds the frame.

| Proved of `arrives`, for any bytes | |
|---|---|
| Always | No panic. It asks nothing of its caller |
| `Ok` | `p` has `psz` bytes and is a valid page (section 49). It was written to the address `child` names, has the checksum `child` names, over its own bytes, and is at `level` |
| `Ok(n)` | `n` is the checkpoint number in the header |

Not proved: that every good page is accepted, and which error comes back.
That `install` calls `arrives` with what the parent says, and heeds the
answer, is proved: section 64.

The check of a page that is in memory already, `Core::is_named`, is another
one: it takes the checksum from the frame, because a dirty page has none
yet.

Test: without the compare of the checksum, Verus says `postcondition not
satisfied`.

## 60. Verus: what moved into proved functions, and what stays

Verus reads no `async fn` here, and no body that borrows a `RefCell`. So
checks and arithmetic moved out of such code into functions of bytes and
plain numbers, each with a contract. `Core::install` is no such code: its
check moved so that the check has a contract of its own. `install` has one
since: section 64.

| From | To | Functions | Section |
|---|---|---|---|
| `Tree::open` | `src/tree/meta.rs` | `Slot::newer`, `Slot::next_to`, `Slot::bitmap_counts_ok`, `Slot::delta_count_ok`, `in_tree`, `dir_entry` | 42.3 |
| `Tree::open` | `src/tree/alloc.rs` | `Bitmap::toggle_runs` | 57 |
| `Core::install` | `src/tree/page.rs` | `arrives` | 59 |
| `Wal::open` | `src/wal/ring.rs` | `State::replayed`: it was there before, and now also reads the checksum of the unit | 44 |
| `Wal` | `src/wal/ring.rs` | `State::end_write`, `free_blocks`, `bytes_written`, `last_lsn` | 44 |
| `Wal` | `src/wal/ring.rs` | `deliver`, `header_at`, `behind`, `same_header` | 45 |
| `Store` | `src/kv.rs` | `due`, `log_due`, `replay_reaches`, `never_fits` | 42.4 |

Some arithmetic stays, and no proof covers it:

| Where | What it computes | Can it overflow? |
|---|---|---|
| `Tree::open` | The block of a page: its address times the blocks of a page | No: before it follows a chain, `open` compares the page count of the slot with the device, and `in_tree` lets only an address below that count through. So the block is one of the device |
| `Misses::note` in `src/tree/tree.rs` | Four times the cache limit: how often a batch may miss a page | No: the product stops at `usize::MAX` |
| `Wal::read_unit`, `later_unit`, `next_unit` | The bytes of a buffer: the blocks of a unit times the block size | No: a unit of records has at most 64 blocks, and of a pad unit only the first block is read or written |
| `Wal::later_unit` | The walk over the free blocks: `(head.block + next) % blocks`, and the steps of `next` | No, on any real device: the head is in the ring and `next` is below the free blocks, so the sum is less than twice the blocks of the ring |
| `Core::max_delta_pages` | Four times `delta_cap`, by the page size | **Yes**, from `delta_cap = usize::MAX / 4 + 1` on: nothing checks that field of the configuration. A build with overflow checks panics in `create`; a release build wraps: with that value the bound is 0 and no leaf deltas are written, with others, such as `usize::MAX`, it stays large |
| `Core::skip_fold` | One more leaf that could not be loaded | Not in practice: it takes 2^64 failed reads. But no code bounds the count |
| `Core::ckpt_reserve` | The bytes of the delta directory and of the bitmap | Not in practice: the map of delta pages would not fit in memory. But no code bounds its length far enough: the limit for a new entry is a sixteenth of the pages of the device |

The rest of the arithmetic in the async code is counters, times, and sizes
from the configuration and the geometry.

`Core::load` is not async, but has no contract either: only tests look at
its checks.

Nor is it proved that the async code calls the proved functions in the right
order, with the right numbers, and heeds the answer. Only tests look at that,
and not at every case (section 42.4).

## 61. Verus: the hasher of the maps by address, proved whole

The maps and sets by page address use a hasher of the crate's own,
`AddrHasher` in `src/tree/addr.rs`. Every function that ships in the file
has a contract, and `tests/proved.rs` keeps it so.

| Function | Proved |
|---|---|
| All three | No panic, for any bytes, and the loop of `write` ends |
| `write_u64(x)` | The new number is the old one XOR `x`, times `0x9e37_79b9_7f4a_7c15`, modulo 2^64 |
| `finish` | The number XOR its own high half |

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each | `src/tree/addr.rs` |
| The contracts | `src/tree/addr/proof.rs` |
| Trusted | Nothing new. What `vstd` says of `std`: `wrapping_mul`, `chunks`, the slice `..n`, `copy_from_slice`, `u64::from_le_bytes` |

Not proved:

- which number `write` gives. A map by address hashes a `u64`, which goes
  to `write_u64`;
- that the hasher is a valid one for a `HashMap`, that is, that the same
  address always gives the same hash. A proof about a map needs that, and
  section 63 trusts it;
- anything about the derived functions. `default` gives the number that each
  hash starts from;
- that the hashes spread well. A unit test in the file looks at that.

Test: a wrong body is refused.

| Mistake | Verus says |
|---|---|
| `write_u64` has `\|` for `^` | `postcondition not satisfied` |
| `finish` shifts by 33 | `postcondition not satisfied` |
| `write` takes chunks of 9 bytes | `precondition not satisfied`, at the slice of `word` |

## 62. Verus: the writers of a delta page

A checkpoint fills each of its delta pages with `delta::start`, one
`delta::append` per entry, and `delta::seal`. It plans them before with
`delta::room`. The next open reads the page with `delta::entries`.

| Function | Proved |
|---|---|
| All four | No panic |
| `start(p)` | The page counts no entry; the header is in use |
| `room(used, len, psz)` | `used + 24 + len` exactly if that is at most `psz`, otherwise `None`. For any numbers: a sum that overflows is `None` too |
| `append(p, used, e)` gives `true` | Exactly if the entry fits. Its fields and its changes are at the old `used`, `used` is its end, the count is one more, and no other byte changed |
| `append(p, used, e)` gives `false` | The page and `used` are as they were |
| `seal(p, addr, used)` | The header has the magic, `addr`, and `used` as a `u32`. The result is the checksum in the page, and it is that of the rest of the page. The count and the entries are as they were |
| The round trip | A page made by `start`, appends that returned `true`, and `seal` is accepted by `entries` under the address and the checksum of `seal`. `entries` gives the same entries in the same order |

How the round trip is proved:

```
 start            append (true)             seal                  entries
   |                   |                      |                      |
 holds, no entry --> holds, one more --> named_page, the same --> Some(the same)
                     (lemma appended)    (lemma sealed_page)      (its contract)
```

`holds` is the invariant of a page that is being written. It ties the bytes
to a list of entries, and names the place of each one. The function
`a_delta_page_round_trips` runs the shipped code for a list of any length,
up to the first entry that does not fit; its contract says that the entry
does not.

What the callers must keep. Verus does not check it, because no caller has a
contract yet:

| Asked | By | Why it holds |
|---|---|---|
| The page has at least 24 bytes | `start`, `seal` | `Core::blocks_per_page` refuses a page size below `MIN_PAGE`. That the buffer has that length is up to the device |
| The page has at most 2^31 bytes | `append`, the round trip | `Core::blocks_per_page` refuses a page size above `MAX_PAGE`, 32 KiB. The length of the buffer is up to the device here too |
| `used` is what `start` or the last `append` left, and nobody else wrote the page | The round trip. `append` asks only what follows from it: `used` lies in the page, and each counted entry took 24 bytes | The checkpoint has both in local variables from `start` to `seal` |
| The changes of an entry are whole changes | The round trip only | `push_put`, `push_del` and `merge` make them. These have no contract yet. If it did not hold, `entries` would refuse the page |

Small rewrites came first, each plain Rust; the bytes of a page are the
same:

| In | Rewrite | Why |
|---|---|---|
| `room` | A checked sum, and an `if` in place of `Option::filter` | `vstd` has no contract for `filter`. With the checked sum `room` asks nothing of its caller |
| `append` | `u32_at` in place of `try_into` to an array | Verus refuses it |
| `append` | The changes first, then the numbers with `put_u64` and `put_u32` | Verus runs out of resources on six copies into ranges |
| `seal` | The numbers with `put_u64` and `put_u32` | It passed as it was, but with a mistake in another function Verus also ran out of resources here |
| `start` | It writes the count 0 after it filled the page with zeros | No contract says that four zero bytes read as the number 0 |

No trusted line is new.

Test: a wrong body and a wrong contract are refused.

| Mistake | Verus says |
|---|---|
| `start` does not write the count | `postcondition not satisfied` |
| `room` refuses an entry that fits exactly | `postcondition not satisfied` |
| `append` writes the count back without adding 1 | `postcondition not satisfied` |
| `seal` takes the checksum from byte 8 | `postcondition not satisfied` |
| `entries` turns the restart bit over | `invariant not satisfied at end of loop body` |
| The contract of `seal` does not say that the count stays | `postcondition not satisfied`, in `sealed_page` |
| The contract of `append` does not say that a refused entry leaves the page as it was | `loop invariant not satisfied`, in the round trip |
| The round trip does not ask for whole changes | `postcondition not satisfied`, in the round trip |

## 63. Verus: the invariant of the page cache

`Cache<B>` in `src/tree/core/cache.rs` keeps the same facts in more than one
place, and three `debug_assert`s compare some of them. The invariant `inv`
says it for all of them:

| Part | Says |
|---|---|
| The map and the frames agree | An address maps to frame `f` exactly if frame `f` holds the page of that address. So there is one frame per address |
| The count | `dirty` is the number of frames with the dirty mark |
| The free list | It holds exactly the empty places, each once |
| The clock | The hand is at a place, or 0. No page has an install number above `installs` |
| For the proof | `vstd` can speak of the map, and there are fewer than `i32::MAX` places: a frame number is a `u32`, and the clock counts to twice the number of places, in a `usize` that Verus takes as 32 or 64 bits |

With it, "frame `f` holds a page" follows from a lookup. The function
`a_lookup_gives_a_frame` in the proof file looks an address up and calls
`frame`, and asks for nothing but the invariant.

| Function | Proved |
|---|---|
| `new` | An empty cache with the invariant |
| `limit`, `frames` | They give the field |
| `map` | It gives the field, and a lookup of an address in it tells whether its page is in memory |
| `frame`, `buf` | As in section 58 |
| `state_of` | `Absent` exactly if no frame holds the page of the address; `Ready` or `Busy` by the buffer of that frame |
| `dirty_pages` | The number of dirty frames. Its `debug_assert` holds |
| `admit` | The page of the frame is in memory, in this frame with the number of its install. Every other page in memory was there before, in the same frame. The invariant holds |
| `frame_mut`, `pair_mut` | Only the frames that were lent change. The invariant holds again if the caller left the address, the dirty mark and the install number as they were |
| `buf_mut` | Only the buffer of the frame changes, so the invariant holds |
| `take`, `evict` | The place is empty, the map has lost its address, and the invariant holds. Both `debug_assert`s of `evict` hold |
| `add_frame` | The frame is in a place that was empty or is new, the map has its address, and the invariant holds |
| `set_dirty`, `readdress` | Only the mark, or only the address, of that frame changes, and the invariant holds |
| `evict_one` | It does not panic, also for an empty cache. `true` exactly if a page left; that page was clean and its buffer was not out. The invariant holds |
| `make_room` | It ends and does not panic. Each page that left was clean and its buffer was not out; every other frame is as it was. The invariant holds |

Nothing is said about which page leaves, or that one leaves when one can.
That depends on the "used lately" bit, a `Cell`, of whose value the proofs
know nothing. Why the arithmetic of the clock is right:

| Step | Why |
|---|---|
| `(hand + 1) % n` | The loop runs only if there is a place, so `n` is not 0. The result is a place again |
| `2 * n` | There are fewer than `i32::MAX` places |
| `installs - at` | `at` is the number of an earlier install |

Some bodies changed first, in commits with no Verus in them:

| Function | Change | Why |
|---|---|---|
| `readdress` | It sets the address in the frame too, and `Core` no longer does | The map and the frame did not agree between the two steps |
| `pair_mut` | `split_at_mut`; it gives the two frames | Verus does not support `get_disjoint_mut` |
| `take`, `add_frame`, `set_dirty` | `dirty as usize` | `vstd` says nothing of the result of `usize::from(bool)` |
| `dirty_pages` | A loop in `count_dirty` | Verus does not support `flatten` |
| `next_install`, `make_room`, `add_frame` | `install` calls `admit`, which does the three steps | `core.rs` cannot read the contracts of the three: they speak of private fields |
| `evict_one` | `matches!` in place of `is_some_and` | Verus checks a closure on its own, where nothing says that `installs - at` does not go below zero |

| Part | Where |
|---|---|
| The functions, as they ship, with one attribute line each and the calls of the lemmas | `src/tree/core/cache.rs` |
| The invariant, the contracts and the lemmas | `src/tree/core/cache/proof.rs` |
| Trusted, new: `mem::replace` gives the old value back and leaves the new one | `src/tree/trusted.rs` |
| Trusted, new: the hasher of the maps by address is a valid one (`addr_hasher_is_valid`) | `src/tree/trusted.rs` |
| Trusted, new: `Cell::replace` returns. Nothing is said of the value | `src/tree/trusted.rs` |

What the caller must keep. Verus checks it in `install` (section 64). No other
caller has a contract yet:

| Asked | Why it holds |
|---|---|
| The invariant | The functions above keep it. `Core` writes neither the address, the dirty mark nor the install number of a frame through `frame_mut` |
| `frame_mut`, `buf_mut`, `take`, `evict`, `set_dirty`, `readdress`: the frame holds a page | An index or an `expect` stops the program otherwise |
| `buf_mut`: its buffer is not out for a device write | An `expect` stops the program otherwise |
| `pair_mut`: two different frames, and both hold a page | The same |
| `evict`: the page is clean | `evict_one` looks at the mark, and that is proved. No other shipped function calls it |
| `add_frame`: no frame holds the address yet | `install` looks it up first, and `make_room` brings no page in: proved. `new_page` has the address from the bitmap |
| `add_frame`: a free place, or fewer than `i32::MAX - 1` places | Nothing checks it. It is 8 TiB of pages or more |
| `add_frame`: the install number of the frame, if it has one, is not above `installs` | `admit` has just counted it: proved. `new_page` gives none |
| `readdress`: no other frame holds the new address | `touch` has it from the bitmap; `settle` goes back to the address of the version on the device, which was not free |
| `admit`: fewer than `u64::MAX` installs | Nothing checks it. No run lasts that long |
| `make_room`: the evictions so far and the pages in memory add up to less than `u64::MAX` | The same |

Not proved: that the functions of `Core` other than `install` keep what the
table asks.

Test: a wrong body and a wrong contract are refused.

| Mistake | Verus says |
|---|---|
| `new` starts the count at 1 | `postcondition not satisfied` |
| `limit` gives `hand`; `frames` gives an empty slice; `dirty_pages` gives `hand` | `postcondition not satisfied`, for each |
| The contract of `map` says nothing | `precondition not satisfied`, in `a_lookup_gives_a_frame` |
| `frame` or `frame_mut` gives frame 0 | `postcondition not satisfied` |
| `buf_mut` sets the dirty mark too | `postcondition not satisfied` |
| `pair_mut` gives frame 0 for the lower one | `postcondition not satisfied` |
| The contract of `frame_mut` does not ask the caller to leave the dirty mark alone | `assertion failed`, in `lending` |
| `take` leaves the address in the map | `postcondition not satisfied` |
| `evict` does not give the place to the free list | `precondition not satisfied`, at the lemma `emptied` |
| The contract of `evict` does not ask for a clean page | `precondition not satisfied`, at its `debug_assert` |
| `add_frame` gives the number of places, not that of the last one | `precondition not satisfied`, at the lemma `added` |
| `set_dirty` takes off the new mark and adds the old one | `possible arithmetic underflow/overflow` |
| `readdress` does not put the new address into the map | `postcondition not satisfied` |
| `state_of` says `Ready` for a page whose buffer is out | `postcondition not satisfied` |
| `count_dirty` counts the clean frames | `invariant not satisfied at end of loop body` |
| `evict_one` does not look at the dirty mark | `precondition not satisfied`, at `evict` |
| `evict_one` does not look at the buffer; it says `true` and evicts nothing; it says `false` after an eviction | `postcondition not satisfied`, for each |
| The hand moves on without the modulo | `loop invariant not satisfied` |
| The hand moves once before the loop, also in an empty cache | `possible division by zero` |
| `at - installs` | `possible arithmetic underflow/overflow` |
| `admit` gives the frame the number of the next install | `precondition not satisfied`, at `add_frame` |
| `make_room` changes the limit | `postcondition not satisfied` |
| The contract of `evict_one` does not say that the page was clean | `invariant not satisfied at end of loop body`, in `make_room` |
| `add_frame` does not ask for an install number that was given | `postcondition not satisfied`, in the lemma `added` |
| The contract of `frame_mut` does not ask the caller to leave the install number alone | `assertion failed`, in `lending` and `lending_two` |
| A lemma that ends with `false`, from what is trusted of the map | `postcondition not satisfied` |

## 64. Verus: a page enters the cache only after it was checked

`Core::install` takes a page from the device into the cache. Its check,
`arrives`, is proved (section 59), and so is every step of the cache (section
63). The contract of `install` joins the two: it is the first proof that goes
from the bytes of the device to a page in memory.

```
 want, buf ──> in memory already? ──> given up? ──> arrives ──> delta chain ──> admit
                      │ yes              │ yes         │ Err         │ Err         │
                      v                  v             v             v             v
                 Ok, cache as it was ────┘        Err, cache as it was      Ok, page is in
```

| After | Proved |
|---|---|
| `Ok` | The invariant of the cache holds. The cache is as it was, or the page came in |
| `Ok`, and the page came in | `arrives` had accepted the bytes the buffer had at the call: a valid page of the page size, written to the address the caller wanted, with the checksum and at the level the caller wanted. The page was not in memory before. Its frame has that address, and names that version as its base. The buffer in it holds a valid page of the page size, at level 0 a leaf, and is the one that was checked, unchanged, if the page is no leaf or the tree has no delta chain at its address. Every other page in memory was there before, in the same frame |
| `Err` | The cache is as it was |
| Always | No panic |

Nothing is said about what a delta chain does to the bytes, but that the page
is a valid leaf before and after each entry. Nor is it said that a page that
left to make room was clean: `make_room` proves that (section 63), and the
contract of `install` does not pass it on. `no_tree_page`, which `install`
asks if the tree gave the page up, is proved not to panic, and no more.

**What is trusted of a caller's buffer type.** The buffer is of a type that
the caller brings, and `install` reads it with `as_ref`. A proof must know
that the bytes it checked are the bytes that stay. So the documentation of
`IoBuf` has a rule for whoever implements it: `as_ref` and `as_mut` give the
same bytes each time, until they are written through `as_mut`. The proofs
assume the rule of every `IoBuf`, in one axiom, `io_buf_keeps_its_bytes`. It
is the only assumption about the values that a caller's type gives.

| Question | Answer |
|---|---|
| How is it said? | `bytes(b)` stands for the bytes of a buffer. `as_ref` gives them, `as_mut` gives them too, and what is written through `as_mut` is `bytes(b)` afterwards |
| Does it hold for any `AsRef`? | No, nothing is assumed of a type that is no `IoBuf` |
| Which type breaks it? | One whose bytes change in another way: two buffers that share memory, or a `Cell` behind `as_ref`. The tree would then keep a page that nobody checked, with or without a proof |
| Is it used elsewhere? | No. `buf` and `buf_mut` of the cache say nothing of the bytes |

| Part | Where |
|---|---|
| `install`, with one attribute line and one loop invariant | `src/tree/core.rs` |
| The contract | `src/tree/core/proof.rs` |
| `admit`, and what `core.rs` sees of the cache | `src/tree/core/cache.rs`, `src/tree/core/cache/proof.rs` |
| Trusted, new: the rule of `IoBuf`, and the contracts of `as_ref` and `as_mut` that it switches on | `src/io/device/proof.rs` |
| Trusted, new: `Option::is_some_and` gives what its closure gives, and `false` for `None` | `src/tree/trusted.rs` |
| Trusted, new: `Cell::new` returns. Nothing is said of the value | `src/tree/trusted.rs` |

What the caller must keep. Verus does not check it, because `Tree` calls
`install` from an `async fn`:

| Asked | Why it holds |
|---|---|
| The invariant of the cache | Section 63 |
| The bitmap is valid | Every function of `alloc.rs` keeps it (section 57) |
| `vstd` can speak of the map of the delta chains | It says so of a new map, and of every map that `insert` and the like leave. No function of `Core` that changes this one is proved |
| Room for one more: fewer than `u64::MAX` installs, and evictions with the pages in memory; fewer than `i32::MAX - 1` places | Nothing checks it: section 63 |

The caller also gives the cache limit. `Core::cache_pages` reads a `Cell`, and
the proof would have to trust one more function for it. `install` asks nothing
of the number.

Test: a wrong body is refused, and the contract is not empty.

| Mistake | Verus says |
|---|---|
| `install` does not call `arrives` | `postcondition not satisfied`, and `invariant not satisfied before loop` |
| `install` ignores the answer: `unwrap_or(0)` | The same |
| `install` asks `arrives` for level 0, not for the level wanted | `postcondition not satisfied` |
| The frame has no buffer, or a new one in place of the one that was checked | `postcondition not satisfied`, for each |
| `assert(false)` after a call of `install` | `assertion failed` |
| `a_write_is_read_back` does not use the axiom | `assertion failed`: without it nothing is known of the bytes |
