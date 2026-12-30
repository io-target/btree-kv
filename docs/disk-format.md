# On-disk format

Every structure the store writes to a device: its name, why it is
there, what each field means, and how it is used.

The rules behind the formats are in [`design.md`](design.md). The big
picture is in [`architecture.md`](architecture.md).

## Contents

- [1. The device at a glance](#1-the-device-at-a-glance)
  - [1.1 The B+ tree at a glance](#11-the-b-tree-at-a-glance)
  - [1.2 All structures](#12-all-structures)
- [2. Rules all formats share](#2-rules-all-formats-share)
  - [2.1 Units of size](#21-units-of-size)
  - [2.2 `ChildRef`: a reference](#22-childref-a-reference)
  - [2.3 Chain page](#23-chain-page)
- [3. Superblock](#3-superblock)
  - [3.1 Feature bits](#31-feature-bits)
  - [3.2 Use cases](#32-use-cases)
- [4. The log ring: units and records](#4-the-log-ring-units-and-records)
  - [4.1 Unit header](#41-unit-header)
  - [4.2 Position](#42-position)
  - [4.3 Batch: the content of a log record](#43-batch-the-content-of-a-log-record)
  - [4.4 Use cases](#44-use-cases)
- [5. The B+ tree](#5-the-b-tree)
  - [5.1 Root slot](#51-root-slot)
    - [5.1.1 Fields](#511-fields)
    - [5.1.2 The meta that `kv` stores](#512-the-meta-that-kv-stores)
    - [5.1.3 Use cases](#513-use-cases)
  - [5.2 Tree page](#52-tree-page)
    - [5.2.1 Header (32 bytes)](#521-header-32-bytes)
    - [5.2.2 Body](#522-body)
    - [5.2.3 Limits](#523-limits)
    - [5.2.4 Use cases](#524-use-cases)
  - [5.3 Leaf deltas: delta pages and their directory](#53-leaf-deltas-delta-pages-and-their-directory)
    - [5.3.1 Delta page header (24 bytes)](#531-delta-page-header-24-bytes)
    - [5.3.2 Entry (24 bytes, then the changes)](#532-entry-24-bytes-then-the-changes)
    - [5.3.3 Rules](#533-rules)
    - [5.3.4 Delta directory](#534-delta-directory)
    - [5.3.5 Use cases](#535-use-cases)
  - [5.4 Running out of pages](#54-running-out-of-pages)
- [6. Free space: the bitmap and its change lists](#6-free-space-the-bitmap-and-its-change-lists)
  - [6.1 The whole bitmap](#61-the-whole-bitmap)
  - [6.2 Change list](#62-change-list)
  - [6.3 Use cases](#63-use-cases)
- [7. What names what](#7-what-names-what)
- [8. A store, dumped](#8-a-store-dumped)
  - [8.1 The superblock](#81-the-superblock)
  - [8.2 The root slots](#82-the-root-slots)
  - [8.3 The bitmap, two ways](#83-the-bitmap-two-ways)
  - [8.4 Pages in use](#84-pages-in-use)
  - [8.5 The root page and a leaf](#85-the-root-page-and-a-leaf)
  - [8.6 The delta page](#86-the-delta-page)
  - [8.7 The log](#87-the-log)
- [9. The same run, traced](#9-the-same-run-traced)
  - [9.1 Writes](#91-writes)
  - [9.2 Reads at open](#92-reads-at-open)
  - [9.3 Flushes](#93-flushes)
- [10. Versions](#10-versions)
  - [10.1 Format 2](#101-format-2)
  - [10.2 Format 3](#102-format-3)

## 1. The device at a glance

![One device: a superblock and its copy, the log ring of units, and the tree area with root slots A and B and the pages](diagrams/disk-layout.png)

The last two pages of the tree area, not drawn here, hold a copy of each
root slot (section 5.1).

| Region | Where (blocks) | Unit | Owner |
|---|---|---|---|
| Superblock and its copy | 0 and 1 | 1 block each | `kv` |
| Log ring | `log_start` (2), `log_blocks` blocks | block | `wal` |
| Tree area | `tree_start` (`2 + log_blocks`) to the end | page | `tree` |

The superblock says where the log and the tree start. A new store puts
them as shown.

The log and the tree each see their region through a `Slice`: a range of
a device that starts at block 0 of its own. So every block number inside
the log, and every page address inside the tree, is **relative to its
region**.

### 1.1 The B+ tree at a glance

What one checkpoint looks like. Everything is reached from the root
slot. The boxes are rows of the table in 1.2. The log ring holds the
log units and lies outside the tree area.

![The root slot names the interior root page, whose entries name the leaf pages; it also names three chains of pages: the whole bitmap, the change lists and the delta directory. The directory names delta pages, and a delta entry applies to one leaf. The root slot also holds the position in the log ring where replay starts](diagrams/btree-glance.png)

### 1.2 All structures

| # | Structure | What it is | Region | Size | Magic | Code | Written |
|---|---|---|---|---|---|---|---|
| 2.2 | `ChildRef` | A reference: the address of a page and the checksum it must have | Inside pages and the root slot | 12 bytes | none | `tree/page.rs` | With what holds it |
| 3 | Superblock | Says that the device is a store, and how it was made | Blocks 0 and 1 | 128 bytes in 1 block, twice | `BTKV` | `kv.rs` | Once, at create |
| 4 | Log unit | One write to the log ring: the batches that were committed together | Log ring | 1 to 64 blocks | `BTWU` | `wal/ring.rs` | At each commit group |
| 4.2 | Position | Where replay starts in the log | In the meta of the root slot | 20 bytes | none | `wal.rs` | With the root slot |
| 4.3 | Batch | The operations of one commit | Inside a log record | Variable | none | `tree/batch.rs` | With its unit |
| 5.1 | Root slot | The entry point of a checkpoint. Two exist, each with a copy; the valid one with the greater number wins | Tree area, pages 0 and 1; the copies in the last two pages | 1 page | `BTRS` | `tree/meta.rs` | Last write of a checkpoint |
| 5.2 | Tree page: interior | Sorted keys, each with a reference to a child page. The root is one, unless the tree is a single leaf | Tree area, page 2 and up | 1 page | `0x5442`, the bytes `BT` | `tree/page.rs` | At a checkpoint |
| 5.2 | Tree page: leaf | The keys and values, sorted, with the shared start of the keys stored once | Tree area, page 2 and up | 1 page | `0x5442`, the bytes `BT` | `tree/page.rs` | At a checkpoint |
| 5.3 | Delta page | Small changes of many leaves, packed into one page in place of writing each leaf | Tree area, page 2 and up | 1 page | `BTDP` | `tree/delta.rs` | At a checkpoint |
| 5.3.2 | Delta entry | The changes of one leaf. It names the leaf version it applies to: its base | Inside a delta page | 24 bytes and its changes | none | `tree/delta.rs` | With its delta page |
| 5.3.4 | Delta directory page | A chain page. Each 20-byte entry names one delta page: the checkpoint that wrote it, its address, its checksum | Tree area, page 2 and up | 1 page | `BTBM` | `tree/core.rs` | When the set of delta pages changed |
| 6.1 | Bitmap page | A chain page. One bit per page of the tree area: in use or free | Tree area, page 2 and up | 1 page | `BTBM` | `tree/meta.rs` | At the first checkpoint, and when the lists with the new one would be longer than the bitmap |
| 6.2 | Change list page | A chain page. The bits that changed in each checkpoint since the whole bitmap was written | Tree area, page 2 and up | 1 page | `BTBM` | `tree/core.rs` | At a checkpoint |

The first column is the section of this file. A **chain page** names
the next page of its chain: it holds what does not fit in one page
(section 2.3).

## 2. Rules all formats share

| Rule | Detail |
|---|---|
| Byte order | Little-endian, everywhere |
| Checksum | CRC-32C (Castagnoli), in bytes 0 to 3, over the bytes from 4 on. The superblock names it (`checksum_type` 1) |
| How the format changes | Feature bits in the superblock and in the root slot. Code that does not know a bit refuses the store (sections 3, 5.1.1 and 10) |
| Magic | Right after the checksum. A four-letter magic reads as text in a hex dump |
| Own address | Tree, bitmap, change list, directory and delta pages store the address they were written to. One that landed elsewhere fails. Root slots, log units and the superblock do not: they are found by place or by chain |
| Named by address **and** checksum | A reference holds the checksum the target must have. An old but valid image at that address fails |
| Unused bytes | Zero, except inside a tree page: its gap and the holes of its heap may hold old bytes. They are covered by the checksum and never read |
| Bad bytes | An error (`Corrupt`, `NotAStore`), never a panic |

### 2.1 Units of size

| Unit | Meaning | Example |
|---|---|---|
| Block | The device's unit of transfer | 4096 bytes |
| Page | `page_size` bytes: a power of two from 4 to 32 KiB, a whole number of blocks, at most one device transfer | 8192 bytes = 2 blocks |
| Address | A page number inside the tree area | Address 6 = block `6 * 2` of the tree area |

```
 device block of a tree page  =  tree_start + address * (page_size / block_size)
 device block of a log block  =  log_start + block
```

The size of the device is not stored in the superblock. The tree area
is every block from `tree_start` on; blocks that do not fill a last page
are not used. The root slot holds the number of pages (section 5.1.1).

### 2.2 `ChildRef`: a reference

`ChildRef` is the name for "address `u64` + checksum `u32`" (12 bytes).
It appears in interior pages, the root slot, chain pages, directory
entries and delta entries.

### 2.3 Chain page

**Why.** Three things can be longer than one page: the bitmap, a change
list and the delta directory. They share one page format. Each page
names the next, so the root slot needs to name only the first.

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `crc` | CRC-32C of bytes 4 to the end of the page |
| 4 | 4 | `magic` | `0x4d425442`, the bytes `BTBM` |
| 8 | 8 | `self addr` | The address of this page |
| 16 | 8 | `next addr` | The next page of the chain; 0 in the last page |
| 24 | 4 | `next crc` | Its checksum |
| 28 | 4 | `len` | Bytes of payload in this page |
| 32 | `len` | payload | A part of what the chain holds |

| Chain | Payload | Section |
|---|---|---|
| Whole bitmap | The bits, 64 pages to a word | 6.1 |
| Change lists | 8-byte runs | 6.2 |
| Delta directory | 20-byte entries | 5.3.4 |

| Rule | Detail |
|---|---|
| Named by the root slot | A `ChildRef` to the first page, and the number of pages. For change lists: the first page of the newest list, and the pages of all lists |
| Built last page first | Each page holds the checksum of the next |
| Read at open | Each page must have the magic, the named address and checksum, an address from 2 to `pages - 1`, and `len` of at most `page_size - 32`. The page count of the slot ends the walk; `next` of the last page read is not looked at |
| The last page | `next addr` and `next crc` are 0. All change lists together are one chain: only the last page of the oldest list has 0 |

## 3. Superblock

**Why.** It says "this device is a store, made like this". Opening a
device that holds something else, a store of another configuration, or
a store with a feature this code does not know must fail before anything
else is read.

```
 offset  0            4            8            12
        +------------+------------+------------+------------+
     0  | crc        | "BTKV"     | version 3  | header_len |
        +------------+------------+------------+------------+
    16  | id                      | compat                  |
        +-------------------------+-------------------------+
    32  | ro_compat               | incompat                |
        +------------+------------+-------------------------+
    48  | block_size | page_size  | log_start               |
        +------------+------------+-------------------------+
    64  | log_blocks              | tree_start              |
        +--+----------------------+-------------------------+
    80  |ct| zero, to byte 127                              |      ct = checksum_type
        +--+------------------------------------------------+
        crc covers bytes 4 to 127; the rest of the block is zero
```

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `crc` | CRC-32C of bytes 4 to `header_len - 1` |
| 4 | 4 | `magic` | `0x564b5442`, the bytes `BTKV` |
| 8 | 4 | `version` | 3 |
| 12 | 4 | `header_len` | Bytes of the superblock: 128. A later one may be longer, up to the block |
| 16 | 8 | `id` | The store id: a number that is new for every format |
| 24 | 8 | `compat` | Feature bits a reader may ignore |
| 32 | 8 | `ro_compat` | Feature bits that allow reading but not writing |
| 40 | 8 | `incompat` | Feature bits a reader must know |
| 48 | 4 | `block_size` | Bytes per device block when the store was made |
| 52 | 4 | `page_size` | Bytes per tree page |
| 56 | 8 | `log_start` | First block of the log ring: 2 |
| 64 | 8 | `log_blocks` | Blocks of the log ring |
| 72 | 8 | `tree_start` | First block of the tree area: `2 + log_blocks` |
| 80 | 1 | `checksum_type` | 1: CRC-32C, for every checksum of the store |
| 81 | 47 | | Zero. Room for later fields |

The rest of the block is zero. **Block 1 holds the same bytes.**

### 3.1 Feature bits

No bit is defined yet. Feature bits are how the format changes from
here on, in place of a new version for each change:

| A bit this code does not know, in | Open |
|---|---|
| `compat` | Goes on. The feature is something a reader can ignore |
| `ro_compat` | Refused. The store could be read but not written, and there is no read-only open |
| `incompat` | Refused |

### 3.2 Use cases

| Use | What happens |
|---|---|
| `Store::create` | Both blocks are written with zeroes first, with a `sync`: a crash leaves the older store whole, or no store. Written **last**: block 1 and `sync`, then block 0 and `sync`. A device is a store only once everything else is in place. By then two checkpoints exist: the tree's own first one (slot B, `seq` 1, no meta) and the store's (slot A, `seq` 2, meta "nothing to replay") |
| `Store::open` | `sync`, so that a power loss cannot take away what it reads. Then block 0 is read. If its magic or checksum is wrong, or it cannot be read, block 1 is taken instead. Then: version 3, no unknown bit in `ro_compat` or `incompat`, `checksum_type` 1; `id`, `block_size`, `page_size` and `log_blocks` equal to the caller's `Config` and device; the log and the tree inside the device, after block 1, not over each other. Else `NotAStore`. (`BadConfig` if a page is not a whole number of blocks; `Io` if block 0 cannot be read and block 1 is not a superblock) |
| Block 0 is damaged | The store opens from block 1. Block 0 is not written again |
| Block 0 is whole but of another version or feature | Refused. The copy is for damage, not for a second opinion |
| A change of `page_size`, `log_blocks` or `id`, or a device with another block size | Open fails. `cache_pages`, `delta_cap`, `checkpoint_interval` and the two checkpoint shares are not stored and may change |
| Where the log and the tree are | Read from the superblock, not worked out from the `Config`. A later tool can move or grow the log without a new format |

## 4. The log ring: units and records

**Why.** A commit must be durable with one small sequential write. The
log holds what was committed since the last checkpoint. It knows nothing
about what a record means.

```
 the ring:   | unit | unit | unit | ......... free ......... | unit | unit |
                             head ^ (next write)        tail ^ (oldest live)

 a unit:     | header, 40 bytes | record | record | ... | zero padding to a whole block |
 a record:   | len u32 | bytes |
```

### 4.1 Unit header

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `crc` | CRC-32C of bytes 4 to `40 + bytes - 1`: header and records, not the padding |
| 4 | 4 | `magic` | `0x55575442`, the bytes `BTWU` |
| 8 | 8 | `log id` | The store id. A unit of an earlier store on this device is not ours |
| 16 | 8 | `first lsn` | LSN of the first record in this unit |
| 24 | 4 | `records` | Number of records |
| 28 | 4 | `bytes` | Bytes of all records, with their length fields |
| 32 | 4 | `prev crc` | The `crc` of the unit before this one |
| 36 | 4 | `flags` | Bit 0: a pad unit |

| Rule | Why |
|---|---|
| One unit is one device write | A torn unit fails its checksum: it is simply not a unit |
| What is not a whole unit is read again before the log ends there | A header that fits only the second time was a bad read: the open fails. If it fits both times, and the unit is still not whole, with the same header: a torn unit. Whole, or another header: a bad read of a unit that may be good, so the open fails, and nothing is written over it. What is behind the header is not compared: in a torn unit it may never have been written, and may read differently each time |
| If the log ends at a torn unit, its first block is written with zeroes and `sync` before the next unit or pad is written | The next unit goes to the same place and can hold the same bytes in some blocks. If a crash kept only the blocks that the old unit had lost, the old unit would be whole again |
| A replay takes no more blocks than the ring has: it ends before a unit that does not fit, and `Store::open` clears the first block of that unit, with a `sync`, as its last step | If replay starts at the position of the older slot, its units may have been released since. Only the first block of a pad is written, so the last pad can reach over them. A unit of records that was left out can be whole: after a checkpoint, the next open would have room for it |
| Units are chained by `first lsn` and `prev crc` | Replay stops at the first block that is not the next unit. Old bytes left in the ring are never taken for it |
| A unit never wraps round the end of the ring | Reading needs no second I/O |
| A **pad unit** fills the rest of the ring when the next unit does not fit | `records` and `bytes` are 0; `first lsn` is the LSN of the next record. Only its first block is written. The next unit goes to block 0 and chains to the pad. It is written only once the pad is durable: a crash must not keep it without its pad, because a later run can write the same pad again, and replay would follow that one into the old unit |
| A unit is at most 64 blocks (or the device's largest transfer) | This bounds the largest record |
| A unit covers `ceil((40 + bytes) / block_size)` blocks | The next unit starts at the block after them |
| The records fill `bytes` exactly | A unit whose records end early or late is not a unit |
| The ring holds at least four units of the largest size; a block is at least 512 bytes | Else the log refuses the device. With 64-block units that is 256 blocks |
| An LSN is a record's number: 1, 2, 3, ... | It is not stored per record: `first lsn` plus the position in the unit gives it |

### 4.2 Position

A `Position` is where replay can start. It is not a structure of its own
on the device; it is stored inside the root slot (section 5.1.2).

| Field | Meaning |
|---|---|
| `block` | Block of the ring where a unit starts |
| `lsn` | The `first lsn` that unit must have |
| `prev_crc` | The `prev crc` that unit must have |

A new log starts at block 0, LSN 1, `prev_crc` 0.

### 4.3 Batch: the content of a log record

**Why.** A batch is encoded once, while the caller adds operations. The
tree is changed from these bytes and the log stores these same bytes. So
live apply and replay read one format.

```
 | payload_len u32 | payload | op | op | ... |
```

| Op | Tag | Layout |
|---|---|---|
| Put | 1 | `1` · `klen u32` · `vlen u32` · key · value |
| Delete | 2 | `2` · `klen u32` · key |
| Range delete | 3 | `3` · `start_len u32` · `end_len u32` · start · end (end excluded) |

| Field | Meaning |
|---|---|
| `payload` | Opaque bytes of the caller. At replay they go to the replay hook, in LSN order |
| The ops | Applied in order, all or nothing |

| A batch is refused (`BadBatch`, nothing changed) when | |
|---|---|
| Two range deletes of it overlap | |
| A put lies inside an earlier range delete of it | |

A range delete whose start is not below its end does nothing.

There is no checksum and no magic: the unit's checksum covers it.
`decode` still checks that every op parses, and gives `BadBatch` if not.

### 4.4 Use cases

| Case | What happens |
|---|---|
| `store.commit(batch)` | The batch bytes become one record |
| One commit, in the log | `append` takes the record; `durable` writes one unit with it, then `sync`. If a pad unit goes before it, that is written first, with a `sync` of its own. The first write after a replay that ended at a torn unit first clears the header of that unit, also with a `sync` |
| 40 commits at once | Records that arrive while a unit is being written go out together in the next unit: group commit |
| Checkpoint done | `release(position)`: units before it are free. Nothing is written |
| `Store::create` | Block 0 of the ring is written with zeroes and `sync`, after an older superblock and before the tree. A unit of an earlier store with the same id can then never be read as the first one; every later unit must carry the checksum of the one before. Then the rest of the ring is written with zeroes, so that such a unit is not taken for a lost one (the row "Restart when a page of the slot that is not taken, or of its copy, is not valid") |
| Restart | Read the unit at the stored position; check magic, id, `first lsn`, `prev crc`, checksum; deliver its records; go to the next unit; stop at the first mismatch, or fail if a second read shows that the first was bad |
| Restart when a page of the slot that is not taken, or of its copy, is not valid | The same, then the rest of the ring is read. A whole unit there with this log id and a later LSN: the start was written over, and open fails with `Corrupt` |
| Crash in the middle of a unit write | Its checksum fails. Replay ends at the unit before: a prefix of what was appended |
| Recovery | Each record with an LSN above the checkpoint's is decoded as a batch and applied through the same `apply` as a live commit |
| A caller's allocator | Its "blocks taken, blocks freed" travel as the payload of the batch and come back at replay |

## 5. The B+ tree

**Why.** The tree holds every key and value. A checkpoint writes the
pages that changed to new addresses, then one root slot that names the
new root. So the tree on the device is always a whole one.

| Part | Job | Section |
|---|---|---|
| Root slot | The entry point of a checkpoint | 5.1 |
| Tree page | A leaf with keys and values, or an interior page with keys and children | 5.2 |
| Leaf deltas | Small changes of leaves, written in place of whole leaves | 5.3 |
| Running out of pages | What happens when the tree area is full | 5.4 |

Which pages are free is kept in the bitmap (section 6).

### 5.1 Root slot

**Why.** A checkpoint writes many pages to new addresses. One last small
write must switch from the old tree to the new one, and a torn write of
it must leave the old tree usable. Two slots, written in turn, do that.

Checkpoint number `n` is written to page `n & 1` of the tree area. At
open, the valid slot with the greater `seq` wins.

**Each slot is there twice.** A checkpoint releases the log that the one
before it needs, so the newest slot must not be lost to one bad page. The
copy holds the same bytes. It is far away, so that damage to one part of
the device does not take both:

| Slot | Page | Copy, in a tree area of `pages` pages |
|---|---|---|
| A: `n` is even | 0 | `pages - 2` |
| B: `n` is odd | 1 | `pages - 1` |

The slot is written first, then its copy, then one `sync` covers both.

#### 5.1.1 Fields

Three of the references have the same shape: an address, a checksum and
a count of pages.

```
 offset  0            4            8            12
        +------------+------------+------------+------------+
     0  | crc        | "BTRS"     | version 3  | page_size  |
        +------------+------------+------------+------------+
    16  | seq                     | incompat                |
        +-------------------------+------------+------------+
    32  | root addr               | root crc   | height     |
        +-------------------------+------------+------------+
    48  | pages                   |
        +-------------------------+------------+------------+
    56  | bitmap addr             | crc        | pages      |
        +-------------------------+------------+------------+
    72  | change list addr        | crc        | pages      |
        +-------------------------+------------+------------+
    88  | delta directory addr    | crc        | pages      |
        +------------+------------+------------+------------+
   104  | meta_len   | zero, to byte 127                    |
        +------------+--------------------------------------+
   128  | meta: meta_len bytes, at most 256                 |
        +---------------------------------------------------+
        crc covers bytes 4 to the end of the page
```

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `crc` | CRC-32C of bytes 4 to the end of the page |
| 4 | 4 | `magic` | `0x53525442`, the bytes `BTRS` |
| 8 | 4 | `version` | 3 |
| 12 | 4 | `page_size` | Must equal the page size in use |
| 16 | 8 | `seq` | The checkpoint number. It counts up by one. If those of the two slots do not differ by one, open fails with `Corrupt`, unless a page of the older slot is not valid (5.1.3). If the greater one is 2^64 - 1, open fails with `Corrupt`; a checkpoint that would have to write it fails, and the one before it stays |
| 24 | 8 | `incompat` | Feature bits of the tree's format. No bit is defined; a slot with any bit set is refused |
| 32 | 8 | `root addr` | Address of the root page |
| 40 | 4 | `root crc` | Checksum the root page must have |
| 44 | 4 | `height` | Levels of the tree; 1 when the root is a leaf. 1 to 128: no real tree gets near that. A slot with another height is not a valid slot, and a checkpoint that would have to write one fails |
| 48 | 8 | `pages` | Pages of the tree area, fixed at format. At open it must equal what the device gives |
| 56 | 8 | `bitmap addr` | First page of the bitmap chain |
| 64 | 4 | `bitmap crc` | Its checksum |
| 68 | 4 | `bitmap pages` | Length of the bitmap chain |
| 72 | 8 | `change list addr` | First page of the newest change list; 0 if there is none |
| 80 | 4 | `change list crc` | Its checksum |
| 84 | 4 | `change list pages` | Pages of all change lists since that bitmap; 0 if there is none |
| 88 | 8 | `delta directory addr` | First page of the delta directory; 0 if there is none |
| 96 | 4 | `delta directory crc` | Its checksum |
| 100 | 4 | `delta directory pages` | Length of the directory chain; 0 if there are no delta pages |
| 104 | 4 | `meta_len` | Bytes of caller meta, at most 256 |
| 108 | 20 | | Zero. Room for later fields; not looked at |
| 128 | `meta_len` | `meta` | Opaque bytes of the caller of the tree |

Only version 3 is read. A slot of another version, or with a bit in
`incompat`, is not a valid slot.

**Feature bits.** A later change to the tree's format gets a bit in
`incompat`. Code that does not know the bit refuses the store instead
of reading it wrong. The superblock has such words too (section 3); the
tree has its own because it can be used without `kv`.

#### 5.1.2 The meta that `kv` stores

The tree does not look inside `meta`. The store keeps 28 bytes there:
which log records the checkpoint already holds, and where replay starts.

| Offset in meta | Size | Field | Meaning |
|---|---|---|---|
| 0 | 8 | `lsn` | The last batch that is in this checkpoint's tree |
| 8 | 8 | `position.block` | Block of the log ring where replay starts |
| 16 | 8 | `position.lsn` | `first lsn` of the unit there |
| 24 | 4 | `position.prev_crc` | `prev crc` of the unit there |

This is the one place where the tree's format carries a fact about the
log, and the tree does not know it.

The store needs exactly these 28 bytes, and a `position.lsn` from 1 to
2^63 - 1, else open fails with `NotAStore`. A checkpoint that would have
to write a greater one fails, and the one before it stays. Because of
group commit the unit at the position may also hold records at or below
`lsn`. Replay skips them: it applies only records with a greater LSN.

The log is durable up to `lsn` before the slot is written, so only damage
can make `lsn` greater than the last LSN of the log. Open then fails with
`Corrupt`: new batches would get LSNs that the next replay skips.

Only damage can make `position.lsn` greater than `lsn + 1`, too. Open then
fails with `Corrupt`: the batches between are in neither the tree nor the
replay.

#### 5.1.3 Use cases

| Case | What happens |
|---|---|
| Checkpoint | Tree pages, delta pages, directory and the change list (or the whole bitmap) are written and synced. The log is made durable up to `lsn`. **Then** the slot and its copy are written and synced |
| Checkpoint with nothing changed | Only the slot and its copy are written. It names the same root, bitmap, change lists and directory as the other slot, with a new `seq` and meta |
| Crash before the slot write | The other slot is the newest valid one: the previous checkpoint, whole |
| Crash during the writes of the slot and its copy | If one of them is whole, it is the newest checkpoint: all it names was synced before. The other one is torn, or still the slot of two checkpoints before. If none is whole, the other slot wins |
| Open | Read both slots and their copies. Of a slot and its copy, the valid one with the greater `seq` counts; of the two slots, again the one with the greater `seq`. Then follow its three chains (bitmap, change lists, delta directory) and read every delta page. The root page is read when it is first needed. The slot does not say which page it belongs to, and `seq & 1` is not checked |
| One page damaged, or it cannot be read | The copy is used, and nothing is lost. Open writes the page again |
| A slot and its copy both cannot be read | Open fails with `Io`: a later read may work |
| Open with a slot not valid, and its copy not valid either | The other slot is used. A torn slot released no log, so the replay is whole. If both pages of the newest slot were damaged later, its log may be written over from the older start on: open looks for that (section 4.4) and fails with `Corrupt` |
| Open after a crash between the two writes | The new slot is there once. When open has accepted the store, it writes the slot over the other page and syncs, before any commit: so one bad page still loses nothing. If the page takes no write, open goes on with the one good page; if the sync fails, open fails with `Io`. Open makes the two pages of the other slot the same, too |
| The new slot is there once, and it cannot be read at one open | Open takes the slot before it, `seq - 1`, and the next checkpoint gets the number `seq` again. So open first writes the copy, of `seq - 2`, over the page it could not read, so two different slots with the same number are not in one pair. One case is left: the page takes no write at that open either, and can be read again later. Then a later open can take the old one and fail with `Corrupt` |
| The numbers of the two slots do not follow each other | Open fails with `Corrupt` if all pages of the older slot are valid. If one is not, it may have held `seq - 1`, and its copy is older because a repair could not write it: open takes the newest slot. It writes zeroes over the page that is not valid, and not the copy: with two valid pages, the next open would refuse the store. The next checkpoint writes over both |
| The newest valid slot names a damaged bitmap, change list or directory | Open fails with `Corrupt`. It does not fall back to the other slot |

### 5.2 Tree page

**Why.** One slotted image serves as leaf and as interior page. The bytes
in memory are the bytes on the device, so a page is read and written
with no encoding step.

```
 0          32         32 + prefix_len                       `heap`                  page end
 +----------+----------+---------------------+---------------+------------------------+
 | header   | prefix   | slots               |  gap (free)   | heap: the entries      |
 | 32 bytes | leaf only| u16 each, by key    |               | in any order           |
 +----------+----------+---------------------+---------------+------------------------+
                        grows up  ->                           <-  grows down

 a slot holds the offset of its entry in the heap:

   slot 0 ---------------------------------------------------------+
   slot 1 ------------------------------------------+              |
                                                    v              v
                                               | entry of key 1 | entry of key 0 |
```

#### 5.2.1 Header (32 bytes)

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `crc` | CRC-32C of bytes 4 to the end of the page |
| 4 | 2 | `magic` | `0x5442`, the bytes `BT` |
| 6 | 1 | `version` | 2. Version 1 is the same page without a prefix |
| 7 | 1 | `kind` | 1 leaf, 2 interior |
| 8 | 1 | `level` | 0 for a leaf; an interior page is one above its children |
| 9 | 1 | `prefix_len` | Length of the prefix, 0 to 255. Always 0 in an interior page |
| 10 | 2 | `nslots` | Number of entries |
| 12 | 2 | `heap` | Where the heap starts: the offset of the lowest entry. The gap ends here |
| 14 | 2 | `holes` | Bytes of the heap that no entry uses, left by removed entries |
| 16 | 8 | `lsn` | The number of the checkpoint that wrote this page |
| 24 | 8 | `self_addr` | The address this page was written to |

`lsn` is the field's name in the code. It holds the checkpoint number,
so the same content written later at the same address gets another
checksum. Delta entries rely on that (section 5.3).

`crc`, `version`, `lsn` and `self_addr` are set by `seal`, right before
the write.

#### 5.2.2 Body

| Part | Layout | Meaning |
|---|---|---|
| Prefix | `prefix_len` bytes | The first bytes that **all** keys of this leaf share, stored once |
| Slot `i` | `u16` | Offset of entry `i`. Slots are in key order: a search is a binary search over them |
| Leaf entry | `klen u16` · `vlen u16` · key suffix · value | The key is prefix + suffix |
| Interior entry | `klen u16` · key · `child addr u64` · `child crc u32` | A whole key, and a `ChildRef` |

How an interior page routes: entry `i` leads to the child that holds
every key from its own key up to the key of entry `i + 1`. Entry 0 also
takes every smaller key (its key is often empty).

#### 5.2.3 Limits

| Item | Limit | With 8 KiB pages |
|---|---|---|
| Key | `page_size / 8` | 1024 bytes |
| Key plus value | `page_size / 4 - 32` | 2016 bytes |
| Prefix | 255 bytes | |

The entry limit is a little under a quarter page so that an insert
always fits after one split.

#### 5.2.4 Use cases

| Case | What happens on the page |
|---|---|
| `get("obj/00007")` in a leaf with prefix `obj/000` | Strip the prefix, binary search for `07`, hand out the value in place |
| A key that does not start with the prefix | It is below all keys or above all keys of the leaf; one compare says which |
| Insert | The entry goes to the heap, its slot is put in order. If the gap is too small but gap and `holes` together are not, the entries are moved together first |
| Split | The upper half moves to a new page. Each half then gets the longest prefix of its own keys |
| Remove | The slot goes. The bytes of the lowest entry go back to the gap: `heap` moves up. The bytes of any other entry stay in the heap as a hole, counted in `holes` |
| Overwrite one value many times, with other lengths | The entry is the lowest from its second write on, so each write uses the bytes of the one before. One hole is left, and the entries are never moved together |
| Search in an interior page | The keys are whole, so they often start with the same bytes. The search finds what the second and the last key share, and leaves those bytes out of every compare |
| Load from the device | `validate`: checksum, magic, version, own address, kind against level, no prefix in an interior or version 1 page, slots and heap not overlapping, every entry inside the heap, no two entries sharing a byte, the heap exactly its entries plus `holes`, every key within the key limit, every leaf entry within the limit of key plus value, keys in strict order, an interior page not empty. Then the checksum must equal the one in the parent's entry, and the level the one the parent expects |

### 5.3 Leaf deltas: delta pages and their directory

**Why.** Changing 200 bytes in a leaf should not cost a whole 8 KiB page
write. A checkpoint may write only the change of a leaf, as an *entry*,
and pack the entries of many leaves into one delta page. The leaf on the
device stays as it is: its *base*.

The **delta directory** (5.3.4) lists the delta pages, so that open finds
them.

#### 5.3.1 Delta page header (24 bytes)

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `crc` | CRC-32C of bytes 4 to the end of the page |
| 4 | 4 | `magic` | `0x50445442`, the bytes `BTDP` |
| 8 | 8 | `self addr` | The address of this page |
| 16 | 4 | `entries` | Number of entries |
| 20 | 4 | `bytes` | Bytes in use, header included |
| 24 | | entries | One after another |

#### 5.3.2 Entry (24 bytes, then the changes)

| Offset in entry | Size | Field | Meaning |
|---|---|---|---|
| 0 | 8 | `base addr` | Address of the leaf version the changes apply to |
| 8 | 4 | `base crc` | Checksum of that version |
| 12 | 8 | `base checkpoint` | Number of the checkpoint that wrote that version |
| 20 | 4 | `len` | Bytes of changes in the low 31 bits. Top bit: the **restart** mark |
| 24 | `len` | changes | A list of puts and deletes |

A change (lengths are `u16` here, `u32` in a batch):

| Change | Tag | Layout |
|---|---|---|
| Put | 1 | `1` · `klen u16` · `vlen u16` · key · value |
| Delete | 2 | `2` · `klen u16` · key |

Keys are full keys: the leaf's prefix is **not** stripped. Within one
entry each key appears once.

#### 5.3.3 Rules

| Rule | Why |
|---|---|
| An entry names its base by address, checksum **and** checkpoint number | It can never be applied to another version of the leaf, or to a later page at a reused address |
| A delta page is written once | An entry is never added to a page that is on the device |
| The entries of one base form a *chain*, in checkpoint order | A leaf may get a small change in several checkpoints |
| A restart entry holds everything since the base | It voids every earlier entry of its chain. Cleaning writes such entries when it empties old delta pages |
| Applying removes every changed key first, then inserts the puts | The page never holds more on the way than at the end. (A put of a value of the same length is written in place in the first pass) |
| The entries end exactly at `bytes` | A page with bytes left over, or an entry that runs past, is refused |
| A new entry is at most a quarter page; a chain, and so a restart entry, at most half a page | Larger changes make the checkpoint write the leaf whole |
| An entry whose base address is free in the bitmap is skipped at open | Dead entries stay on the device until their delta page is freed |
| Every change must parse when the page is read | Applying an entry later never meets damaged bytes |
| A put over the limits of section 5.2.3 is refused when the entry is applied | The changed leaf keeps what `validate` checked of its base |

#### 5.3.4 Delta directory

**Why.** Delta pages are not reached from the tree. Something must list
them, with their checksums, so that open can read them all and a lost
write of one is found.

The directory is a chain (section 2.3). Its payload is a sorted list of
20-byte entries. A page holds whole entries only: 408 with 8 KiB pages.

| Offset in entry | Size | Field | Meaning |
|---|---|---|---|
| 0 | 8 | `checkpoint` | The number of the checkpoint that wrote the delta page |
| 8 | 8 | `addr` | Address of the delta page |
| 16 | 4 | `crc` | Checksum the delta page must have |

#### 5.3.5 Use cases

| Case | What happens |
|---|---|
| Overwrite one value, then checkpoint | No leaf is written. One entry goes into a delta page; the parent still names the old leaf |
| Read that key after a restart | The leaf is loaded and checked against its parent. Then the chain of exactly that version is applied, in memory |
| The leaf splits later | It is written whole to a new address. The old address is freed and its chain dies |
| At most a quarter of the entries of a delta page are live | Cleaning (up to 16 pages in a checkpoint) merges the live chains into restart entries in new delta pages; the old page is freed |
| `delta_cap = 0` | No delta pages are written: every changed leaf is written whole |
| A checkpoint adds or retires a delta page | The whole directory is written anew, after the delta pages, since it holds their checksums |
| No delta page changed | The old directory stays; the new root slot names it again |
| Open | Follow the directory chain (the total must be a multiple of 20), then read every delta page it lists. Each must be in use in the bitmap (section 6), and its `checkpoint` must not be above the `seq` of the root slot, else `Corrupt` |
| Order of delta pages at open | Delta pages are taken in the order of the list: by `checkpoint`, then address. That is why an entry carries the checkpoint number |

### 5.4 Running out of pages

There is no pool of "leaf pages". Every page of the tree area has the
same size, and leaves, interior pages, delta pages and directory pages
(section 5.3), bitmap pages and change list pages all take their addresses
from the one bitmap of section 6. A freed leaf's address may become a
delta page, and the other way round.

When the free pages do not cover a batch, the batch is refused with
`NoSpace` **before anything changes**. The store stays whole and works
on; it is not poisoned.

```
 before a batch changes anything:

   need    = operations * (2 * height + 1)      worst case: one page dirtied per level,
                                                 one split per level, and a new root
   reserve = 2 * bitmap pages + 2 * directory pages + 1 delta page
             ("bitmap pages": of the whole bitmap, also when a list is written;
              "directory pages": of a directory with 64 more delta pages than now, at least 1)

   free pages < need + reserve ?   ->  NoSpace, nothing changed, nothing logged
   else                            ->  apply; from here an allocation cannot fail
```

| Rule | Why |
|---|---|
| The check comes before the first change | A batch is never left half applied |
| A range delete counts as two operations | It changes two paths |
| The reserve is kept back for the checkpoint | A nearly full store can still write its bitmap, its directory and a delta page, and so can always make a checkpoint |
| The device must have at least 10 pages at format | Else `create` gives `NoSpace` |

What a caller sees on a full store:

| Call | Result |
|---|---|
| `commit` | `Err(NoSpace)` |
| Reads and scans | Work as before |
| Deletes and range deletes | Need a few free pages too: a page that changes gets a new address first |
| Delete data, then `checkpoint()`, then try again | The freed pages are usable, and commits go through |

Three things to know:

| Point | Detail |
|---|---|
| The estimate is pessimistic | A batch can be refused while pages are still free: the check assumes a split at every level for every operation |
| Space comes back late | A replaced page is free only when the next checkpoint's root slot is durable (section 6.3). Near the limit a `checkpoint()` may be needed before a retry succeeds |
| Delta pages give way to leaves | With no more free pages than the reserve plus 64, a checkpoint writes no new delta entry. Delta pages are also held to a sixteenth of the device, and to four times `delta_cap` |

The size of a store is fixed at format: `pages` in the root slot never
changes. The way out of a full store is to delete keys, or to make a
larger store and copy the data over.

## 6. Free space: the bitmap and its change lists

**Why.** The store must know which pages are free. The bitmap lives in
memory. On the device it is kept so that after a crash it is exactly
the pages of the latest checkpoint's tree.

It is kept in two parts: the **whole bitmap** as some checkpoint wrote
it (6.1), and a **change list** for each checkpoint since (6.2). Both
are chains of chain pages (section 2.3).

### 6.1 The whole bitmap

All payloads of its chain put together:

| Item | Rule |
|---|---|
| One bit per page | 1: in use. 0: free |
| Page `a` | Bit `a % 64` of 64-bit word `a / 64`; words are little-endian. That is bit `a % 8` of byte `a / 8` |
| Length | `ceil(pages / 64) * 8` bytes. No bit past the last page is set |
| Per page | `page_size - 32` bytes: 8160 bytes cover 65,280 pages, about 510 MiB of 8 KiB pages |
| In use | The two root slots and their copies, tree pages, delta pages, directory pages, and the bitmap and change list pages themselves |

### 6.2 Change list

**Why.** The bitmap grows with the device: 4 MiB for 256 GiB of 8 KiB
pages. A checkpoint that changed ten pages should not write it all. It
writes the list of the bits that changed.

All change lists together are one chain (section 2.3). Its payload is a
list of 8-byte **runs**:

| Bits of the `u64` | Field | Meaning |
|---|---|---|
| 0 to 47 | `addr` | The first page of the run |
| 48 to 63 | `count - 1` | Pages in the run, 1 to 65,536 |

```
 run 04 00 00 00 00 00 0c 00   =   13 pages from page 4:   pages 4 to 16

 the bitmap of a root slot  =  its whole bitmap, with the bits of every run of every list turned over
```

| Item | Rule |
|---|---|
| What a run says | "These bits are the other way round now": a free page was taken, or a page in use was freed. Because of that the lists can be applied in any order |
| A list | The runs where this checkpoint's bitmap differs from the one before. Its own pages are in it |
| The chain | A new list is put in front: its last page names the first page of the list before. The root slot names the first page of the newest list and counts the pages of all lists |
| Per page | `(page_size - 32) / 8` runs: 1020 with 8 KiB pages. One of them is kept free for the list's own pages |

### 6.3 Use cases

| Case | What happens |
|---|---|
| Checkpoint | If all lists together, with the new one, take no more pages than the whole bitmap: write the new list. Else write the whole bitmap (6.1) and start again with no list |
| The whole bitmap is written | It goes to free addresses: a copy as of the freeze, without the pages the old checkpoint alone used, plus its own pages. The old bitmap and all change lists are free once the root slot is durable |
| Checkpoint with nothing changed | Nothing is written but the slot and its copy (5.1.3) |
| Open | Follow the bitmap chain for `bitmap pages` pages; the total must be exactly the bitmap's length. Then follow the list chain for `change list pages` pages and turn the bits of every run over. After that the bits of the two slots, their copies and the root page must be set, and every page of the bitmap, the lists and the delta directory must be in use and in one chain only. `Corrupt`: more list pages than bitmap pages (no checkpoint writes that), or a run that reaches past the last page |
| A page is replaced | Its bit stays set until the next root slot is durable. So a page the durable tree uses is never overwritten |
| A page is freed | Nothing is written to it. A free page may still hold an old image with a good checksum; only a name from the root slot makes a page live |
| Cost | A checkpoint never writes more pages than the bitmap has. Open reads at most twice the bitmap |

## 7. What names what

![The root slot names the root page, the bitmap chain, the change lists, the delta directory and the log position; pages name their children; a delta entry names its base leaf](diagrams/disk-pointers.png)

| From | To | Held as | Checked when read |
|---|---|---|---|
| Fixed place | Superblock | Block 0; block 1 if that is damaged | Magic, checksum, version, feature bits; equals the `Config` |
| Superblock | Log ring, tree area | `log_start`, `log_blocks`, `tree_start` | Inside the device, not over each other |
| Fixed place | Root slots | Pages 0 and 1 of the tree area; if one is damaged, its copy in the last two pages | Checksum, magic, version, page size; the two differ by one in `seq`; the greater `seq` wins |
| Root slot | Root page | `ChildRef` | As any page: `validate`, then the named checksum and the level |
| Interior entry | Child page | `ChildRef` | The same |
| Root slot | First bitmap page | `ChildRef` + count | Address, checksum, magic |
| Bitmap page | Next bitmap page | `ChildRef` | The same |
| Root slot | Newest change list page | `ChildRef` + count | The same; every run inside the tree area |
| Change list page | The next, older one | `ChildRef` | The same |
| Root slot | First directory page | `ChildRef` + count | The same |
| Directory entry | Delta page | Checkpoint, address, checksum | Address, checksum, magic, every change parses |
| Delta entry | Its base leaf | Address, checksum, checkpoint | Applied only to a leaf loaded with exactly that base |
| Root slot meta | Log unit | `Position` | Magic, log id, `first lsn`, `prev crc`, checksum |
| Log unit | Next unit | The block after the unit's last block (block 0 after a pad unit); `prev crc` in that unit | The same |

There are no sibling links between pages and no table from page number
to address. A page that moves changes only the entry in its parent. The
parent is then written to a new address too, and so on up to the root.

The log is the one reference without the target's own checksum: a
`Position` holds what the unit must *say* (`first lsn`, `prev crc`), and
the unit's own checksum is checked when it is read.

## 8. A store, dumped

A small store made on a file: 4 KiB blocks, 8 KiB pages, a log of 256
blocks, store id `0x1122334455667788`. It got 40 commits of ten puts
each, a checkpoint, one commit that overwrites a value and deletes a
key, a second checkpoint, and one last commit that no checkpoint holds.

Creating a store makes checkpoints 1 and 2 (section 3.2). So the two
checkpoints of this run are numbers 3 and 4.

All numbers below were read back from that file with the offsets of this
document, and every checksum matched.

### 8.1 The superblock

The first 81 bytes of block 0. Block 1 holds the same:

```
 4b43c1ea  42544b56  03000000  80000000  88776655 44332211
 crc       "BTKV"    version 3 len 128   id

 00000000 00000000  00000000 00000000  00000000 00000000
 compat             ro_compat          incompat

 00100000    00200000   02000000 00000000  00010000 00000000  02010000 00000000  01
 block 4096  page 8192  log_start 2        log_blocks 256     tree_start 258     CRC-32C
```

### 8.2 The root slots

The tree area starts at block 258 and has 1919 pages.

| | `seq` | root | height | bitmap | change lists | delta directory | meta: `lsn` | meta: replay from |
|---|---|---|---|---|---|---|---|---|
| Slot A (page 0) | 4 | page 6 | 2 | page 18, 1 page | none | page 17, 1 page | 41 | block 41, LSN 42 |
| Slot B (page 1) | 3 | page 6 | 2 | page 3, 1 page | page 16, 1 page | none | 40 | block 40, LSN 41 |

Pages 1917 and 1918 hold the same bytes as pages 0 and 1.

Slot A wins: `seq` 4, and `4 & 1 = 0`. Both name the **same root page
with the same checksum**: the second checkpoint wrote no tree page.

### 8.3 The bitmap, two ways

Slot B shows a change list at work. Its whole
bitmap, page 3, is the one checkpoint 1 wrote: pages 0 to 3, 1917 and
1918 in use.
Checkpoint 3 wrote a list of two runs, 16 bytes, in page 16:

```
 02 00 00 00 00 00 00 00    1 page from page 2:    the first root, an empty leaf, is free now
 04 00 00 00 00 00 0c 00    13 pages from page 4:  eleven leaves, the root, and page 16 itself

 pages 0 1 2 3  with these bits turned over  =  pages 0 1 3 4 5 ... 16
 1917 and 1918 stay in use
```

Checkpoint 4 wrote the whole bitmap again, to page 18. This bitmap has
one page, so a second list would make the lists longer than the bitmap
(section 6.3). On a large store most checkpoints write a list.

### 8.4 Pages in use

From the bitmap page 18 (240 bytes of payload):

| Page | What |
|---|---|
| 0, 1 | Root slots |
| 2 | Delta page, written by checkpoint 4 |
| 4, 5, 7 to 15 | Leaves, written by checkpoint 3 |
| 6 | Root: interior, level 1, 11 entries |
| 17 | Delta directory |
| 18 | Bitmap of checkpoint 4 |
| 1917, 1918 | Copies of the root slots |

Pages 3 and 16, the bitmap and the change list of checkpoint 3, are
free again. Each still holds a `BTBM` page with a good checksum, and
slot B still names them: they are what the store falls back to if slot
A is lost. Nothing of the current checkpoint names them.

### 8.5 The root page and a leaf

**The root page**, page 6: `kind` 2, `level` 1, `nslots` 11, `lsn` 3.

| Entry | Key | Child |
|---|---|---|
| 0 | (empty) | page 4 |
| 1 | `obj/00039` | page 5 |
| 2 | `obj/00078` | page 7 |
| ... | | |

**A leaf**, page 4: `kind` 1, `level` 0, `prefix_len` 7, prefix `obj/000`,
`nslots` 39, `lsn` 3. Its first entry: `klen` 2, `vlen` 200, suffix
`00`. Seven bytes of each key are stored once for 39 keys.

### 8.6 The delta page

Page 2: `entries` 2, `bytes` 298.

| Entry | Base | `len` | Changes |
|---|---|---|---|
| 1 | page 4, checkpoint 3 | 214 | put `obj/00007`, 200 bytes |
| 2 | page 12, checkpoint 3 | 12 | delete `obj/00300` |

So the second checkpoint wrote **five pages** (delta page, directory,
bitmap, root slot and its copy) where two changed leaves and their parent
would have been three tree pages plus bitmap, slot and copy. With many small changes the
delta page is shared, and the saving grows.

### 8.7 The log

Slot A says: replay from block 41, LSN 42.

| Block | Unit | Record |
|---|---|---|
| 0 to 40 | LSN 1 to 41, one record each | Held by the checkpoint; free for reuse |
| 41 | `first lsn` 42, `records` 1, `bytes` 54, chained to the unit in block 40 | payload `tail`; put `zz`; range delete `obj/00390` to `obj/00395` |
| 42 | Not the next unit | Replay ends |

At open, the store reads slot A, loads the tree of checkpoint 4, and
applies LSN 42 again.

## 9. The same run, traced

What the block layer sees. The run of section 8 was repeated on a
block device (a loop device over a file in memory) through `uring`
with direct I/O. Two things differ: there is one more checkpoint, which
had nothing to write, and the last commit is a single put.
Every request to the device was traced with `bpftrace` on
`block:block_rq_issue`.

That trace is of format 2. The lines with a copy of a root slot were added
for format 3 from the calls the engine makes on the simulated device in the
same run; the other calls did not change.

A sector is 512 bytes, so a block is 8 sectors and a page is 16:

```
 sector of device block b  =  8 * b
 sector of log block l     =  8 * (2 + l)
 sector of tree page a     =  8 * (2 + 256) + 16 * a  =  2064 + 16 * a
```

### 9.1 Writes

Each line is one request, in the order they were issued.

| Step | Sectors | What is written | Shows |
|---|---|---|---|
| Create | 2096 +16 | Page 2: the root, an empty leaf | Checkpoint 1, by the tree |
| | 2112 +16 | Page 3: the whole bitmap | The first checkpoint has nothing to list changes against |
| | 2080 +16 | Page 1: slot B, `seq` 1 | |
| | 32752 +16 | Page 1918: its copy | |
| | 2064 +16 | Page 0: slot A, `seq` 2 | Checkpoint 2, by the store: nothing changed, the slot alone |
| | 32736 +16 | Page 1917: its copy | |
| | 8 +8 | Block 1: the copy of the superblock | |
| | 0 +8 | Block 0: the superblock | Written last |
| Commit 1 | 16 +8 | Log block 0 | One commit, one 4 KiB write |
| Commits 2 to 40 | 24 +8, 32 +8, ... 328 +8 | Log blocks 1 to 39 | One unit after the other |
| Checkpoint 3 | 2128 +32 | Pages 4 and 5: two leaves | One request: see below |
| | 2160 +160 | Pages 6 to 15: the root and nine leaves | |
| | 2320 +16 | Page 16: the change list of the bitmap, two runs | After the tree pages. Not the bitmap |
| | 2080 +16 | Page 1: slot B, `seq` 3 | After all other pages |
| | 32752 +16 | Page 1918: its copy | Last |
| Small commit | 336 +8 | Log block 40 | |
| Checkpoint 4 | 2096 +16 | Page 2: the delta page | No tree page at all |
| | 2336 +16 | Page 17: the delta directory | After the delta page |
| | 2352 +16 | Page 18: the whole bitmap | A second list would be longer than this bitmap of one page |
| | 2064 +16 | Page 0: slot A, `seq` 4 | After all other pages |
| | 32736 +16 | Page 1917: its copy | Last |
| Checkpoint 5, nothing changed | 2080 +16 | Page 1: slot B, `seq` 5 | The slot alone |
| | 32752 +16 | Page 1918: its copy | |
| Last commit | 344 +8 | Log block 41 | |

The twelve pages of checkpoint 3 are two requests. The engine hands the
pages of a checkpoint to the kernel in one call (`design.md` 35.2), and
the block layer joins neighbours into one request. The root, page 6, is
sealed after its children, because it holds their checksums; it need not
reach the drive after them, since only the root slot makes any of them
count.

Page 2 is written twice. At create it was the first root. Checkpoint 3
replaced it, so it was free, and checkpoint 4 took it for the delta
page. A page the current checkpoint uses was never written over.

### 9.2 Reads at open

In order:

| Sectors | What is read | Why |
|---|---|---|
| 0 +8 | The superblock | Is this a store of this configuration? Block 1 is not read: block 0 is whole |
| 2064 +16, 32736 +16, 2080 +16, 32752 +16 | Slot A and its copy, slot B and its copy | The valid one with the greater `seq`: slot B, `seq` 5 |
| 2352 +16 | Page 18 | The bitmap chain. There is no change list after it |
| 2336 +16 | Page 17 | The delta directory |
| 2096 +16 | Page 2 | The delta page it lists |
| 344 +8 | Log block 41 | The replay start: one unit, LSN 42, applied again |
| 352 +8 | Log block 42 | Not the next unit: replay ends |
| 2160 +16 | Page 6 | The root, when the replayed batch needs it |
| 2304 +16 | Page 15 | The one leaf the batch changes |

Open reads no other tree page. The rest come in when they are used.

### 9.3 Flushes

Every write carries the flag for a synchronous write, as direct I/O
does. No flush request shows in this trace: the loop device reports no
volatile write cache, so the kernel has nothing to flush, in the `sync`
mode and in the `fua` mode alike. On a drive with a write cache the
`sync` mode adds a flush at each durability point (after each log unit,
before and after the root slot, at the start of open), and the other
modes add one when the device is opened; that was not traced here.

## 10. Versions

| Structure | Version field | Now | Older versions read |
|---|---|---|---|
| Superblock | `version`, three feature words, `header_len` | 3 | None |
| Tree page | `version` | 2 | 1: no prefix. A page is stamped 2 when it is written |
| Root slot | `version`, `incompat` | 3 | None |
| Log unit, bitmap page, change list page, delta directory page, delta page | none | | The magic is the only mark |

### 10.1 Format 2

**Format 2** is the superblock of version 2 with the root slot of
version 3. Stores made before it are not read: the project is young and
there are none to keep. Once a release is out, a change is meant to be a feature
bit, so that old code refuses a newer store with a clear error instead
of a wrong read:

| A later change | Where its bit goes |
|---|---|
| Something only `kv` knows: the layout of the device, the log | A feature word of the superblock |
| Something of the tree: pages, references, chains | `incompat` of the root slot |
| A longer superblock | `header_len`; the checksum covers that length |

The magic of a tree page was `0xb7ee` in the first stores of format 2.
It is `BT` now, like the start of every other magic. Those first stores
are not read: a tree page with the old magic is `Corrupt`.

A new store id at every format keeps a log of an earlier store on the
same device from being replayed. `Store::create` also clears the ring, so
a format with the same id is safe too.

### 10.2 Format 3

**Format 3** is the superblock of version 3. One thing changed: the last
two pages of the tree area hold a copy of each root slot (section 5.1).
All structures are as in format 2, also the root slot, which stays at
version 3. A store of format 2 is not read: its last two pages can hold
pages of the tree. No release wrote that format.
