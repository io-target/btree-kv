# Verus and TLA+: what is proved, and what to prove next

Research for issue #144, on commit `ddb520b`, 2026-12-27. Nothing in the
code was changed for it.

The issue asks two questions:

1. Can one whole module be proved?
2. How can the modules that have proofs get more coverage?

Short answers:

| Question | Answer |
|---|---|
| 1 | `tree::meta` is whole already, by function count: all 12 functions have a contract. The best next one is `tree::alloc`: 9 functions are left, and it has a real model (a set of pages). After it `tree::batch`, `tree::page`, `tree::delta` |
| 2 | The largest gap is not inside the proved modules. It is their callers: `core.rs` (2769 lines) has no contract, so every "asked of the caller" row in `design.md` is read from the code. Next: the state of the log (`state_ok` is trusted), and the log ring in TLA+ (pad, wrap, torn unit are in no model) |

How to read this file:

| Mark | Meaning |
|---|---|
| **Checked** | I read it in the file and line named, or ran it |
| **Probe** | I ran a small file of my own through the pinned Verus. It shows what Verus takes. It is not the code of this crate |
| **Judgment** | My opinion. Sections 2.3, 4.4 and 5 are mostly this |

## Contents

- [1. What is proved today](#1-what-is-proved-today)
- [2. Question 1: a whole module](#2-question-1-a-whole-module)
- [3. What Verus can and cannot do, at the pinned release](#3-what-verus-can-and-cannot-do-at-the-pinned-release)
- [4. Question 2: the gaps](#4-question-2-the-gaps)
- [5. Next steps, ranked](#5-next-steps-ranked)
- [6. Open questions for the project owner](#6-open-questions-for-the-project-owner)
- [7. What I could not verify](#7-what-i-could-not-verify)

## 1. What is proved today

### 1.1 The tools, and what they print

| Tool | Pinned | Where | Ran here? |
|---|---|---|---|
| Verus | `0.2026.12.20.7c69201`, Rust `1.100.1` | `scripts/verus.env:2-3` | Yes |
| `vstd` | `=0.0.0-2026-12-20-0236` | `Cargo.toml:47` | |
| TLA+ (TLC) | `1.7.4` | `scripts/tla.env:2` | No: the jar is not on this machine |

`scripts/verus.sh` printed (43 s, **Checked**):

```text
verification results:: 2408 verified, 0 errors     (vstd)
verification results:: 415 verified, 0 errors      (btree-kv)
```

`scripts/tla.sh` stopped at its own check and ran nothing:

```text
scripts/tla.sh: tla2tools.jar of TLA+ 1.7.4 is not at ~/.cache/tla2tools-1.7.4.jar
```

So every claim about TLC below comes from reading the model, the script
and `design.md` section 46, not from a run.

CI runs both, in the jobs `verus` and `tla` (`.github/workflows/ci.yml:22`,
`:46`).

### 1.2 Verus, module by module

"Shipped lines" leaves out proof files, trusted files and test modules.
A function counts as "with a contract" if its attribute line has
`verus_spec(...)` with `requires` or `ensures`. I counted with a script
over the `fn` lines; the numbers are **Checked**, the line numbers are
those of the `fn`.

| Module | Shipped lines | With a contract | Without | Proof file (lines) |
|---|---|---|---|---|
| `io/crc.rs` | 11 | 1 of 1: `crc32c:8` (only passes the trusted contract on) | | `io/trusted.rs` (47) |
| `io/device.rs` | 177 | 2: `Geometry::check:43`, `check_region:57` | The traits `IoBuf`, `Device`; `DeviceRef` | `io/device/proof.rs` (89) |
| `io/slice.rs`, `clock.rs`, `event.rs`, `file.rs`, `sim.rs` | 58, 33, 56, 110, 424 | 0 | All | |
| `wal.rs` | 641 | 10: `Shape::max_record:132`, `unit_blocks:138`, `check_header:145`, `State::needed:172`, `State::check_room:190`, `u32_at:245`, `u64_at:250`, `put_u32:264`, `put_u64:269`, `encode:275` | 16 sync, 7 async. Among them `State::push:164`, `with:296`, `after:381`, `check_unit:433`, `append:484`, `next_unit:559`, `position_after:626`, `release:632` | `wal/proof.rs` (501), `wal/trusted.rs` (16) |
| `tree/meta.rs` | 226 | **12 of 12** | None | `tree/meta/proof.rs` (236) |
| `tree/alloc.rs` | 349 | 17 | 9: `eq:36`, `take_changed:105`, `pages:114`, `diff:175` (tests only), `byte_len:211`, `to_bytes:216`, `runs_of:259`, `Changes::runs:322`, `Changes::to_bytes:328` | `tree/alloc/proof.rs` (848) |
| `tree/batch.rs` | 213 | 9 | 6: `default:56`, `new:63`, `clear:110`, `is_empty:114`, `into_bytes:125`, `Ops::next:182`. `ops:131` is marked `external` | `tree/batch/proof.rs` (442) |
| `tree/delta.rs` | 244 | 6: `take:57`, `take_u16:64`, `next_change:70`, `apply:90`, `pass:97`, `entries:204` | 7: `push_put:38`, `push_del:47`, `merge:129`, `start:160`, `room:167`, `append:175`, `seal:193` | `tree/delta/proof.rs` (419) |
| `tree/page.rs` | 870 | 52 | 6: `init:180`, `lsn:210`, `set_child:325`, `free_space_for:498`, `split_point:705`, `seal:774`. `ChildRef::write:116` is marked `external` | `tree/page/proof.rs` (3574) |
| `tree/addr.rs` | 34 | 0 | 3 (a hasher) | |
| `tree/core.rs`, `core/scan.rs` | 2769, 151 | **0** | 133 sync functions | |
| `tree/tree.rs` | 834 before its test module (`:835`) | 0 | All; async, and `RefCell` (`:55`) | |
| `kv.rs` | 847 | 11: `Config::check:213`, `Layout::of:262`, `superblock:279`, `put_u32:300`, `put_u64:305`, `u32_at:310`, `u64_at:315`, `superblock_whole:330`, `read_superblock:340`, `encode_meta:372`, `decode_meta:387` | 14 async, 19 sync (the `Store`) | `kv/proof.rs` (303) |
| `uring.rs` | 685 | 0 | All (`unsafe`, the kernel) | |

What the contracts say is in `docs/design.md` sections 42 to 55
(`design.md:3402-4453`). One proof has no section there: the bitmap.
Its header says what it proves (`src/tree/alloc/proof.rs:1-12`): `alloc`
never hands out a page in use, and the map knows how many are free; the
model is the set `in_use` (`:36`), tied to the fields by `inv` (`:46`).

### 1.3 What is trusted

| Trusted | Where | Note |
|---|---|---|
| `crc32c_append`: same bytes, same checksum; nothing about the value | `src/io/trusted.rs:18` | |
| `<[T]>::fill` keeps the length | `src/io/trusted.rs:24` | |
| `to_le_bytes` of `u16`, `u32`, `u64` | `src/io/trusted.rs:30`, `:36`, `:42` | `vstd` has `from_le_bytes` only (`vstd/bytes.rs:99`, `:202`, `:367`) |
| `<[T]>::to_vec`, `u64::div_ceil`, `u64::from_be_bytes` | `src/tree/trusted.rs:10`, `:17`, `:67` | |
| `std` orders byte slices by the first byte that differs (an `axiom`) | `src/tree/trusted.rs:49` | |
| `usize::div_ceil` | `src/wal/trusted.rs:9` | |
| `state_ok`: the state that `check_room` finds | `design.md:3624` | Kept by `Wal::with`, `open`, `append`, `next_unit`, `release`, which are not under Verus. A test checks it |
| `placed`, `sizes_with` describe `next_unit` and `append` | `design.md:3625` | A second copy of the code, in the proof file |
| Every "asked of the caller" row | `design.md:3657-3661`, `3864-3880`, `3924-3944`, `3994-4011`, `4166-4180`, `4251-4266`, `4329-4338`, `4424-4430` | Verus checks them only where the caller has a contract too |
| A device gives back a buffer of the length asked | `design.md:3660`, `3822`, `3868`, `3930` | |

No `assume(...)`, `admit()` or `external_body` is in `src/` (**Checked**
with grep). Two functions are `external`: `Batch::ops`
(`src/tree/batch.rs:130`) and `ChildRef::write` (`src/tree/page.rs:115`).
One function has a larger solver budget (`src/tree/page.rs:504`), and two
lemmas a solver of their own (`src/tree/page/proof.rs:1382`, `:2149`).

### 1.4 TLA+

There is one model: `src/kv/model/Kv.tla` (273 lines). `wal` and `tree`
have none (`ls src/*/model` gives only `src/kv/model`).

| Part | What | Where |
|---|---|---|
| Steps | `Apply`, `StartUnit`, `FinishUnit`, `Return`, `Freeze`, `WritePages`, `SyncPages`, `WriteSlot`, `SyncSlot`, `Crash`, `Die` | `Kv.tla:90-241` |
| Rules | `VisibleBeforeDurable`, `Order`, `Release` (invariants), `Recovery` (a property of steps) | `Kv.tla:247-272`, `Kv.cfg:7-8` |
| Size | 3 batches, a ring of 2 units, 2 checkpoints, 2 crashes | `Kv.cfg:3-6` |
| Crash | Each write that no sync covered is kept, lost or torn, each alone | `Kv.tla:180-190` |
| Mistakes that TLC must report | 8 | `src/kv/model/Kv.mistakes` |

How a test run is checked against it (**Checked** in `scripts/tla.sh`):

| Step | Where |
|---|---|
| The script runs `cargo test --lib kv::tests::a_crash_` with `KV_TRACES` set | `scripts/tla.sh:77` |
| `Taped`, a wrapper of the simulated device, notes each write and sync; the tests note `apply`, `ret`, `open` | `src/kv/tests/tape.rs:1-8`, `:61` |
| TLC must find each trace to be a behavior of `Kv` | `scripts/tla.sh:57-62`, `:81-94`; `src/kv/model/trace/KvTrace.tla` |
| A test that records nothing fails the script | `scripts/tla.sh:79-84` |
| 9 changed traces must be refused, each at a named event | `src/kv/model/trace/KvTrace.mistakes`, `scripts/tla.sh:97-111` |

Three tests are traced: `src/kv/tests.rs:175`, `:557`, `:775`.

### 1.5 History

All of it was done in three days (`git log`, **Checked**):

| Date | Work |
|---|---|
| 2026-12-25 | Setup of both tools. `Geometry`, the room rule, the header check, the root slot, the superblock, the bitmap, the batch and delta decoders, the round trips. The `Kv` model, its mistakes, the traces |
| 2026-12-26 | `page.rs`: `validate`, the readers, `search`, `rebuild`, `clear`, the inserts, `remove`, `set_value` |
| 2026-12-27 | `split`, `tidy`, `delta::apply` |

## 2. Question 1: a whole module

### 2.1 What "proved whole" should mean

A proposal (**Judgment**). A module is whole when all four hold:

| # | Rule | Why |
|---|---|---|
| 1 | Every function that ships has a contract. No `external` | Verus reads only what is marked. A function that loses its line makes Verus "only verify less" (`src/tree/alloc/proof.rs:266-267`) |
| 2 | Every contract says at least: no panic, no overflow, the loops end | It is what Verus gives for any body it takes |
| 3 | The module has a model (a set, a map, a byte format), and each function is tied to it. Each encoder has a round trip with its decoder | Rule 2 alone lets a function return anything |
| 4 | What it trusts is a short list in one file, and what it asks of callers is a short list too | "Whole" ends at the border of the module |

Rule 1 needs a gate, or it decays. A test like `tests/layers.rs` could
fail when a `fn` in a listed file has no `verus_spec` line. Verus has
`--no-cheating` (`verus --help`: "Do not allow assume, admit,
verifier::external_body, and assume_specification"), but the crate needs
its trusted files, so that flag cannot be on for the whole crate.

### 2.2 The candidates, ranked

**Checked**: the code and the line numbers. **Probe**: the column "What
Verus says today"; see section 3.3. **Judgment**: the order and the cost.

| # | Module | Left to do | What "whole" would say | What Verus says today | Rewrite first (a commit of its own) |
|---|---|---|---|---|---|
| 0 | `tree/meta.rs` (226) | Nothing by count. Rule 4: the callers' rows at `design.md:3868-3871` | The slot and the chain pages round trip (done: `design.md:3838-3839`); `decode` is `Some` exactly when the page is good (done: `design.md:3531`) | All 12 pass | None |
| 1 | `tree/alloc.rs` (349) | `take_changed:105`, `to_bytes:216`, `runs_of:259`, `Changes::runs:322`, `Changes::to_bytes:328`, `eq:36`, `pages:114`, `byte_len:211` | A bitmap is a set of pages. `to_bytes` then `from_bytes` gives the same set. `take_changed` gives `Changes` that hold `changes_inv` (an assumption today: `alloc/proof.rs:10-12`). Toggling `runs()` in the base gives the changed bitmap: this is what a reopen does with a change list | `flat_map` is refused (`to_bytes`). `mem::take` has no contract (`take_changed`). `impl Iterator` as an argument is taken, but nothing is known of it (`runs_of`) | `to_bytes`: a loop with `extend_from_slice`. `runs_of`: take the words as a slice of pairs, or run the loop in both callers. `take_changed`: a `for` over `&self.changed`, then `clear()` |
| 2 | `tree/batch.rs` (213) | `clear:110`, `is_empty:114`, `into_bytes:125`, `new:63`, `default:56`, `Ops::next:182`, `ops:131` | A batch is a payload and a list of operations. `clear` gives the empty list with the same payload. `Ops` gives the list in order, and its `debug_assert!` never fires (said of `next_op`, not of `next`: `design.md:3568-3571`). The length cut at 4 GiB is gone (see 4.1) | `impl Iterator` for an own type is taken; the trait's contract for `next` must be met | A check of the lengths in `put`, `del`, `del_range`, or in `Store::apply_unlogged` |
| 3 | `tree/page.rs` (870) | `init:180`, `lsn:210`, `set_child:325`, `ChildRef::write:116`, `free_space_for:498`, `split_point:705`, `seal:774` | A page is a map (done for 52 functions). New: `init` gives a whole page, so "a page in memory is valid" starts from a proof. `seal` then `validate` gives `Ok`. `split_point` is at most `nslots`, and never gives an empty half of an interior page (not proved: `design.md:4340-4342`). `validate` accepts every valid page (not proved: `design.md:3909`) | `unwrap_or_else` with a closure and `<` on slices pass | Maybe none. `split_point` reads `suffix(p, at)` with `at < n`: fine as it is |
| 4 | `tree/delta.rs` (244) | `push_put:38`, `push_del:47`, `merge:129`, `start:160`, `room:167`, `append:175`, `seal:193`; a stronger contract for `entries:204` | A delta page is a list of entries. `start`, `append`, `seal`, then `entries` gives them back. `push_put` then `next_change` gives the change. `merge` then `apply` equals `apply` of each list in order | `Option::filter` has no contract (`room`). A `BTreeMap` with `&[u8]` keys is taken (`merge`) | `room`: an `if` for `.filter(..)`. `merge`: take a slice of lists, not `impl Iterator` |
| 5 | The pure part of `wal.rs` | `State::push`, and the bodies of `append`, `next_unit`, `release`, `position_after`, `after`, `check_unit` | See 4.2. Not a module today: the code sits in `impl<D: Device> Wal<D>` behind a `RefCell` (`src/wal.rs:228`) | `RefCell` is refused. `VecDeque::front`, `Option::is_some_and`, `Option::map_or` have no contract | Move the bookkeeping into methods of `State` and `Shape`. Then `Wal` only borrows and calls |
| 6 | `io/crc.rs`, `tree/addr.rs` | | Nothing worth a proof: one is a trusted call, the other a hash whose only rule is "no panic" | An `impl Hasher` with `chunks` passes as it is | |
| 7 | `tree/core.rs` (2769) | All of it | The tree as a map, across pages | Not read today: `Core<D: Device>` (`src/tree/core.rs:319`), and `Device` has `async fn`s. See 3.2 for a way in | Unknown until the spike of step 7 |

### 2.3 Which one first (Judgment)

`tree::alloc`, for three reasons:

- It is small, and the model (`in_use`) and its invariant exist.
- What is left closes a stated hole: `changes_inv` after `take_changed`
  is "an assumption" (`src/tree/alloc/proof.rs:11-12`).
- The round trips `to_bytes` / `from_bytes` and `runs` / `toggle` are the
  two ways a bitmap goes to the device and back. A wrong one gives a page
  out twice after a restart, which no page checksum catches.

`tree::meta` can be declared whole now, as the first use of the gate.

`tree::page` is the larger prize, and 52 of 59 functions are done. But
`split_point` and the completeness of `validate` are real proofs, and the
file's proofs are already "near the limit of the solver"
(`design.md:4450-4453`). It is better as the third.

## 3. What Verus can and cannot do, at the pinned release

### 3.1 From the official sources

The sources are the Verus repository at the pinned commit `7c69201`
(2026-12-20), and the `vstd` of that release as cargo unpacked it
(`~/.cargo/registry/src/*/vstd-0.0.0-2026-12-20-0236/`, written `vstd/`
below).

| Topic | What the source says | Source |
|---|---|---|
| `async fn`, `.await` | The guide's table says "Not supported" for async functions, async blocks and `await`. The table is dated 2026-05-13 | [features.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/features.md) |
| | But the test suite of the same commit has tests that pass: an `async fn` with `ensures`, and a caller that awaits it and uses the result | [async_functions.rs](https://github.com/verus-lang/verus/blob/7c69201/source/rust_verify_test/tests/async_functions.rs), lines 6-45 |
| | `vstd` has a contract for awaiting: `future.obeys_future_laws() ==> ret == future@` | `vstd/future.rs:71-81` |
| | So the guide's table is out of date for this point. The probes in 3.2 agree with the tests | |
| `RefCell`, `Cell` | "vstd alternatives": `PCell`, with a ghost permission. `std`'s types have no contract | features.md; [interior_mutability.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/interior_mutability.md); `grep RefCell vstd/std_specs/` finds nothing |
| Traits, associated types | "Supported". Generic associated types: lifetimes only. Trait objects (`dyn`): "Partially supported" | features.md |
| A trait of another crate, or one Verus cannot read | `external_trait_specification`: a second declaration that gives the trait's functions their contracts | [external_trait_specifications.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/external_trait_specifications.md) |
| Closures | "Supported"; closure types "Partially supported (no mutable captures)" | features.md |
| `for`, iterators | "Partially supported". A `for` works over any `Iterator` "as long as that type comes with appropriate Verus specifications". The invariant can name the iterator: `index()`, `seq()` | features.md; [iterators.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/iterators.md) |
| Iterator adaptors | Contracts for `map`, `zip`, `enumerate`, `filter`, `position`, `find`, `fold`, `rev`, `skip`, `take`, `collect`, `sum` and more. None for `flat_map` | `vstd/std_specs/iter.rs:75-513`; `grep flat_map vstd/std_specs/` finds nothing |
| Slices, `Vec` | "Supported". Contracts for `split_at_checked`, `copy_from_slice`, `copy_within`, `starts_with`, `chunks`, `Vec::truncate` | features.md; `vstd/std_specs/slice.rs:298`, `:644`, `:693`, `:723`, `:776`; `vstd/std_specs/vec.rs:344` |
| Bytes | `from_le_bytes` for `u8` to `u64`. No `to_le_bytes`, `from_be_bytes`, `div_ceil`, `to_vec`, `fill` | `vstd/bytes.rs:17`, `:99`, `:202`, `:367`; the grep found no other |
| Bit operations | "Supported". `trailing_zeros` and `count_ones` have contracts | features.md; `vstd/std_specs/bits.rs:636`, `:1052` |
| The `bit_vector` solver | Good for `&`, `\|`, `^`, `<<`, `>>`, and "decent" at arithmetic on bounded integers. It "cannot reason over symbolic integer values" (`int`, `nat`), and sees only what is in its own `assert` | [bitvec.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/bitvec.md), lines 48-59 |
| `HashMap`, `HashSet` | Contracts for `new`, `insert`, `get`, `remove`, `iter`, `keys`, `values`, the entry API. "If you use some custom build hasher ... the specification won't specify much unless you assume `builds_valid_hashers`" | `vstd/std_specs/hash.rs:1-30`, `:538-2403` |
| `BTreeMap`, `BTreeSet`, `VecDeque` | Contracts for `new`, `insert`, `get`, `remove`, `iter`, `len`, `keys`, `values`, cursors; `VecDeque`: index, `push_back`, `pop_front`, `iter` and more. No `VecDeque::front` | `vstd/std_specs/btree.rs:176-1986`; `vstd/std_specs/vecdeque.rs:69-330` |
| `verus_spec` outside `verus!` | `#[verus_spec(requires ... ensures ...)]` on a function; `#[verus_verify(...)]` for `external`, `external_body`, `spinoff_prover`, `rlimit(n)`; `proof!` and `proof_decl!` in a body. "The preferred way ... is to use `#[verus_spec]` for all executable functions, and use `verus!` for spec/proof functions" | [exec_attr.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/exec_attr.md) |
| Its limits | Ghost arguments (`with`, `proof_with!`) do not mix with exec functions written inside `verus!`. No statement-position macro inside `proof_decl!` | exec_attr.md, "Using a mix of ..." and "Ghost/Tracked variables across proof blocks" |
| `Drop`, `Debug`, `Pin`, function pointers, printing | "Not supported" | features.md |

### 3.2 Probes on the pinned Verus: what blocks `wal`, `tree.rs` and `core.rs`

Each row is a file of a few lines that I gave to `verus --edition 2024`.
**Probe**: a toy, not the crate.

| Probe | Result |
|---|---|
| A free `async fn` with `#[verus_spec(r => ensures r == 1)]`, and a second one that awaits it and adds 1 | `2 verified, 0 errors` |
| A trait with an `async fn`, inside `verus!` | `error: Verus does not currently support 'impl Trait' types in trait definitions` |
| The crate itself with `--no-external-by-default`, so that Verus reads everything | The same error, first at `src/io/clock.rs:15` |
| `fn get(c: &RefCell<S>) -> u64 { c.borrow().n }` | `error: 'core::cell::RefCell' is not supported` |
| A `fmt` of `Display` whose body is `f.write_str("..")` | `1 verified, 0 errors`: `vstd` declares `Formatter` and `write_str` (`vstd/std_specs/fmt.rs`) |
| A `fmt` with `write!(f, ..)`, and one with `f.debug_struct(..)` | `error: 'core::fmt::impl&%12::write_fmt' is not supported`; the same for `debug_struct`, `field` and `finish_non_exhaustive`. Each `fmt` of the crate uses one of the two, but that of `Tree`, which borrows a `RefCell` |
| A trait with an associated type, and a generic function that calls it | `3 verified, 0 errors` |
| `struct Core<D: Dev>`, where `Dev` is outside `verus!` and has an `async fn` | `error: cannot use external trait 'Dev' as a bound without declaring the trait` |
| The same, plus an `external_trait_specification` that names only the sync members (`type Buf`, `alloc`) and leaves the `async fn` out. A method of `Core<D>` calls `self.dev.alloc(4)` | `2 verified, 0 errors` |

What follows (**Judgment**):

- `design.md:3426` and `:3497` say "Verus cannot read the trait `Device`".
  That is right for the trait as written. The last probe shows a way
  around it that needs no change of the shipped code: declare the sync
  half of `Device` to Verus in `src/io/device/proof.rs`. Then `Core<D>`
  could carry contracts. This must be tried on the real trait before
  anyone plans with it: `Buf: IoBuf`, the default method
  `alloc_for_read`, and `view` may each break it.
- `RefCell` is a hard stop. `Wal`, `Tree` and `Store` hold their state in
  one (`src/wal.rs:228`, `src/tree/tree.rs:55`, `src/kv.rs:434`). The way
  on is the one the tree already took: put every step that does not wait
  into a type with no `RefCell` (`core.rs`), and leave a thin layer that
  borrows and awaits.
- An `async fn` that is not in a trait can have a contract. But the async
  functions of this crate all call `Device` or hold a `RefCell`, so this
  opens little today.

### 3.3 Probes: the constructs in the functions that have no contract yet

| Construct | In | Result |
|---|---|---|
| `words.iter().flat_map(\|w\| w.to_le_bytes()).collect()` | `Bitmap::to_bytes` (`alloc.rs:217`) | Refused: `FlatMap is not supported`, and no contract for `flat_map` |
| `std::mem::take(&mut v)` | `take_changed` (`alloc.rs:107`) | Refused: `core::mem::take is not supported` (it would need an `assume_specification`) |
| An argument `impl Iterator<Item = (u64, u64)>` and a `for` over it | `runs_of` (`alloc.rs:259`) | Taken. Even an empty invariant fails: nothing is known of the iterator |
| `impl PartialEq` that compares two `Vec` with `==` | `Bitmap::eq` (`alloc.rs:36`) | Taken; `postcondition not satisfied`: the trait's own contract must be proved |
| `impl Iterator for Ops` | `batch.rs:179` | Taken; `postcondition not satisfied`, for the same reason |
| `BTreeMap<&[u8], Option<&[u8]>>`, `insert`, `len` | `delta::merge` (`delta.rs:130`) | `2 verified` |
| `Some(x).filter(\|&end\| end <= psz)` | `delta::room` (`delta.rs:168`) | Refused: `Option::filter is not supported` |
| `units.iter().find(\|u\| ..).map_or(head, \|u\| u.at)` | `position_after` (`wal.rs:628`) | Refused: `Option::map_or is not supported` |
| `units.front().is_some_and(..)`, `pop_front()` | `release` (`wal.rs:634`) | Refused: `VecDeque::front` and `Option::is_some_and` are not supported |
| `r.unwrap_or_else(\|i\| i)`, and `k < p` on byte slices | `split_point` (`page.rs:708`, `:720`) | `2 verified` |
| `impl Hasher`, with `bytes.chunks(8)` and `wrapping_mul` | `addr.rs:14-31` | `4 verified` |

"Refused" for a `std` function means one of two things: a small rewrite
in plain Rust, or one more line in a `trusted.rs`. The first is better
where the rewrite reads as well, because the trusted list stays short.

## 4. Question 2: the gaps

### 4.1 Where a proved function meets an unproved one

| Gap | Evidence | Close it with |
|---|---|---|
| `core.rs` calls the page functions from about 130 functions, and none has a contract. So "the page is valid", "`i < nslots(p)`", "`i` is the place of the key" are read from the code at each call | `design.md:3924-3944`, `4166-4180`, `4251-4266`, `4329-4338` | Verus, after the spike of 3.2 |
| The order of the tree across pages (the keys of a child lie between its separators) is in no proof. `merge` depends on it, and a damaged interior page can break it | `design.md:4174` (issue #112), `4189` | Verus, in `core.rs`. Long term |
| `state_ok` of the log is trusted, and `placed` and `sizes_with` are a model of `next_unit` and `append` written by hand | `design.md:3624-3625` | Verus, after the rewrite of candidate 5 |
| A slice of 4 GiB or more has its length cut in a batch. "**No code checks it**" for `apply_unlogged` and the batch of the checkpoint hook | `design.md:3879` | Plain Rust first: a check. Then the contract can drop its `requires` |
| A device must give back a buffer of the length asked. Many contracts lean on it | `design.md:3660`, `3822`, `3868`, `3930` | Plain Rust: one check where a buffer comes back from the device. `Core` has one after a read (`design.md:3930`); `read_unit` of the log relies on the device (`design.md:3660`) |
| `take_changed` gives `Changes` that hold `changes_inv`: an assumption | `src/tree/alloc/proof.rs:10-12` | Verus (candidate 1) |
| `init` has no contract, so "a new page is whole" is the root of every chain of reasons, and it is unproved | `design.md:4097`, `4268`, `4340` | Verus (candidate 3) |
| `check_unit` walks the records of a unit, on bytes from the device, with no contract. The record lengths that `encode` writes have no round trip | `src/wal.rs:433-455`; `design.md:3849-3851` | Verus. It names no device, only `self.shape` and `self.id`: a move to `Shape` makes it readable |

### 4.2 Contracts that say less than the tests check

| Function | The contract does not say | A test checks it? |
|---|---|---|
| `Geometry::check`, `Config::check`, `validate` | Which error comes back | Yes: `design.md:3424`, `3484` |
| `Layout::of` | That a configuration that fits is accepted; that no block is left unused | The exact places on one device: `design.md:3507-3509` |
| `delta::entries` | That a good page is accepted, that every entry comes back, that the fields come from the right offsets, that a page with another name is refused | `design.md:3805-3808` says not proved; the model tests reload delta pages |
| `delta::apply` | That it gives `Ok` for whole changes that fit | `design.md:4432-4435` |
| `validate` | That every valid page is accepted; magic, version, checksum, address | `design.md:3909-3912` |
| `best_prefix` | That the prefix is the longest. So `insert_leaf` may give `false` where a split was not needed | `design.md:4130`, `4190-4192` |
| `Bitmap::from_bytes` | Which pages it finds in use; that it takes the bytes of every map | `src/tree/alloc/proof.rs:10` |
| `Batch::clear`, `Ops::next` | Anything | `design.md:3571`, `3850` |
| `remove`, `split` | An interior page left without an entry is only "whole", not valid. That the tree never keeps such a page is the caller's job | `design.md:4221-4223`, `4288`, `4341` |

A contract that does not say "a good input is accepted" lets a function
that always refuses pass. For a decoder this is the second half of the
proof, and the tests carry it alone today.

### 4.3 Rules of the plan that are in no proof and no model

| Rule | Where it is stated | Where it is checked today | Gap |
|---|---|---|---|
| No change spans an `.await` | `CLAUDE.md`; `docs/plan.md:202-232` | By the shape of the code: `core.rs` has no `async fn`. The model takes it as given: "That a batch is applied and appended in one step ... The model takes it from `Store::commit_with`" (`design.md:3786`). The test `a_batch_is_seen_whole_or_not_at_all` (`src/tree/tree.rs:3520`) | No tool checks it. A cheap, strong check is a lint: clippy has `await_holding_refcell_ref`. See section 7 for whether it is on |
| Visible before durable | `CLAUDE.md` | `VisibleBeforeDurable` in the model (`Kv.tla:247-249`), and the traces | Only up to the size of the model, and for the traced runs |
| Apply order = LSN order = WAL order = replay order | `CLAUDE.md` | `Order` and `Recovery` (`Kv.tla:259-265`) | The model's replay "compares the LSN only" and "takes more units than the code does" (`Kv.tla:20`). The checksum chain is in no model |
| A checkpoint never writes over a page of the latest checkpoint | The model takes it from `tree`: `Kv.tla:15-16` | Crash test `src/tree/tree.rs:3665`; model tests | No model, no proof. The bitmap proof says `alloc` gives a free page; nothing says when a page may become free |
| The ring wraps correctly: pad units, a torn unit never becomes whole again | Comments at `src/wal.rs:596-616` | Tests `src/wal/tests.rs:244`, `:268` | In no model: "Units of more than one block" are left out (`Kv.tla:17-19`, `design.md:3788`). The trace recorder panics at a pad (`src/kv/tests/tape.rs:179`) |
| Nothing read from the device may panic | `CLAUDE.md` | Verus, for `validate`, the decoders, `check_header`, `delta::apply` | Open for `check_unit` (`wal.rs:433`), and for all of `core.rs` on a page that is valid alone but wrong in its place (issue #112) |
| A failed write poisons the store | `CLAUDE.md` | Tests | "Errors, the poisoned store" are left out of the model (`Kv.tla:22-23`) |
| Changes without a log record (`apply_unlogged`, the hook) stay in step with their checkpoint | `src/kv.rs:645-649` | Test `src/kv/tests.rs:775` | Left out of the model (`Kv.tla:24`) |

### 4.4 TLA+: what is not modelled, and which tests have no trace check

Not modelled, from the model's own header (`Kv.tla:11-29`) and
`design.md:3782-3789`:

| Left out | Risk if wrong (**Judgment**) |
|---|---|
| Units of more than one block, pad units, the clear of a torn unit, the checksum chain | High. This is the subtle part of `wal`: three orderings are argued in comments (`src/wal.rs:596-616`) |
| Page contents, leaf deltas, the bitmap, which pages a checkpoint writes | High for "no page of the latest checkpoint is written over"; the rest is Verus's ground |
| Errors, a poisoned store, bad reads | Medium |
| `apply_unlogged`, the checkpoint hook | Medium |
| `Store::create`, a crash during `open` | Low: `open` writes nothing, says `Kv.tla:26` |
| That a call ever returns | Low for safety; a stuck commit is still a bug |
| More than 3 batches, a ring of 2, 2 checkpoints, 2 crashes | Unknown. TLC explores this size only (`Kv.cfg:3-6`) |

Tests without a trace check (**Checked**: the script takes only
`kv::tests::a_crash_`, `scripts/tla.sh:77`):

| Tests | Where |
|---|---|
| About 43 other tests of `kv`, among them restarts and power losses without `a_crash_` in the name | `src/kv/tests.rs:81`, `:94`, `:1130`, `:1147` |
| The two crash tests of `wal` | `src/wal/tests.rs:94`, `:170` |
| The crash test of `tree` | `src/tree/tree.rs:3665` |
| `tests/uring.rs` | A real device; `Taped` wraps `SimDevice` only (`src/kv/tests/tape.rs:14-16`) |

A trace also leaves things out (`KvTrace.tla:12-24`): the size of a unit,
a pad, a wrap, the sync in `open`, when the code calls `Wal::release`.
And the simulated crash "never loses a write that came back", so the
runs show only some of the crashes of the model (`KvTrace.tla:24`,
`design.md:3722-3723`).

### 4.5 Verus or TLA+?

| Kind of gap | Tool | Why |
|---|---|---|
| One function, any input: no panic, a round trip, an invariant of a data structure kept | Verus | It reads the code that ships, for every input. A model would be a second copy |
| The order of steps of several tasks, with a crash at any point | TLA+ | Verus cannot read the `RefCell` or the `Device` trait that this code holds (3.2), and proves one function at a time (`design.md:3668`) |
| A model's assumption about the code ("one step", "no page written over") | Both: Verus proves the step; a trace ties the run to the model | The seam between the two is where nothing checks today |
| The log ring: pad, wrap, torn unit | TLA+ for the orderings; Verus for the arithmetic (`state_ok`) | The arithmetic is half done (`design.md:3593-3627`); the orderings are in comments only |
| The checkpoint: which page is free when | TLA+ first | It is about two checkpoints, a crash and the allocator together. A small model can find a wrong order before a long proof starts |
| The tree as one map across pages | Verus, long term | It is a refinement proof over `core.rs`. TLA+ would only restate the tests |

## 5. Next steps, ranked

**Judgment** throughout. Cost: S is like one of the proofs of
2026-12-25 (a few functions, one commit and its docs). M is like
`rebuild` or the inserts. L is like all of `page.rs`.

| # | Step (one issue each) | Cost | What it buys |
|---|---|---|---|
| 1 | A gate for whole modules: a test that fails when a function of a listed file has no contract line. List `tree/meta.rs` | S | Question 1 gets its first answer, and "whole" cannot decay without a red test |
| 2 | `tree::alloc` whole. First the plain rewrites of `to_bytes`, `runs_of`, `take_changed` (own commit). Then: `to_bytes` / `from_bytes` round trip, `take_changed` gives `changes_inv`, `runs` then `toggle` gives the bitmap. Also the missing `design.md` section for the bitmap proof | M | The first whole module with a model. Removes one stated assumption. Covers the two ways a bitmap is read back |
| 3 | `wal`: move the ring bookkeeping of `append`, `next_unit`, `release`, `position_after`, `after`, `check_unit` into `State` and `Shape` (plain Rust, own commit). Then prove that they keep `state_ok`, and that `check_unit` cannot panic | M to L | `state_ok` is no longer trusted. `placed` and `sizes_with` can go: the proof is about the code, not a copy. `check_unit` is the last decoder of device bytes without a proof |
| 4 | A TLA+ model of the log ring (`src/wal/model/`): units of several blocks, a pad, a wrap, a torn unit and its clear, the checksum chain, release. Rules: replay from any slot's position gives the durable records in order; a torn unit never becomes whole. Traces from the crash tests of `wal` | M | The part of the design with the most argued orderings and no model. The script already runs every `src/*/model/*.cfg` (`scripts/tla.sh:31`) |
| 5 | `tree::batch` whole, with the check for lengths of 4 GiB | S | Closes the one row of `design.md` that says "No code checks it" |
| 6 | `tree::page` whole: `init`, `seal` then `validate`, `set_child`, `lsn`, `split_point`, `free_space_for` | M | "A page in memory is valid" starts from a proof, not from a sentence |
| 7 | Spike, no merge needed: an `external_trait_specification` for the sync half of `Device`, and a contract on one small function of `core.rs` (`check_entry`) | S | Says whether `core.rs` is reachable without a change to `Device`. Steps 9 and later depend on it |
| 8 | `tree::delta` whole: the writers, the round trip with `entries`, `merge` | M | The last decoder whose contract does not say "a good page is accepted" |
| 9 | If 7 works: contracts on the leaf path of `core.rs` (`put_in`, `del_in`), so that Verus checks the "asked of the caller" rows of sections 52 and 53 | L | Turns the largest block of prose reasons into checked ones |
| 10 | A TLA+ model of a checkpoint and the allocator: a page of the latest durable checkpoint is never written | M | Checks an assumption that the `Kv` model takes from `tree` |
| 11 | Trace more tests: every test of `kv` that uses `Taped`, and a run that wraps the ring (needs units of several blocks in the model, so after 4) | S to M | More runs tied to the model, for little code |
| 12 | Turn on, or confirm, the clippy lint `await_holding_refcell_ref` | S | A tool check for "no borrow across an `.await`" |

My top three: 2, 3, 4. Step 1 is small enough to go first.

## 6. Open questions for the project owner

1. Is the definition of "whole" in 2.1 the one you want? Rule 3 (a model
   and round trips) is what makes it cost more than a count of
   attributes.
2. For a `std` function without a `vstd` contract: rewrite the code, or
   add a line to `trusted.rs`? The table in 3.3 has six such cases.
3. May `wal.rs` be split so that the ring bookkeeping has no `RefCell`
   and no device (step 3)? It is the same split as `core.rs` and
   `tree.rs`, but it moves code that has been stable.
4. Is a second TLA+ model (step 4) welcome, or should `Kv.tla` grow?
   A model of its own stays small; the two then share nothing but a
   name for a position.
5. How far should `core.rs` go? Step 9 is large. The alternative is to
   stop at the pages and keep the model and damage tests for the tree.
6. Should the proofs say "a good input is accepted" for every decoder
   (4.2)? It is about as much work again as the "only good input" half.
7. TLC's size (3 batches, ring 2): is a larger run, on a schedule and
   not in every CI run, worth having?

## 7. What I could not verify

| Not verified | Why |
|---|---|
| Any output of TLC | `tla2tools.jar` is not on this machine, and the script installs nothing. The counts in `design.md:3686-3693` are the repository's own |
| That the `external_trait_specification` probe carries over to the real `Device` | The probe is a toy with two members. `IoBuf`, the default method and `view` were not in it |
| That an `async fn` with a contract works inside an `impl` block of a generic type that holds a `RefCell`-free state | Only free `async fn`s were probed |
| Whether clippy's `await_holding_refcell_ref` is on in this build | `cargo clippy --explain` says what it does, not its group. `Cargo.toml:33-34` turns on `clippy::all` at `warn`, and CI denies warnings. I believe the lint is in `all`, but did not confirm it from a source |
| The release notes of the pinned Verus release | I read the repository at the pinned commit, its guide sources and its tests, not a release-notes page. The guide's feature table is older than the release (2026-05-13) and wrong on `async`, so other rows may be stale too |
| The cost column of section 5 | An estimate from the pace of the three days in `git log`. Proofs near the solver's limit (`design.md:4450-4453`) can take much longer |
| The exact count "about 43 other tests of `kv`" | 46 lines in `src/kv/tests.rs` begin with `fn` or `async fn`; some are helpers |
