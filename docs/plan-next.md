# Plan: the remaining work

Status: plan only. Nothing here is built.

[`plan.md`](plan.md) section 7a lists what is done. This file plans what
is left. The order follows the benchmark in
[`design.md`](design.md) section 18: the largest measured cost first.

Each item lists **open questions**. They are decisions for the project
owner; the text gives my proposal for each.

| # | Item | Size | Why in this place |
|---|---|---|---|
| 17 | Leaf deltas | Large (5 commits) | A uniform overwrite writes 15 times its payload; the reference writes about 2 |
| 18 | Vectored writes in `Device` | Small | Three copies of a written value become two; log units stop wasting a copy |
| 19 | Incremental bitmap | Medium | The whole bitmap is rewritten at every checkpoint |
| 20 | Checkpoint hook | Small | A caller can keep its own state in the tree |
| 21 | Prefix compression | Medium | Denser pages; the first page format change |
| 22 | Smaller leaves | Medium | Halves the cost when the tree is larger than the cache |
| 23 | Direct I/O in `bt-uring` | Medium | Real drives |
| 24 | `bytes` conversions | Small | Zero copy for a caller's own data |
| 25 | Housekeeping | Small | License file, benchmark on a real drive |

Rules that stay as they are: one thing per commit, each with its model
test and crash test; `design.md` updated in the same commit; no change
spans an `.await`.

---

## 17. Leaf deltas

### 17.1 The problem

Today a changed leaf is written whole at the next checkpoint, at a new
address, and so is every page on the way to the root.

```
 one commit changes 3 small records in 3 leaves
   today:        3 leaves x 8 KiB (+ parents)  for about 660 bytes of change
   with deltas:  3 delta entries of about 250 bytes, packed into one shared page
```

### 17.2 The idea

A leaf with a small change keeps its address. The checkpoint writes only
the change, as a **delta entry** in a shared **delta page**. The leaf on
the device is then *base page + its chain of entries*.

```
 on the device                                in memory
 -------------                                ---------
 leaf @12 (base, unchanged)                   leaf @12 = base with its chain applied
 delta page @40: [entry for @12][entry for @31][entry for @12] ...
 delta directory: which delta pages exist, with checksums
```

### 17.3 Design

| Part | Rule |
|---|---|
| Three states of a leaf in memory | *Clean*; *delta-dirty* (changed, keeps its address, parent untouched); *dirty* (as today: new address, path dirty) |
| Touch log | Per delta-dirty leaf: the keys changed since its last checkpoint |
| When a change makes a leaf delta-dirty | The leaf is clean or delta-dirty, the change is not structural, and the leaf's chain plus its touch log stays under the limits |
| Promotion to dirty | Happens inside `apply`, where the path is in memory: on a split, a merge, an unlink, or when a limit would be passed. Never at the freeze |
| Limits | One entry up to a quarter page; a chain up to half a page; all delta pages up to 1/16 of the device's pages |
| Delta entry | Base address, base checksum, then the net changes: put (key, value) or delete (key) |
| Binding | An entry applies only to the exact base it was made for: address **and** checksum. A lost write of a base or of a delta page is detected |
| Delta directory | A chain of pages named by the root slot, like the bitmap: the address and checksum of every delta page. Written with each checkpoint that changes it |
| Index in memory | Leaf address -> the delta pages that hold entries for it. A few bytes per chain. The entries themselves are **not** kept in memory |
| Loading a leaf | Read the base, check it against its parent, read the delta pages the index names, apply the entries in order, then install |
| Space | A delta page is free when no live entry is left in it. An entry dies when its leaf is written whole or dropped |
| Cleaning | A checkpoint copies the live entries of the emptiest delta pages forward, a bounded number per checkpoint |

**Why the entries are not kept in memory.** The reference keeps every
chain in RAM under a cap. Its own measurements show the cap filling up
when the working set is wide, after which it writes whole leaves again
(2.9 million deltas refused in 90 seconds). An index costs a few bytes
per leaf instead of the chain itself. The price is one more read when a
leaf with a chain is loaded.

### 17.4 Checkpoints beside changes

The copy-before-write rule extends to touch logs:

| Leaf at the freeze | Changed again before the checkpoint wrote its entry? | What the checkpoint writes |
|---|---|---|
| Delta-dirty | No | An entry built from the touch log and the page in memory |
| Delta-dirty | Yes | The entry that was built in the step of that change, before it was applied |

So a freeze still copies nothing, and a delta entry always shows the leaf
as it was at the freeze.

### 17.5 Commits

| Commit | Adds | Tested by |
|---|---|---|
| 17a | Delta entry and delta page formats: encode, apply to a page, validate | Unit tests; a fuzz test that damages entries and applies whatever validates |
| 17b | Delta-dirty leaves, the touch log, promotion; checkpoints write entries and the directory; open builds the index; leaves load with their chain | Model test; reload and compare; crash at every write of a checkpoint |
| 17c | Copy-before-write for touch logs | The "changes during 40 checkpoints" test: every checkpoint opens to the model at its freeze |
| 17d | Dead entries, freeing delta pages, cleaning | A long overwrite run on a small device: delta pages stay under their budget and no page leaks |
| 17e | Limits as configuration; benchmark numbers in `design.md` | The benchmark: tree bytes per uniform overwrite fall from about 10 KiB toward 1 to 2 KiB |

### 17.6 Open questions

| Question | Proposal |
|---|---|
| Entries in memory, or only an index? | Only an index (17.3) |
| May an interior page have deltas? | No. They are few and already shared by many commits |
| Read the delta pages of a leaf one by one, or together with the base? | Together: the index is known before the base is read, so the reads go out at once |
| Should `Tree::check` verify chains? | Yes: every index entry names a live delta page, and every delta page is accounted for in the bitmap |

---

## 18. Vectored writes in `Device`

**Goal.** A log unit is built today by copying each record into one
device buffer. With a vectored write the batch buffers go to the device
as they are.

| Part | Rule |
|---|---|
| Trait | `write_vectored_at(block, bufs)` with a default that copies into one buffer and calls `write_at`. Existing backends keep working |
| Buffers | The log needs its records in device buffers. So a `Batch` is built in a buffer the device allocated (`Batch::new_in(&dev)`), padded to whole blocks at commit |
| Unit header | Its own one-block buffer, first in the vector |
| Backends | `bt-uring`: `Writev`. Simulator: write the parts in order, and tear between any blocks at a crash |

Tests: the log's crash tests run again with vectored units; the
allocation test asserts that the copy count per commit fell.

**Open question.** A batch padded to whole blocks makes small commits
larger on the device. Proposal: use the vectored path only for records
above one block, and keep the copy for small ones.

---

## 19. Incremental bitmap

**Goal.** Write only the parts of the bitmap that changed.

| Part | Rule |
|---|---|
| Layout | The bitmap is cut into chunks of one page each. A small directory, named by the root slot, holds the address and checksum of every chunk |
| A checkpoint | Writes the chunks whose bits differ from the last checkpoint, to new addresses, and a new directory |
| Dirty tracking | A flag per chunk, set by every allocation, free and retire |
| Old chunks | Retired like any replaced page |

Tests: the checkpoint crash tests; a test that counts writes (one put on
a large device writes one bitmap chunk, not all of them); `check` still
proves the bitmap equals what is in use.

**Open question.** One directory page names about 300 chunks of 8 KiB,
which covers about 19 million pages (150 GiB). Proposal: a second
directory level only when a device needs it.

---

## 20. Checkpoint hook

**Goal.** A caller keeps state that must match the tree at a checkpoint,
such as a block allocator, as keys in the tree, without logging them.

```
 store.checkpoint_with(|batch| { batch.put(b"f...", bitmap_chunk); ... })
```

| Part | Rule |
|---|---|
| When the hook runs | In the step that freezes the tree, before the freeze |
| What it may do | Add puts and deletes to a batch. They are applied to the tree and are **not** logged |
| Why that is safe | The state it writes is a function of the log records up to the checkpoint LSN. Replay rebuilds it through the replay hook |
| Pages | The hook's keys need their pages in memory. The store first runs the hook to learn the keys, loads the pages, then runs the hook again in the freeze step and applies. The hook must give the same keys both times, or the store loads and tries again |

Tests: an allocator model kept by hooks; crash at every write; after a
restart the caller's state from the tree plus the replayed payloads equals
the model.

**Open question.** Running the hook twice is unusual. Proposal: accept
it, and document that the hook must be a pure function of the caller's
state.

---

## 21. Prefix compression

**Goal.** Store the common prefix of a page's keys once.

| Part | Rule |
|---|---|
| Format | Page version 2: `plen` in the header, the prefix after the header, entries hold key suffixes |
| Old pages | Version 1 pages stay readable. A page is written in version 2 when it is next written whole |
| Search | Compare the prefix once, then binary search over suffixes |
| Split, merge | The prefix is recomputed for each resulting page |
| Limits | `max_key` and `max_entry` keep counting the full key, so a page that fits compressed also fits after any change of prefix |

Tests: the page model and fuzz tests in both versions; a store written
with version 1 pages opens and converts as it is used; the benchmark
shows fewer pages for keys with a common prefix.

**Open question.** Front coding with restart points for interior pages
(the reference's "compact interior") is a larger change. Proposal: not
now; measure first.

---

## 22. Smaller leaves

**Goal.** A leaf of 4 KiB with interior pages of 8 KiB halves the cost
of an update that dirties a whole leaf.

| Part | Rule |
|---|---|
| Configuration | `leaf_size` and `page_size`, both set at format time. `leaf_size` divides `page_size` |
| Allocator | It hands out units of `leaf_size`. An interior page takes a run of units |
| Cache | The budget counts bytes, not pages |
| Fragmentation | A free run for an interior page may not exist. Then the page is placed where a run is free, found through a summary of free runs |

Tests: the full suites with both sizes equal and with 4 KiB leaves; a
fragmentation test on a nearly full device.

**Open question.** Is this still worth it after leaf deltas? Proposal:
decide after 17e, from the benchmark with a cache smaller than the tree.

---

## 23. Direct I/O in `bt-uring`

| Part | Rule |
|---|---|
| Buffer type | `AlignedBuf`: block-aligned memory from the device, implementing `IoBuf`. This is what `Device::Buf` was made generic for |
| Open | `O_DIRECT`; block size and count from the device |
| Registered buffers | A pool registered with the ring; `ReadFixed` and `WriteFixed` |
| `sync` | A flush command, or nothing on a write-through drive, chosen from what the device reports |

Tests: the `bt-uring` tests on a file with `O_DIRECT`; the store tests;
a run on a real NVMe drive.

**Open question.** Drives with 512-byte sectors (the test host's Samsung
drives) cannot hold 4 KiB atomic blocks. Proposal: require a logical
block size that divides the page size, and document that a torn page is
then possible and is caught by the page checksum.

---

## 24. `bytes` conversions

Behind a feature flag `bytes` in `bt-io`:

| Call | Meaning |
|---|---|
| `IoBuf::into_shared(self) -> Bytes` | A filled read buffer becomes shared, immutable bytes with no copy, for a network reply |
| `Device::view(&Bytes) -> Option<Self::Buf>` | A write borrows existing bytes with no copy when the backend can; `None` means the caller copies |

Tests: a read buffer shared and dropped on "another owner" returns its
memory; a write through a view writes the right bytes.

---

## 25. Housekeeping

| Item | What |
|---|---|
| `LICENSE` | The LGPL-3.0 text, to match the SPDX id in `Cargo.toml` |
| Benchmark on a real drive | The bench example on `bt-uring` on the test host, next to the numbers of the simulated device |
| Batch size limit | Replace the "four times the cache" loop limit by counting the distinct pages a batch needs |
| Dead list across checkpoints | Today a checkpoint reads the interior pages of deleted ranges before it freezes. If that proves slow for large deletes, persist the dead list instead |
