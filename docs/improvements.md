# Improvements: research, what was tried, what is proposed

A round of research into the on-disk layout and the B+tree
implementation, with measurements on a real NVMe drive.

| Part | State |
|---|---|
| Research of the literature and of production engines | Done: [`research/btree-improvements-report.md`](research/btree-improvements-report.md) |
| Five changes to the implementation, found by profiling | Done and measured: +8% to +30%. [`design.md`](design.md) section 35 |
| The page size and the delta cap as settings | Measured: section 3 here, `design.md` 35.5 |
| A more generic on-disk format | **Proposed**, not built: section 4 here. It needs a decision |
| More candidates for the implementation | Ranked: section 5 here |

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

No format changed. Details and tests: [`design.md`](design.md) section 35.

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
| `log_blocks` | Yes | Space against checkpoints and recovery time | Not swept |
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
change; the report gives what other engines use.

| Constant | Now | In | What other engines do |
|---|---|---|---|
| Checkpoint when the log is this full | 50% | `bt-kv` | LeanStore paces checkpoints by log bytes |
| Checkpoint when this share of the cache is dirty | 1/8 | `bt-kv` | |
| A commit waits when this share is dirty | 1/2 | `bt-kv` | |
| A leaf is thin below | 1/3 of a page | `bt-tree` | InnoDB merges below 50%; PostgreSQL never merges |
| Two leaves merge if they fit in | 65% of a page | `bt-tree` | |
| A delta entry is at most | 1/4 page | `bt-tree` | FAST'22: a byte cap of 25% to 50% of the page |
| A chain is at most | 1/2 page | `bt-tree` | The same |
| Chains are folded above | 75% of the cap | `bt-tree` | |
| A log unit is at most | 64 blocks | `bt-wal` | |
| A commit waits for other commits | Never | `bt-wal` | PostgreSQL `commit_delay`; Bf-tree waits 1 ms |

The first three matter most with a small cache: a cache of 4 925 pages
makes a checkpoint for every 615 dirty pages, about a hundred a second.

## 4. A more generic on-disk format (proposed)

The format of today is in [`disk-format.md`](disk-format.md). The
research compared it with LMDB, bbolt, redb, SQLite, WiredTiger, ext4,
XFS, btrfs, bcachefs and ZFS.

### 4.1 Where it stands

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

### 4.2 The proposal: one break, then flags

Change the format once, so that later changes are a flag and not a
break.

**Superblock, version 2.** One block; a second copy in block 1; the log
starts at block 2.

| Offset | Size | Field | Why |
|---|---|---|---|
| 0 | 4 | `crc` | As today |
| 4 | 4 | `magic` `BTKV` | As today |
| 8 | 4 | `version` = 2 | |
| 12 | 4 | `header_len` | A reader knows how much it understands |
| 16 | 8 | `id` | As today |
| 24 | 8 | `compat` | A feature an old reader may ignore |
| 32 | 8 | `ro_compat` | An old reader may read, not write |
| 40 | 8 | `incompat` | An old reader must refuse |
| 48 | 4 | `block_size` | The store says what it was made with |
| 52 | 4 | `page_size` | As today |
| 56 | 8 | `log_start` | The log by place and length, not by position: it can move or grow |
| 64 | 8 | `log_blocks` | As today |
| 72 | 8 | `tree_start` | |
| 80 | 1 | `checksum_type` | 1 = CRC-32C |
| 81 | 47 | zero | Room |

| Rule | Source |
|---|---|
| Unknown `compat` bit: go on. Unknown `ro_compat` bit: read only. Unknown `incompat` bit: refuse | ext4, btrfs |
| Spare bytes are zero and mean nothing. No setting is written "for later" | SQLite still carries header fields that must be 64, 32, 32 |
| The copy is at a fixed early block, not at the end | A copy at the end must move when the store grows |
| `Store::open` can read the configuration from the superblock | Today the caller must repeat it exactly |

**Root slot, version 3.** One new field: `tree_blocks`, the size of the
tree area. Then growing a store is one checkpoint.

**References and pages.** One spare byte in each:

| Where | New | What it opens |
|---|---|---|
| A reference | A count of units (1 today) | Interior and leaf pages of two sizes; runs of pages |
| A page header | A flags byte | A feature of one page, such as key heads in its slots |

**The bitmap.** Three ways, from the smallest step:

| Way | Cost of a checkpoint | Risk |
|---|---|---|
| Write only the bitmap pages with a changed bit | Follows the spread of the changes. One 8 KiB bitmap page covers 512 MiB | Low. Uniform overwrites still touch most pages |
| Write a list of what was taken and freed; the whole bitmap every N checkpoints | Follows the changes | Medium: a new part of recovery |
| Write nothing; build it at open by walking the tree | None | Open time grows with the tree |

Today's cost: 16 MiB for each TiB of 8 KiB pages, at every checkpoint.
That is arithmetic. On the 2 GiB store of the benchmark it is 4 pages,
which is why no run shows it.

### 4.3 What it costs

| Item | Note |
|---|---|
| Code | Small in `bt-kv` (superblock) and `bt-tree/src/meta.rs` (slot). The bitmap is the large part |
| Old stores | A version 1 superblock is still read; the layout follows the version |
| Speed | None gained. This buys the room that later changes need |
| Tests | Old formats open; an unknown `incompat` bit is refused; a damaged block 0 opens from the copy |

**To decide:** whether to break the format now, and which bitmap way.

## 5. Candidates for the implementation

From the report's ranked list, put in order again by what the profile
of this engine showed. "Source" is what papers measured on other
engines; none of it is a promise here.

| # | Candidate | Source | In this engine's profile | Format | Cost |
|---|---|---|---|---|---|
| 1 | A commit waits a little for others, as a setting | Log bytes fall as commits share a unit | The log writes 1.1 to 1.2 times the payload at 64 tasks, 2.2 to 2.8 at 8 | No | Low |
| 2 | Policy as settings (3.2) | Guidance only | A hundred checkpoints a second with a small cache | No | Low |
| 3 | Shortest separator at a leaf split; then a prefix in interior pages | +25% to +120% lookups, 1.2x to 3.5x fewer key bytes | Interior search was 15% of an in-cache run before section 35. What is left was not profiled again | Prefix: yes | Medium |
| 4 | A 4-byte key head in each slot | +16% to +64% point operations in memory | `page::search` by itself was 19% of an in-cache run before section 35, about a third of it in leaves | Yes | Medium |
| 5 | Keep the keys a leaf changed in one buffer, not one vector each | | `log_key` was 14% of the time in `malloc` | No | Low |
| 6 | Interior pages reached by frame, not through the hash map | Hash table 10.7 ns against 1.8 ns for an access | `Core::resident` was 4% before section 35 | No | Low to medium |
| 7 | More reads in flight for one batch | 16.5 K to 183 K transactions with 128 reads in flight | A batch loads its missing pages one after the other | No | Medium |
| 8 | The checksum of a loaded page | | 9% with a small cache. It is the check that finds damage: keep it | | |
| 9 | Free space saved by what changed (4.2) | ZFS: sync 37.6 s to 22.7 s | Not seen at 2 GiB | Yes | Medium to high |
| 10 | Changes of interior pages as deltas | Parents double to triple the bytes of a leaf that moves | Not measured apart | Yes | High |

Left out by the evidence: block compression, per-key delta encoding,
leaves with fingerprints, Bε-tree buffers, a buffer manager on `mmap`,
a value log, another checksum.

## 6. Running the benchmark again

```sh
# on the test machine; <drive> is overwritten: 2 GiB from its start
echo "write through" > /sys/block/<nvme>/queue/write_cache
BT_TASKS=64 BT_ARENA_MB=256 BT_UPDATES=1000000 \
    taskset -c 4 target/release/examples/bench_uring /dev/disk/by-id/<drive> write-through
echo "write back" > /sys/block/<nvme>/queue/write_cache
```

| Variable | For |
|---|---|
| `BT_PAGE_SIZE=4096 \| 8192 \| 16384` | The page size (new) |
| `BT_DELTA_CAP_MB=64` | The delta cap |
| `BT_WORKLOAD=osd` | The OSD-shaped transaction |

A profile of one run alone: start the benchmark, then
`perf record -g -p <pid> -- sleep 8` while that run is going. Build with
`RUSTFLAGS="-C force-frame-pointers=yes"` for the call stacks.

Two cautions for anyone comparing numbers:

- A run is 10 to 40 seconds on a drive that is nearly empty. The
  drive's own garbage collection does not show.
- Runs differ by 1% to 3%. Smaller differences than that mean nothing.
