# Plan: the remaining work

Status: plan only. Nothing here is built.

[`plan.md`](plan.md) section 7a lists what is done. This file plans what
is left. The order follows the benchmark in
[`design.md`](design.md) section 18: the largest measured cost first.

Where there was a choice, this plan **follows croit/ceph-rust** (snapshot
`c272006`). Each item says what ceph-rust does and where, so the choice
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
| A leaf settles when | It is not new, it had no structural change (split, merge), its entry and chain are within the limits, and the delta budget has room | The same checks in `settle` |
| Touch log | Per dirty leaf: the keys changed since its last freeze | `touch_key` |
| Limits | One entry up to a quarter page; a chain up to half a page | `tree.rs:1206-1208` |
| Chains in memory | **All chains are kept in memory**, under a cap (16 MiB per tree, scaled with the memory target), and loaded when the store opens | `set_delta`, `load_delta_page` |
| Delta pages on the device | At most 4 times the cap, and at most 1/16 of the tree's pages | `delta_max_pages`, `tree.rs:1274` |
| Loading a leaf | Read the base, check it, apply its chain from memory. No extra read | `install` |
| Binding | An entry applies only to the exact base: address **and** checksum | `delta.rs` |
| Folding | When the cap or the page bound is passed, the oldest chains are folded back: their leaves are loaded and written whole, at most 64 per checkpoint | `MAX_FOLD`, `tree.rs:43` |
| Cleaning | Old delta pages are cleaned by copying their live chains forward | "relog" |
| Interior pages | No deltas. An interior page is written only if a child moved or its own content changed | `ckpt_fz_clean` |

**How this fits our tree.** A changed page here gets its new address when
it is first changed, and its parents are changed to name it. To settle a
leaf at the freeze:

```
 leaf L was clean at address 12; a put moved it to 42 and made P name 42

 at the freeze, L settles:
   write a delta entry for (12, crc of the base)
   L goes back to address 12; P names 12 again; address 42 is free (it was never written)
   P: was naming a child its only change?  then P is not written either
```

So each dirty page remembers **why** it is dirty: its own content
changed, or only the name of a child. The path stays in memory from the
change to the freeze, as today, so the parent is always there.

**A known limit, taken over with the design.** Chains live in memory
under a cap. When the working set is far wider than the cap, deltas are
refused and leaves are written whole again; ceph-rust's own counters
show it (2.9 million refused in 90 seconds on a tree four times its
cache). Keeping only an index in memory would lift that at the price of
one more read per leaf load. It is not planned now; the cap is a
configuration value so the effect can be measured first.

### 17.4 Checkpoints beside changes

ceph-rust freezes in slices, and a change that meets a page waiting for
the freeze makes it settle first. Our freeze is one step and copies
nothing, so the same effect comes from copy-before-write:

| Leaf at the freeze | Changed again before the checkpoint settled it? | What the checkpoint writes |
|---|---|---|
| Dirty | No | It settles when the checkpoint reaches it |
| Dirty | Yes | It is settled in the step of that change, before the change is applied |

### 17.5 Commits

| Commit | Adds | Tested by |
|---|---|---|
| 17a | Why a page is dirty (own content, or only a child's name), so that a parent whose child settled is not written. Then delta entry and delta page formats: encode, apply to a page, validate | Unit tests; a fuzz test that damages entries and applies whatever validates |
| 17b | The touch log; at the freeze a leaf settles as an entry or is written whole; the directory of delta pages; open loads the chains; a loaded leaf gets its chain applied | Model test; reload and compare; crash at every write of a checkpoint |
| 17c | Copy-before-write for touch logs | The "changes during 40 checkpoints" test: every checkpoint opens to the model at its freeze |
| 17d | The cap and the page bound; folding the oldest chains (64 per checkpoint); cleaning old delta pages | A long overwrite run on a small device: delta pages stay under their budget and no page leaks |
| 17e | The cap as configuration; benchmark numbers in `design.md`, with a cache larger and smaller than the tree | The benchmark: tree bytes per uniform overwrite fall from about 10 KiB toward 1 to 2 KiB |

### 17.6 Decisions

| Question | Decision | Why |
|---|---|---|
| Entries in memory, or only an index? | Entries in memory, under a cap | As ceph-rust. The limit is noted in 17.3 |
| When is a leaf's form decided? | At the freeze | As ceph-rust (`settle`) |
| May an interior page have deltas? | No | As ceph-rust |
| An extra read for a leaf with a chain? | No: the chain is in memory | Follows from the first row |
| Does `Tree::check` verify chains? | Yes | ceph-rust's `fsck.rs` applies chains and checks delta pages against the bitmap |

---

## 18. Checkpoint hook

**Goal.** A caller keeps state that must match the tree at a checkpoint,
such as a block allocator, as keys in the tree, without logging them.

**ceph-rust.** Its allocator bitmap lives in memory. Before a freeze,
`State::flush_chunks` puts the changed bitmap chunks into the tree as `f`
keys (`state.rs:1006-1047`). It first probes the path of every key; on a
miss it changes nothing, the pages are loaded, and it runs again. No log
record is written for these keys.

| Part | Rule |
|---|---|
| API | `store.checkpoint_with(hook)`. The hook fills a batch with puts and deletes |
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
| 19a | Prefix compression | Page version 2: the prefix after the header, entries hold suffixes. Version 1 pages stay readable; a page is written in version 2 when it is next written whole. `max_key` and `max_entry` keep counting the full key |
| 19b | Compact interior pages | A second interior format, chosen when a page is rebuilt. Only after 19a is measured |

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
| Registered buffers | A pool registered with the ring; `ReadFixed` and `WriteFixed` |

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
| `LICENSE` | The LGPL-3.0 text, to match the SPDX id in `Cargo.toml` |
| Benchmark on a real drive | The bench example on `bt-uring` on the test host, next to the numbers of the simulated device |
| Batch size limit | Replace the "four times the cache" loop limit by counting the distinct pages a batch needs |

---

## Not planned, to stay with ceph-rust

| Idea of the first draft | What ceph-rust does | So |
|---|---|---|
| Vectored writes in `Device`, to save one copy per log record | Its device trait writes one buffer per command; a log unit is built by copying header and payload into it (`shard.rs:4945`) | We keep the copy: three copies of a written value |
| Incremental bitmap of tree pages | Its tree-page bitmap (the "meta image") is rewritten whole whenever anything changed (`tree.rs:4468-4471`) | We keep writing ours whole |
| Leaves smaller than interior pages | One `node_size` for every page (`layout.rs:206`) | One page size |
| Persist the dead list of range deletes | It does persist it, in the meta image (`tree.rs:3628`) | Ours is reaped before each freeze instead. This is a difference that stays for now; revisit if large deletes make checkpoints slow |
