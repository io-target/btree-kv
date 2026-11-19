# Plan: the remaining work

Status: plan only. Nothing here is built.

[`plan.md`](plan.md) section 7a lists what is done. This file plans what
is left. The order follows the benchmark in
[`design.md`](design.md) section 18: the largest measured cost first.

Where there was a choice, this plan **follows croit/ceph-rust** (the local
snapshot; line numbers are from it). Each item says what ceph-rust does and where, so the choice
can be checked. Three items of the first draft are dropped for that
reason; they are listed at the end.

| # | Item | Size | ceph-rust does it? |
|---|---|---|---|
| 17 | Leaf deltas | Large (5 commits) | Yes: `delta.rs`, `Tree::settle` |
| 18 | Checkpoint hook | Small | Yes, for its bitmap chunks: `State::flush_chunks` |
| 19 | Prefix compression, then compact interior pages | Medium | Yes: `page.rs` |
| 20 | Direct I/O in `bt-uring` | Medium | Yes: its kernel backend |
| 21 | `bytes` conversions | Small | Yes: `IoBuf::into_shared`, `BlockDev::view_buf` |
| 22 | Housekeeping | Small | - |

Rules that stay as they are: one thing per commit, each with its model
test and crash test; `design.md` updated in the same commit; no change
spans an `.await`.

---

## Contents

- [17. Leaf deltas](#17-leaf-deltas)
  - [17.1 The problem](#171-the-problem)
  - [17.2 The idea](#172-the-idea)
  - [17.3 Design, as in ceph-rust](#173-design-as-in-ceph-rust)
  - [17.4 How this fits our tree](#174-how-this-fits-our-tree)
  - [17.5 On the device](#175-on-the-device)
  - [17.6 The life of a chain](#176-the-life-of-a-chain)
  - [17.7 Commits](#177-commits)
  - [17.8 Decisions](#178-decisions)
- [18. Checkpoint hook](#18-checkpoint-hook)
- [19. Prefix compression, then compact interior pages](#19-prefix-compression-then-compact-interior-pages)
- [20. Direct I/O in `bt-uring`](#20-direct-io-in-bt-uring)
- [21. `bytes` conversions](#21-bytes-conversions)
- [22. Housekeeping](#22-housekeeping)
- [Not planned, to stay with ceph-rust](#not-planned-to-stay-with-ceph-rust)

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
 delta directory: which delta pages exist     the chains of all leaves, under a cap
```

### 17.3 Design, as in ceph-rust

| Part | Rule | ceph-rust |
|---|---|---|
| When it is decided | At the freeze, page by page: a dirty leaf *settles* as a delta entry or is written whole | `Tree::settle`, `tree.rs:4255` |
| A leaf settles when | It has a version on the device (its *base*), it had no structural change, its entry and chain are within the limits, and the delta budget has room | The same checks in `settle` |
| Touch log | Per dirty leaf: the keys a put or delete changed since its last freeze | `touch_key` (ceph-rust also logs spans for range deletes, `touch_span`; here a leaf changed by a range delete, a split or a merge is simply written whole) |
| Limits | One entry up to a quarter page; a chain up to half a page | `tree.rs:1206-1208` |
| Chains in memory | **All chains are kept in memory**, under a cap (16 MiB per tree by default), and loaded when the tree opens | `set_delta`, `load_delta_page` |
| Delta pages on the device | At most 4 times the cap, and at most 1/16 of the tree's pages | `delta_max_pages`, `tree.rs:1272` |
| Loading a leaf | Read the base, check it against its parent, then apply its chain from memory. No extra read | `install`, `tree.rs:1558` |
| Binding | An entry applies only to the exact base: address **and** checksum. Chains are keyed by both; an entry for another checksum at that address is skipped, not an error | `delta.rs:13-16` |
| Folding | When the cap or the page bound is passed, the oldest chains are folded back: their leaves are loaded and written whole, at most 64 per checkpoint | `MAX_FOLD`, `tree.rs:43` |
| Cleaning | Old delta pages are cleaned by copying their live chains forward | "relog" |
| Interior pages | No deltas. An interior page is not written if it has no change of its own and none of its children was written | the end of `settle`, `tree.rs:4306-4311` |

### 17.4 How this fits our tree

Our tree gives a changed page its new address at the first change, and
retires the old one. ceph-rust instead gives a page its address at the
freeze. So settling here means **undoing the move**, and it must happen
**inside the freeze step**, before the checkpoint copies the bitmap and
takes the retired list. Done later, the old address would already be on
its way to being freed.

```
 leaf L was clean at address 12 (its base); a put moved it to 42, retired 12, and made P name 42

 inside freeze(), bottom-up, L settles:
   build its delta entry from the touch log:   (base 12, crc of the base, the changed keys)
   L goes back to address 12 and is clean;     12 leaves the retired list;  42 is free again
   P names (12, crc of the base) again

 then P, with no change of its own and no child that will be written:
   P goes back to its own base address in the same way, and is clean
```

| What | Rule |
|---|---|
| `base` of a frame | The address and checksum of its version on the device. Set when a page is installed and when a checkpoint has written it. A clean page with a chain has an image that is *base plus chain*: checks compare the base checksum kept in the frame, not the buffer's |
| Why a page is dirty | Two flags: *own change* (its content changed in a way a delta cannot or may not carry) and *structural* (split, merge, range delete, a new page). Set in `add_child`, `split_page`, `unlink`, `merge`, `del_range_in`, `collapse_root`. A put or delete in a leaf sets neither: it only adds to the touch log |
| The freeze | One step, memory only, as today, but no longer free of work: it walks the dirty pages and builds the delta entries of the leaves that settle. Its cost grows with the number of dirty leaves. ceph-rust slices this; here it is measured first (17d) |
| Copy-before-write | After the freeze a settled leaf is clean, so a later change treats it like any clean page. A page that is **copied aside** for a running checkpoint (it was dirty at the freeze and is changed before the checkpoint wrote it) loses its base: its copy is written at the old address, and the page in memory is no longer "that version plus a few changes". Its touch log and both flags are cleared with it |
| No base | A page without a base is always written whole; this test comes before the flag tests. That covers new pages and pages that were copied aside. A page gets its base when a checkpoint writes it from memory, and its touch log and flags are cleared then, so the new base starts with an empty log |
| Nothing to write | A dirty leaf with an empty touch log and no flag (a range delete that removed nothing from it) goes back to its base without an entry |
| The checkpoint writes | The pages that did not settle, then the delta pages and the delta directory, then the bitmap, then the root slot |
| A checkpoint with only settled leaves | Still writes delta pages, directory, bitmap and slot: "nothing changed" now also needs "no entry was built" |

### 17.5 On the device

| Part | Rule |
|---|---|
| Delta page | A new page kind: checksum, own address, then entries: base address, base checksum, length, the changes (put key value, delete key). A delta page is written once and never appended to |
| A checksum never repeats at an address | Every page is sealed with the number of the checkpoint that writes it (today the field is 0). So a durable page written later at a reused address does not repeat the checksum of an older page there, even with the same content. An entry also holds the checkpoint number of its base and applies only to a page sealed with exactly that number, so an old entry left in a delta page can never bind to a later page |
| Applying an entry | Deletes first, then puts, so the page cannot overflow on the way. A page that still overflows, or an entry that does not parse, is `Corrupt`, never a panic |
| Delta directory | A chain of pages like the bitmap chain: the address and checksum of every live delta page. Each checkpoint that changes it writes a new chain; the old one is retired like the old bitmap chain |
| Root slot | Version 2: it also names the first directory page and its checksum. A version 1 slot is read as "no delta pages" |
| Order | Delta pages and directory are written and synced before the root slot. A crash before the slot leaves the old tree, old chains and old directory, all untouched |
| Space | Delta and directory pages are in the bitmap. `check` counts them. The checkpoint reserve covers the delta budget and the directory |

### 17.6 The life of a chain

| Event | What happens |
|---|---|
| A leaf settles | Its entry joins the chain of its base address in memory; the delta page that holds it counts one more live entry |
| The leaf is written whole, dropped, or reaped | Its base address is retired as today. The chain stays: the running or previous checkpoint may still need it. (The retired list becomes a set, so that a settling leaf can take its base address out of it cheaply) |
| The base address is freed (a checkpoint is durable) | The chain dies. Each delta page that held one of its entries counts one less; a delta page with no live entry is retired |
| Open | Every delta page of the directory is read. Entries whose base address is free in the bitmap are skipped |

### 17.7 Commits

| Commit | Adds | Tested by |
|---|---|---|
| 17a | Formats only: the changes of an entry (encode, apply to a page), the delta page, the directory page, root slot version 2 that still reads version 1; pages sealed with the checkpoint number | Unit tests; a fuzz test that damages entries and applies whatever validates; a version 1 slot opens |
| 17b | `base` and the two dirty flags; the touch log; settling inside the freeze; delta pages and directory in a checkpoint; chains in memory and their life; `install` applies a chain; `check` covers chains and space; a simple budget (refuse when the bounds are passed) | Tree model test with a small cache; reload and compare; crash at every write of a checkpoint; in `bt-kv`: the crash-at-every-write run and log replay over leaves that have chains |
| 17c | Folding the oldest chains (64 per checkpoint) and cleaning old delta pages | A long overwrite run on a small device: delta pages stay under their bound and no page leaks |
| 17d | The cap as configuration; the cost of the freeze step measured; benchmark numbers in `design.md` | The benchmark with a cache larger and smaller than the tree. Criterion: tree bytes per uniform overwrite, **bitmap included**, fall from about 10 KiB to under 3 KiB when the tree is in the cache |

| 17e | **Added after 17d measured it.** The freeze stalled every task for about 0.1 s when many leaves were dirty. Stop building the bitmap bytes per leaf; build the leaves' entries ahead of the freeze, in slices | Done: 145 ms to 57 ms (`design.md` 22.3). A leaf that changes after its entry was built |
| 17f | **Open.** The rest of the stall: build the delta pages of a checkpoint in slices while it writes (addresses are given in the freeze, content later), then look at the bookkeeping per leaf | The longest freeze of the benchmark under 10 ms |

17a to 17e are done. Result of 17d: the criterion (under 3 KiB) is met
with a cap of about a third of the tree, not with the default 16 MiB
(`design.md` 22.1).

### 17.8 Decisions

| Question | Decision | Why |
|---|---|---|
| Entries in memory, or only an index? | Entries in memory, under a cap | As ceph-rust. With a working set far wider than the cap, deltas are refused and leaves are written whole again; ceph-rust's counters show that too. The cap is configurable so it can be measured |
| When is a leaf's form decided? | Inside the freeze step | As ceph-rust decides at its freeze. In our tree it cannot be later (17.4) |
| May an interior page have deltas? | No | As ceph-rust |
| An extra read for a leaf with a chain? | No: the chain is in memory | Follows from the first row |
| Does `Tree::check` verify chains? | Yes | ceph-rust's `fsck.rs:187` applies chains and checks delta pages against the bitmap |

---

## 18. Checkpoint hook

**Goal.** A caller keeps state that must match the tree at a checkpoint,
such as a block allocator, as keys in the tree, without logging them.

**ceph-rust.** Its allocator bitmap lives in memory. Before a freeze,
`State::flush_chunks` puts the changed bitmap chunks into the tree as `f`
keys (`state.rs:1018`). It first probes the path of every key; on a
miss it changes nothing, the pages are loaded, and it runs again. No log
record is written for these keys.

| Part | Rule |
|---|---|
| API | **Done, changed while building** (`design.md` 23): `store.set_checkpoint_hook(hook)`, because the store also makes checkpoints by itself and each must call the hook; `commit_with(batch, at_apply)`, so that the caller's state changes in the step that applies; `apply_unlogged` for the slices. The hook fills a batch with puts and deletes |
| Probe, then put | The store asks the hook for its batch, makes every page on the way to its keys resident, and applies it in the step that freezes the tree. If a page is missing in that step, nothing is applied, the page is loaded, and the hook is asked again |
| Not logged | The state is a function of the log records up to the checkpoint LSN. After a crash, replay rebuilds it through the replay hook |
| In slices | Like ceph-rust, a large set of keys may be put in several steps before the freeze; the step that freezes puts the rest |

Tests: an allocator model kept through hooks; crash at every write; after
a restart the state in the tree plus the replayed payloads equals the
model.

---

## 19. Prefix compression, then compact interior pages

**ceph-rust.** A page stores the common prefix of its keys once
(`plen` in the header, `page.rs:10-14`). Interior pages also have a
second, denser format: front-coded keys with a restart point every 16
entries and 5-byte child addresses, about 13 bytes per child instead of
21 (`page.rs:21-50`).

| Commit | Adds | Rule |
|---|---|---|
| 19a | Prefix compression. **Done for leaves** (`design.md` 24); interior pages are left to 19b, which gives them their own form | Page version 2: the prefix after the header, entries hold suffixes. Version 1 pages stay readable; a page is written in version 2 when it is next written whole. `max_key` and `max_entry` keep counting the full key |
| 19b | Compact interior pages. **Put off after measuring**: the benchmark tree has about 17,000 leaves and 55 interior pages (0.3 % of the tree; about 1 % with 70-byte keys). A denser interior page would save a few dozen pages. Not worth a second page format now; to look at again if a tree with long keys and little cache shows interior pages in its reads |

A delta entry holds whole keys, so it applies to a base page of either
version.

Tests: the page model and fuzz tests for every format; a store written
with version 1 pages opens and converts as it is used.

---

## 20. Direct I/O in `bt-uring`

**ceph-rust.** Its engine block is 4 KiB. A drive with 512-byte sectors
is used eight sectors at a time (`lib.rs:71`, `sio.rs:7`). A drive with
power-loss protection gets no flush; a drive with a volatile write cache
gets FUA on every write (`crates/nvme/src/lib.rs:118-120`).

| Part | Rule |
|---|---|
| Buffer type | `AlignedBuf`: block-aligned memory from the device, implementing `IoBuf`. This is what `Device::Buf` was made generic for |
| Open | `O_DIRECT`. The device reports blocks of 4 KiB; on a drive with 512-byte sectors one block is eight sectors |
| Torn blocks | On such a drive a 4 KiB block can tear. Page and log checksums catch it, as in ceph-rust |
| Durability | Write-through drive: `sync` does nothing. Volatile cache: every write carries FUA, and `sync` still does nothing |
| Registered buffers | A pool registered with the ring; `ReadFixed` and `WriteFixed`. **Done in 20b** (`design.md` 28), in the shape of ceph-rust's kernel backend: one arena as fixed buffer 0, plain requests for buffers outside it |
| State | 20a done: `AlignedBuf`, `Options::direct`, `Durability::{Sync, WriteThrough, Fua}` (`design.md` 25) |

Tests: the `bt-uring` and store tests with `O_DIRECT`; a run on a real
NVMe drive of the test host.

---

## 21. `bytes` conversions

As ceph-rust's `IoBuf::into_shared` and `BlockDev::view_buf`
(`crates/nvme/src/lib.rs:374`, `:484`), behind a feature flag `bytes` in
`bt-io`:

| Call | Meaning |
|---|---|
| `IoBuf::into_shared(self) -> Bytes` | A filled read buffer becomes shared, immutable bytes with no copy, for a network reply |
| `Device::view(&Bytes) -> Option<Self::Buf>` | A write borrows existing bytes with no copy when the backend can; `None` means the caller copies |

Tests: a shared read buffer returns its memory when the last owner drops
it; a write through a view writes the right bytes.

---

## 22. Housekeeping

| Item | What |
|---|---|
| Licence | Done: `MIT OR Apache-2.0` in `Cargo.toml`, with `LICENSE-MIT` and `LICENSE-APACHE`, as the ioutgt project |
| Benchmark on a real drive | The bench example on `bt-uring` on the test host, next to the numbers of the simulated device |
| Batch size limit | Replace the "four times the cache" loop limit by counting the distinct pages a batch needs |

---

## Not planned, to stay with ceph-rust

| Idea of the first draft | What ceph-rust does | So |
|---|---|---|
| Vectored writes in `Device`, to save one copy per log record | Its device trait writes one buffer per command; a log unit is built by copying header and payload into it (`shard.rs:4945`) | We keep the copy: three copies of a written value |
| Incremental bitmap of tree pages | Its tree-page bitmap (the "meta image") is rewritten whole whenever anything changed (`tree.rs:4468-4471`) | Done differently: a checkpoint writes the list of the bits that changed (`design.md` 36.1) |
| Leaves smaller than interior pages | One `node_size` for every page (`layout.rs:206`) | One page size |
| Persist the dead list of range deletes | It does persist it, in the meta image (`tree.rs:3628`) | Ours is reaped before each freeze instead. This is a difference that stays for now; revisit if large deletes make checkpoints slow |
