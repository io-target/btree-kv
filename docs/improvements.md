# Improvements: research, what was tried, what was built

A round of research into the on-disk layout and the B+tree
implementation, with measurements on a real NVMe drive.

| Part | State |
|---|---|
| Research of the literature and of production engines | Done: [`research/btree-improvements-report.md`](research/btree-improvements-report.md) |
| Five changes to the implementation, found by profiling | Done and measured: +7% to +30%. [`design.md`](design.md) section 35 |
| The page size, the delta cap, the log size and the checkpoint shares as settings | Measured: section 3 here, `design.md` 35.5 and 38.1 |
| A more generic on-disk format | **Built** as format 2: section 4 here, [`design.md`](design.md) section 36. Two parts of the proposal were left out, with the reason |
| More candidates for the implementation | Ranked: section 5 here |

## Contents

- [1. How the work was done](#1-how-the-work-was-done)
- [2. What changed in the code, and what it gave](#2-what-changed-in-the-code-and-what-it-gave)
- [3. Settings: what they buy](#3-settings-what-they-buy)
  - [3.1 Settings that exist](#31-settings-that-exist)
  - [3.2 Policy that is fixed in the code today](#32-policy-that-is-fixed-in-the-code-today)
- [4. A more generic on-disk format (format 2)](#4-a-more-generic-on-disk-format-format-2)
  - [4.1 Where it stood before format 2](#41-where-it-stood-before-format-2)
  - [4.2 What was built: one break, then flags](#42-what-was-built-one-break-then-flags)
  - [4.3 What it gave](#43-what-it-gave)
- [5. Candidates for the implementation](#5-candidates-for-the-implementation)
  - [5.1 The list](#51-the-list)
  - [5.2 The open ones](#52-the-open-ones)
  - [5.3 Done or settled](#53-done-or-settled)
  - [5.4 Left out](#54-left-out)
- [6. Running the benchmark again](#6-running-the-benchmark-again)
  - [6.1 The command](#61-the-command)
  - [6.2 The variables](#62-the-variables)
  - [6.3 A profile](#63-a-profile)
  - [6.4 Cautions](#64-cautions)

## 1. How the work was done

```
 research   four threads: on-disk formats, page layout, write cost, buffer and I/O
            -> one report with 14 ranked candidates, every claim with its source

 measure    the benchmark on the test machine, each run profiled alone with call stacks
            -> the profile, not the report, chose what to change first

 change     one thing at a time; all tests; the benchmark before and after, twice
            -> a change that made one run worse was found and taken back
```

| Item | Value |
|---|---|
| Machine | AMD EPYC 9124, 62 GB, Linux 7.1 |
| Drive | Samsung 9100 PRO 2 TB, raw, `write_cache` set to `write through` for the runs and put back after |
| Benchmark | `bench_uring <drive> write-through`, `BT_TASKS=64 BT_ARENA_MB=256 BT_UPDATES=1000000`, pinned to one core |
| Workloads | Three puts of 200 bytes; and `BT_WORKLOAD=osd` |

## 2. What changed in the code, and what it gave

These five changed no format. Details and tests: [`design.md`](design.md) section 35.

| Change | Where |
|---|---|
| One descent for each operation of a batch, not two | `Core::apply` |
| One kernel call for the requests of a round, not one for each | `UringDevice::request` |
| A delta entry is allocated once | `Core::entry_changes` |
| The fold queue is built without a look-up for each chain | `Core::fold` |
| A read buffer is not cleared first | `Device::alloc_for_read` |

Transactions a second, three puts of 200-byte values:

| Run | Cache | Before | After | |
|---|---|---|---|---|
| Create | larger than the tree | 456 K | 502 K | +10% |
| Overwrite, uniform | larger than the tree | 80 K | 104 K | +30% |
| Overwrite, skewed | larger than the tree | 210 K | 229 K | +9% |
| Overwrite, uniform | a quarter of the tree | 28 K | 33 K | +17% |
| Overwrite, skewed | a quarter of the tree | 66 K | 76 K | +16% |

The OSD-shaped transaction gained 7% to 15%. Bytes written and page
reads for each update did not change.

## 3. Settings: what they buy

### 3.1 Settings that exist

| Setting | Fixed at format? | What it trades | Measured (`design.md` 35.5) |
|---|---|---|---|
| `page_size` | Yes | CPU against bytes written | 16 KiB: +9% creates, +9% skewed overwrites in the cache. 4 KiB: the fewest bytes with a small cache, 10% to 20% slower in the cache |
| `delta_cap` | No | Bytes written against CPU and memory | 64 MiB writes 2.1 KiB for a uniform overwrite, 16 MiB writes 5.9 KiB; and is 10% slower |
| `cache_pages` | No | Memory against page reads | A quarter of the tree: 2.3 page reads for each update, a third of the rate |
| `log_blocks` | Yes | Space and recovery time against bytes written | Skewed overwrites in the cache: 1 GiB writes 158 tree bytes for an update and runs at 270 K, 64 MiB writes 1 065 and runs at 227 K; the freeze grows from 21 ms to 83 ms (`design.md` 38.1) |
| `checkpoint_log_percent`, `checkpoint_dirty_percent` | No | Changes for each checkpoint against recovery time and memory held by dirty pages | A quarter of the cache dirty instead of an eighth: 5% more uniform overwrites in the cache (`design.md` 38.1) |
| `checkpoint_interval` | No | How long an idle store keeps its log | Not swept |

Advice from the numbers:

| If you want | Choose |
|---|---|
| The most transactions a second, tree in memory | 16 KiB pages, the default cap |
| The fewest bytes on the drive | A cap of 64 MiB or more; 4 KiB pages if the cache is small |
| A balance | 8 KiB pages (the default) |

One finding goes against the papers. They measure 4 KiB as the best
page for NVMe, in engines that wait for the drive. This engine uses one
core and waits for that: larger pages mean fewer pages to settle, fold
and look up, so they are faster while the tree is in the cache.

### 3.2 Policy that is fixed in the code today

None of these is on the device. Each could be a setting with no format
change; the report gives what other engines use. The two shares that
start a checkpoint were in this table; they are settings now (3.1,
`design.md` 38).

| Constant | Now | In | What other engines do |
|---|---|---|---|
| A commit waits when this share is dirty | 1/2 | `bt-kv` | |
| A leaf is thin below | 1/3 of a page | `bt-tree` | InnoDB merges below 50%; PostgreSQL never merges |
| Two leaves merge if they fit in | 65% of a page | `bt-tree` | |
| A delta entry is at most | 1/4 page | `bt-tree` | FAST'22: a byte cap of 25% to 50% of the page |
| A chain is at most | 1/2 page | `bt-tree` | The same |
| Chains are folded above | 75% of the cap | `bt-tree` | |
| A log unit is at most | 64 blocks | `bt-wal` | |
| A commit waits for other commits | Never | `bt-wal` | PostgreSQL `commit_delay`; Bf-tree waits 1 ms |

## 4. A more generic on-disk format (format 2)

The format of today is in [`disk-format.md`](disk-format.md). The
research compared it with LMDB, bbolt, redb, SQLite, WiredTiger, ext4,
XFS, btrfs, bcachefs and ZFS.

### 4.1 Where it stood before format 2

| Point | This engine | The engines surveyed | Verdict |
|---|---|---|---|
| Two root slots written in turn | Yes | LMDB, bbolt, redb do the same | Keep |
| The checksum of a page is held by its parent | Yes | redb, WiredTiger, bcachefs, ZFS, btrfs | Keep: it finds a lost write |
| CRC-32C | Yes | The default of XFS, ext4, btrfs, bcachefs | Keep. Add a field that names it |
| How the format can change | One version number | Feature bits in three sets (ext4, btrfs), named features (ZFS) | **Weak** |
| Spare bytes in the superblock | None in 40 bytes | 20 of 100 (SQLite) to 376 of 1024 (ext4) | **Weak** |
| Copies of the superblock | 1 | 3 or more in every file system | **Weak** |
| Free space saved at a checkpoint | The whole bitmap | Only what changed, in all but bbolt | **Weak** for large stores |
| The size of the store | Not stored; fixed | In each commit record (LMDB, bbolt, WiredTiger) | Blocks growth |
| A reference | Address + checksum | WiredTiger adds a size, in units | Blocks pages of two sizes |

### 4.2 What was built: one break, then flags

The format was changed once, so that later changes are a flag and not a
break. The fields are in [`disk-format.md`](disk-format.md) sections 3,
5.1 and 6; the reasons and the tests in [`design.md`](design.md) section
36.

| Proposed | Built? | Note |
|---|---|---|
| Superblock with `compat`, `ro_compat`, `incompat` | Yes | Unknown `compat` bit: go on. Unknown bit in the other two: refuse. There is no read-only open, so `ro_compat` refuses too |
| `header_len` and spare bytes | Yes | 128 bytes, 47 of them zero |
| `block_size`, `checksum_type` in the superblock | Yes | |
| `log_start`, `log_blocks`, `tree_start` | Yes | Open reads the places from the superblock |
| A second copy of the superblock | Yes | Block 1. Open takes it when block 0 is damaged or cannot be read |
| Feature bits for the tree | Yes, added | `incompat` in the root slot: the tree does not know the superblock |
| `tree_blocks` in the root slot | No need | `pages` was there already |
| `Store::open` without a `Config` | No | Open still checks the caller's `Config` against the superblock |
| A count of units in each reference | **No** | No use yet. It is now a feature bit away, not a format break |
| A flags byte in each page header | **No** | The same |
| Old stores still read | **No** | The project is young: there are none to keep |

**The bitmap.** Three ways were on the table:

| Way | Cost of a checkpoint | Verdict |
|---|---|---|
| Write only the bitmap pages with a changed bit | Follows the spread of the changes. One 8 KiB bitmap page covers 510 MiB | No: the pages a checkpoint gives up lie anywhere, so most bitmap pages change |
| Write a list of what changed; the whole bitmap now and then | Follows the changes | **Built** |
| Write nothing; build it at open by walking the tree | None | No: open time grows with the tree, and a storage daemon must be back fast after a crash |

There is no setting for it. A checkpoint writes the list while all
lists together are no longer than the bitmap, else the whole bitmap. So
it never writes more than before, and open reads at most twice the
bitmap.

### 4.3 What it gave

On a device of 256 GiB, where the bitmap is 4 MiB (`design.md` 36.4):

| Run, cache a quarter of the tree | Tree bytes for each update, before | After | Transactions a second |
|---|---|---|---|
| Overwrite, uniform | 10 172 | 5 250 | 29 K to 31 K |
| Overwrite, skewed | 4 520 | 2 456 | 67 K to 71 K |

With the tree in the cache the gain is 3% to 12% of the bytes. On the
2 GiB store of the other tables nothing changed.

**In memory too.** Each freeze copied the bitmap and each checkpoint
compared two copies, which cost 3% to 7% of the rate at 256 GiB with a
small cache. The bitmap now keeps the words that changed
(`design.md` 36.5): 30 K to 33 K and 71 K to 76 K, the rates of the
2 GiB store.

## 5. Candidates for the implementation

From the report's ranked list, put in order again by what the profile
of this engine showed. "Source" is what papers measured on other
engines; none of it is a promise here.

### 5.1 The list

| # | Candidate | Source | In this engine's profile | Format | Cost |
|---|---|---|---|---|---|
| 1 | A commit waits a little for others, as a setting | Log bytes fall as commits share a unit | The log writes 1.1 to 1.2 times the payload at 64 tasks, 2.2 to 2.8 at 8 | No | Low |
| 2 | The rest of the policy as settings (3.2): thin and merge limits, delta limits, fold mark, log unit size, the share where a commit waits | Guidance only | Not measured | No | Low |
| 3 | Shortest separator at a leaf split; then a prefix in interior pages | +25% to +120% lookups, 1.2x to 3.5x fewer key bytes | Interior search was 15% of an in-cache run before section 35. It was changed again with no format change (`design.md` 37.1) and not profiled since | Prefix: yes | Medium |
| 4 | A 4-byte key head in each slot | +16% to +64% point operations in memory | `page::search` by itself was 19% of an in-cache run before section 35, about a third of it in leaves | Yes | Medium |
| 5 | Keep the keys a leaf changed in one buffer, not one vector each | | `log_key` was 14% of the time in `malloc` | No | Low |
| 6 | Interior pages reached by frame, not through the hash map | Hash table 10.7 ns against 1.8 ns for an access | `Core::resident` was 4% before section 35 | No | Low to medium |
| 7 | More reads in flight for one batch | 16.5 K to 183 K transactions with 128 reads in flight | A batch loads its missing pages one after the other | No | Medium |
| 10 | Changes of interior pages as deltas | Parents double to triple the bytes of a leaf that moves | Not measured apart | Yes | High |

### 5.2 The open ones

The open ones, by cost and by whether the format changes:

| | No format change | Format change |
|---|---|---|
| Low cost | 1, 2, 5 | |
| Low to medium | 6 | |
| Medium | 7 | 3 (the prefix part), 4 |
| High | | 10 |

### 5.3 Done or settled

Done or settled since the list was made:

| # | Candidate | State |
|---|---|---|
| 2 | The two shares that start a checkpoint, as settings | **Done** (`design.md` 38): a quarter of the cache dirty gives 5% more uniform overwrites in the cache |
| 8 | The checksum of a loaded page | Kept on purpose. It is 9% with a small cache, and it is the check that finds damage |
| 9 | Free space saved by what changed (4.2) | **Done** (`design.md` 36.1): half the tree bytes at 256 GiB with a small cache |
| 9a | The bitmap in memory: keep the changed words, not a copy and a comparison at every checkpoint | **Done** (`design.md` 36.5): the rate at 256 GiB is the rate at 2 GiB |

### 5.4 Left out

Left out by the evidence: block compression, per-key delta encoding,
leaves with fingerprints, Bε-tree buffers, a buffer manager on `mmap`,
a value log, another checksum.

## 6. Running the benchmark again

### 6.1 The command

```sh
# on the test machine; <drive> is overwritten: 2 GiB from its start
echo "write through" > /sys/block/<nvme>/queue/write_cache
BT_TASKS=64 BT_ARENA_MB=256 BT_UPDATES=1000000 \
    taskset -c 4 target/release/examples/bench_uring /dev/disk/by-id/<drive> write-through
echo "write back" > /sys/block/<nvme>/queue/write_cache
```

### 6.2 The variables

| Variable | For |
|---|---|
| `BT_PAGE_SIZE=4096 \| 8192 \| 16384 \| 32768` | The page size |
| `BT_DELTA_CAP_MB=64` | The delta cap |
| `BT_WORKLOAD=osd` | The OSD-shaped transaction |
| `BT_STORE_GB=256` | The size of the device, and so of the bitmap |
| `BT_LOG_MB=1024` | The log ring |
| `BT_CKPT_LOG_PCT`, `BT_CKPT_DIRTY_PCT`, `BT_CKPT_SECS` | What starts a checkpoint |

All variables with their defaults: [`getting-started.md`](getting-started.md) section 9.

### 6.3 A profile

A profile of one run alone: start the benchmark, then
`perf record -g -p <pid> -- sleep 8` while that run is going. Build with
`RUSTFLAGS="-C force-frame-pointers=yes"` for the call stacks.

### 6.4 Cautions

Two cautions for anyone comparing numbers:

- A run is 10 to 40 seconds on a drive that is nearly empty. The
  drive's own garbage collection does not show.
- Runs differ by 1% to 3%. Smaller differences than that mean nothing.
