# Glossary

The words of the code and the docs, in one place. "Design" points to a
section of [`design.md`](design.md).

## Contents

- [Storage and I/O](#storage-and-io)
- [The tree](#the-tree)
- [Changes](#changes)
- [Log](#log)
- [Checkpoints](#checkpoints)
- [Leaf deltas](#leaf-deltas)
- [Guarantees](#guarantees)

## Storage and I/O

| Term | Meaning | Design |
|---|---|---|
| Device | Anything with blocks that can be read, written and synced. A trait in `io` | 1 |
| Block | The unit of a device transfer. 4 KiB in the benchmarks | 1 |
| Geometry | Block size, block count, largest transfer of a device | 1.1 |
| `Buf` | The device's own buffer type. It goes into a call by value and comes back | 1.1 |
| Slice | A block range of a device that looks like a device of its own | 1.2 |
| Clock | The engine's only source of time: `now` and `sleep` | 1.1 |
| Write-through | A drive where a completed write is durable | 25 |
| FUA | "Force unit access": one write that is durable when it completes | 25 |
| Arena | Memory registered once with io_uring for the engine's buffers | 28 |
| Torn write | A write of which only some blocks reached the media | 1.3 |
| Lost write | A write that reported success and stored nothing | 1.3 |
| Misdirected write | A write that landed at another address. A page holds its own address, so it is found | 2 |
| Direct I/O | Reads and writes that go past the page cache of the kernel | 25 |
| Superblock | Block 0 of the device, with a copy in block 1: what the store is and where the log and the tree lie | 36.3 |

## The tree

| Term | Meaning | Design |
|---|---|---|
| Page | One block-aligned image of 4 to 32 KiB. The bytes in memory are the bytes on the device | 2 |
| Slot | A two-byte offset to an entry. Slots are sorted by key | 2 |
| Entry | One key with its value (leaf) or with its child reference (interior page) | 2 |
| Leaf | A page of level 0: keys and values | 2 |
| Interior page | A page of keys and child references | 2 |
| Child reference | The address of a child page and the checksum its image must have | 2 |
| Prefix | The first bytes all keys of a leaf share, stored once | 24 |
| Seal | Stamp a page with its address and LSN and set its checksum, before it is written | 2 |
| Frame | One slot of the page cache: a page buffer and its state | 3 |
| Resident | In memory, and its buffer is not out for a write. In the code: `Core::resident` | 6.1, 7 |
| `Want` | What a step returns when it needs a page that is not in memory. It has changed nothing | 6.1 |
| Step | A piece of work on the tree that does not wait | 6.1 |
| Core | All tree state and every step. No `.await` inside | 6.1 |
| Install | Take a page read from the device into memory, after checking it against its parent | 6.2 |
| Fence | The lowest key of the next leaf, noted on the way down. A scan goes on from it | 4.1 |
| Cursor | The position of a scan: the next key to deliver | 4.1 |
| Predecessor | The greatest entry at or below a key: `get_le_with` | 4.2 |
| Thin leaf | A leaf whose entries use less than a third of a page; it may be merged | 14 |
| CLOCK | The eviction rule: a page used since the hand last passed gets another round | 12.1 |

## Changes

| Term | Meaning | Design |
|---|---|---|
| Batch | A list of puts, deletes and range deletes, applied all or nothing | 5 |
| Payload | Opaque bytes of the caller in a batch. They come back at replay | 10.4 |
| Prepare | The first phase of `apply`: check sizes, make every needed page resident, and check that each is in its place. May fail, and then nothing changed | 5 |
| Apply | The second phase: change the pages in one step. Cannot fail | 5 |
| Dirty | Changed in memory since it was last written | 6.3 |
| Clean | The same in memory as on the device. Only a clean page can be evicted | 12.1 |
| Shadow address | The new address a clean page gets when it is first changed. The old image stays valid | 6.3 |
| Touch | Make a page changeable: give it a shadow address. If the running checkpoint still has to write the page, a copy is set aside first | 11.1 |
| Dead list | Subtrees a range delete unlinked whose pages are not given back yet | 13.2 |
| Reap | Give the pages of the dead list back | 13.2 |
| Poisoned | A device write failed, a call was dropped while it wrote the log, or a checkpoint that began could not end or was dropped. Every later call fails until the store is opened again | 8.4 |
| `Corrupt` | The error for a page that failed its checks. Only the call that needed the page fails | 6.2 |

## Log

| Term | Meaning | Design |
|---|---|---|
| WAL | Write-ahead log: `wal` | 9 |
| Record | Opaque bytes with an LSN. In the store, one encoded batch | 9 |
| LSN | The number of a record: 1, 2, 3, ... | 9.1 |
| Unit | One device write of the log: a header, records, padding to a whole block | 9 |
| Pad unit | A unit with no record, written when the next unit does not fit before the end of the ring | 9.2 |
| Ring | The log's region, used round and round | 9 |
| Position | A place where replay can start: a block, an LSN, the checksum of the unit before | 9.1 |
| Group commit | Records that arrive while a unit is being written go out together in the next unit | 9.3 |
| Replay | Read the records after a checkpoint and apply them again | 10.4 |
| Replay hook | The caller's function that `Store::open` calls with the LSN and the payload of each batch it applies again | 10.4 |
| Release | Give the units before a position back to the ring | 9.1 |
| Log id / store id | A number that is new for every format, so an old log is never replayed | 10.4 |

## Checkpoints

| Term | Meaning | Design |
|---|---|---|
| Checkpoint | Make the tree as it is now the durable one | 8 |
| Store | `btree_kv::Store`: one tree and one log on one device | 10 |
| Checkpoint shares | `checkpoint_log_percent` and `checkpoint_dirty_percent`: how much of the log or of the cache may fill before `run` starts a checkpoint | 38 |
| Root slot | One of two pages (A, B) that name the root of a checkpoint, each with a copy in the last two pages. The valid one with the greater number wins | 8.1 |
| Bitmap | One bit per page: in use or free. On the device: the whole bitmap of some checkpoint, plus a change list for each one since | 8.1, 36.1 |
| Change list (of the bitmap) | The runs of pages whose bit a checkpoint changed. Written in place of the whole bitmap | 36.1 |
| Chain page | The page format of the bitmap, the change lists and the delta directory: a header, a payload, the address of the next page | 36.1 |
| Changed words | The words of the bitmap that changed since the latest checkpoint. A checkpoint works on those only | 36.5 |
| Feature bits | Words in the superblock and the root slot. A bit names a change of the format; code that does not know a bit refuses the store | 36.2, 36.3 |
| Retired | A page the latest checkpoint uses that the tree no longer needs. Free once the next root slot is durable | 8.3 |
| Freeze | The one step that starts a checkpoint. From then on it owns the tree as it was | 11 |
| Generation | A counter that a freeze bumps. A page remembers the generation in which it became dirty | 11.1 |
| Copy-before-write | A change to a page the running checkpoint still has to write first sets a copy aside | 11.1 |
| Meta | Up to 256 bytes of the caller in the root slot. The store keeps the LSN and the replay start there | 8.1 |
| Checkpoint hook | A caller's function, asked at each freeze for the puts that bring its own state in the tree up to date | 23 |
| `at_apply` | A caller's function that runs in the step that applies a batch | 23 |

## Leaf deltas

| Term | Meaning | Design |
|---|---|---|
| Leaf delta | The change of one leaf since its version on the device, written without the leaf | 19 |
| Base | The version of a page on the device: address, checksum, checkpoint number | 20.1 |
| Delta entry | One leaf's changes of one checkpoint, in a delta page | 19 |
| Draft | A delta entry built before the freeze, to keep the freeze short. A later change of the leaf drops it | 22.3 |
| Chain | The delta entries of one leaf version, in order. Applied when the leaf is loaded | 20.1 |
| Delta page | A page packed with delta entries of many leaves | 19 |
| Directory | The list of delta pages, named by the root slot | 19 |
| Settle | Decide at the freeze, for each dirty leaf: a delta entry, or written whole | 20.2 |
| Whole | A mark: this page must be written whole (after a split, a merge, ...) | 20.1 |
| Fold | Bring a leaf in and write it whole, which ends its chain | 21.2 |
| Cleaning (delta pages) | Move the live entries out of nearly empty delta pages so the pages can be freed | 21.1 |
| Restart mark | On a merged entry: it voids every earlier entry of its chain | 21.1 |
| Delta cap | `Config::delta_cap`: the most bytes of chains kept in memory | 22 |

## Guarantees

| Term | Meaning | Design |
|---|---|---|
| Visible | Applied to the pages in memory. Every task on this store can read it | 10.2 |
| Durable | On the device. A restart after a crash has it | 10.2 |
| Visible before durable | A batch is visible first and durable second. A read in between can return what a crash would lose | 10.2 |
| Back-pressure | A commit waits when the log or the cache is full, and does not fail | 15.2 |
| Zero-copy budget | The counted copies and allocations of each path | 16 |
| Model test | A test that runs the same operations on a `BTreeMap` and compares | 3 |
