# Verus and TLA+, round two: what is proved now, and what to prove next

Research for issue #159, on commit `bd4a57b`, 2026-12-27 and 28. Nothing
in the code was changed for it.

While this was written, `main` moved to `261a6e4`. That merge only adds
the note of round one, [`verus-tla-proof-plan.md`](verus-tla-proof-plan.md).
No file under `src/` differs.

Issue #159 asks the two questions of issue #144 again:

1. Can one whole module be proved?
2. How can the modules that have proofs get more coverage?

Short answers:

| Question | Answer |
|---|---|
| 1 | Two modules are whole now: `tree::meta` and `tree::alloc`. The cheapest next one is the ring of the log: all 22 functions of `Shape`, `State` and the encoder have a contract, but they sit in `src/wal.rs` beside `Wal<D>`, so the gate cannot list them. A move to a file of its own makes it the third. Then `tree::batch`, `tree::page`, `tree::delta` |
| 2 | The two open bugs show where it is thin. #157 breaks a rule that the `Kv` model already has (`Release`), in a case that both models leave out: a root slot that is damaged after it was durable. #137 is about the order of keys across pages, which no proof and no model has. After these: `core.rs` still has no contract, but the spike shows that it can be reached |

How to read this file:

| Mark | Meaning |
|---|---|
| **Checked** | I read it in the file and line named, or ran it |
| **Probe** | I ran a small file of my own, or a changed copy of the repository, in a scratch folder. It shows what the tool takes. Nothing of it is in the repository |
| **Judgment** | My opinion. Sections 2.3, 3.6 and 4 are mostly this |

## Contents

- [1. The state now](#1-the-state-now)
- [2. Question 1: the next whole module](#2-question-1-the-next-whole-module)
- [3. Question 2: the gaps](#3-question-2-the-gaps)
- [4. Next steps, ranked](#4-next-steps-ranked)
- [5. Open questions for the project owner](#5-open-questions-for-the-project-owner)
- [6. What I could not verify](#6-what-i-could-not-verify)

## 1. The state now

### 1.1 The tools, and what they print

| Tool | Pinned | Where | Ran here? |
|---|---|---|---|
| Verus | `0.2026.12.20.7c69201`, Rust `1.100.1` | `scripts/verus.env:2-3` | Yes |
| `vstd` | `=0.0.0-2026-12-20-0236` | `Cargo.toml:47` | |
| TLA+ (TLC) | `1.7.4` | `scripts/tla.env:2` | Yes, with a jar in a scratch folder |

`scripts/verus.sh` printed (41 s, **Checked**):

```text
verification results:: 2408 verified, 0 errors     (vstd)
verification results:: 495 verified, 0 errors      (btree-kv; 415 in round one)
```

`scripts/tla.sh` still stops, as in round one:

```text
scripts/tla.sh: tla2tools.jar of TLA+ 1.7.4 is not at ~/.cache/tla2tools-1.7.4.jar
```

So I put the jar of the pinned release into a scratch folder, checked
that its SHA-256 is the one in `scripts/tla.env:3`, and ran the script
with `TLA_JAR` set. Nothing was put into `~/.cache`. It ended with exit
code 0 after 3 min 56 s (**Checked**):

| Run | Result |
|---|---|
| `Kv` | `59197 states generated, 18243 distinct states found`, depth 21, no error, 2 s |
| `Kv.mistakes` | 8 of 8 reported |
| `Wal` | `821362 states generated, 129118 distinct states found`, depth 29, no error, 8 s |
| `Wal.mistakes` | 9 of 9 reported |
| Traces of `kv` | 42, 58 and 173 traces of the three crash tests accepted; 9 changed traces refused |
| Traces of `wal` | 2, 59 and 64 traces of the three crash tests accepted; 12 changed traces refused |

These are the numbers that `docs/design.md:3765`, `:3768`, `:4555` and
`:4558` give.

### 1.2 Verus, module by module

A function counts as "with a contract" if its attribute line has
`verus_spec(...)`. I counted with a script over the `fn` lines of each
file, up to its test module. The numbers are **Checked**.

| Module | With a contract | Without | Proof file (lines) | In the gate? |
|---|---|---|---|---|
| `io/crc.rs` | 1 of 1 | | `io/trusted.rs` (47) | No |
| `io/device.rs` | 2: `Geometry::check:43`, `check_region:57` | The traits `IoBuf:8`, `Device:111`, and the forwarding impls `:175-176` | `io/device/proof.rs` (89) | No |
| `io/slice.rs`, `clock.rs`, `event.rs`, `file.rs`, `sim.rs` | 0 | 7, 4, 3, 11, 36 | | No |
| `wal.rs`, the ring: `Shape`, `State`, `encode`, the four number helpers | **22 of 22** (`:136-473`) | None | `wal/proof.rs` (1045), `wal/trusted.rs` (16) | No: same file as `Wal<D>` |
| `wal.rs`, `Wal<D>` | 0 | 8 async (`create:512` to `write_unit:714`); 11 sync that borrow the `RefCell` and call the ring (`with:494`, `check_room:627`, `append:638`, `next_unit:700`, `position_after:734`, `release:739`, ...); 2 `fmt` | | No |
| `tree/meta.rs` | **12 of 12** | None | `tree/meta/proof.rs` (236) | **Yes** |
| `tree/alloc.rs` | **25 of 25** | `diff:187` is test code | `tree/alloc/proof.rs` (1718) | **Yes** |
| `tree/batch.rs` | 9 | 7: `default:56`, `new:63`, `clear:110`, `is_empty:114`, `into_bytes:125`, `ops:131` (marked `external`), `Ops::next:182` | `tree/batch/proof.rs` (442) | No |
| `tree/delta.rs` | 6 | 7: `push_put:38`, `push_del:47`, `merge:129`, `start:160`, `room:167`, `append:175`, `seal:193` | `tree/delta/proof.rs` (419) | No |
| `tree/page.rs` | 52 | 7: `ChildRef::write:116` (marked `external`), `init:180`, `lsn:210`, `set_child:325`, `free_space_for:498`, `split_point:705`, `seal:774` | `tree/page/proof.rs` (3574) | No |
| `tree/addr.rs` | 0 | 3 | | No |
| `tree/core.rs`, `core/scan.rs` | **0** | 129, 4 | | No |
| `tree/tree.rs` | 0 | 47 before its test module, 26 of them async; `RefCell` at `:55` | | No |
| `kv.rs` | 11 (`:213-387`) | 14 async, 19 sync (the `Store`) | `kv/proof.rs` (303) | No |
| `uring.rs` | 0 | 38 (`unsafe`, the kernel) | | No |

140 functions carry a contract (120 in round one). The gate is
`tests/proved.rs:21`: `WHOLE` lists `src/tree/alloc.rs` and
`src/tree/meta.rs`. It checks only that a contract line is there
(`tests/proved.rs:13`).

### 1.3 What is trusted

**Checked** with grep over `src/`: no `assume(...)`, no `admit()`, no
`external_body`.

| Trusted | Where |
|---|---|
| `crc32c_append`: same bytes, same checksum | `src/io/trusted.rs:18` |
| `<[T]>::fill`, `to_le_bytes` of `u16`, `u32`, `u64` | `src/io/trusted.rs:24`, `:30`, `:36`, `:42` |
| `<[T]>::to_vec`, `u64::div_ceil`, `u64::from_be_bytes` | `src/tree/trusted.rs:10`, `:17`, `:67` |
| `std` orders byte slices by the first byte that differs (an `axiom`) | `src/tree/trusted.rs:49` |
| `usize::div_ceil` | `src/wal/trusted.rs:9` |
| Two functions marked `external` | `Batch::ops` (`src/tree/batch.rs:130`), `ChildRef::write` (`src/tree/page.rs:115`) |
| A larger solver budget, and two lemmas with a solver of their own | `src/tree/page.rs:504`; `src/tree/page/proof.rs:1382`, `:2149` |
| Every "asked of the caller" table | `docs/design.md:3668-3677` (log), `:3735-3739` (unit check), `:3945-3962` (encoders), `:4722-4731` (bitmap), and those of sections 49 to 55 |
| A device gives back a buffer of the length asked | `docs/design.md:3675`, `:3738`, `:3949` |

The trusted files did not grow since round one. The new proofs were made
with plain rewrites, not with new trusted lines (`docs/design.md:4720`:
"Trusted: Nothing new").

### 1.4 TLA+

| | `Kv` | `Wal` (new) |
|---|---|---|
| File | `src/kv/model/Kv.tla` (275 lines) | `src/wal/model/Wal.tla` (267 lines) |
| Covers | The order of commit, checkpoint, crash and replay | The ring: units of several blocks, pad, torn unit and its clear, the checksum chain, release, a new log over an old one |
| Rules | `VisibleBeforeDurable:249`, `Order:261`, `Release:271`, `Recovery:267` | `Torn:264`, `Position:259`, `Replay:256` |
| Size | 3 batches, ring 2, 2 checkpoints, 2 crashes (`Kv.cfg:3-6`) | Ring 6, units up to 3, 4 records, 1 fill, 2 crashes, 2 logs (`Wal.cfg:3-8`) |
| Mistakes | 8 | 9 |
| Traced tests | `src/kv/tests.rs:175`, `:557`, `:775` | `src/wal/tests.rs:97`, `:188`, `:253` |
| Changed traces | 9 | 12 |

The script takes only tests whose name begins with `a_crash_`
(`scripts/tla.sh:84`). `tree` has no model: `ls src/*/model` gives `kv`
and `wal`.

### 1.5 What changed since round one, and whether the PRs say what the code shows

| PR | Claim | What the code shows (**Checked**) |
|---|---|---|
| #154 | A gate for whole modules | `tests/proved.rs`. It has a test of its own for what it takes as a function and a contract (`:47-98`). It says nothing about what a contract states |
| #152, #158 | `tree::alloc` whole | 25 of 25. The model, the round trip and the runs are there (`docs/design.md:4664-4699`). `take_changed` is no longer an assumption (`:4681`). Left: the callers, and four smaller things (`:4733-4741`) |
| #153, #156 | `state_ok` is no longer trusted | True for each step: `State::new`, `replayed`, `append`, `next_group`, `put_pad`, `put_unit`, `push`, `release` have contracts that keep it (`src/wal.rs:231-386`, `src/wal/proof.rs:337`). What is left is the glue: see below |
| #156 | `placed` and `sizes_with` are gone | True: `grep -c 'placed\|sizes_with'` gives 0 for `src/wal.rs` and `src/wal/proof.rs` |
| #156 | `check_unit` cannot panic | True: `src/wal.rs:199-225`, with one lemma line. Its contract says only what a returned unit is like (`src/wal/proof.rs:271-287`) |
| #155 | A model of the ring, with traces | True, and it ran here. It led to one fix in the code (`docs/design.md:4649-4651`) |

Three things the claims do not cover:

- **The glue in `Wal<D>` is still read from the code.** `Wal::next_unit`
  (`src/wal.rs:700-712`) calls `next_group`, `put_pad`, `put_unit` in
  order. Verus does not read it. The proof file has the same order once
  more, in `a_write_keeps_state_ok` (`src/wal/proof.rs:973-1000`). That
  is a far smaller copy than `placed` was: nine lines of calls, no
  arithmetic. But it is a copy, and nothing ties it to `next_unit`. The
  same holds for `an_append_keeps_state_ok` (`:956`) and
  `Wal::append` (`src/wal.rs:638-641`).
- **`state_ok` says less than "the ring is right".** It has the head,
  the sum `used`, the room, the groups and the LSNs of the groups
  (`src/wal/proof.rs:318-339`). It does not say that the units lie one
  behind the other, that their LSNs rise, or that the head is behind the
  last unit.
- **Two contracts are weak on purpose.** `position_after` gives "the head
  or the place of some unit" (`src/wal/proof.rs:635-637`). `release`
  gives "some units are gone from the front" (`:645-666`).
  `docs/design.md:3679-3681` says so.

What the `Wal` model leaves out (**Checked**: `Wal.tla:20-31`,
`docs/design.md:4653-4662`): sizes in bytes, the bytes of a record, two
units with the same checksum, header numbers that go past the unit or
the ring, bad reads, errors, callers that wait, a crash during
`Wal::create`, another log id, and that a call ever returns. It also
takes three things from the caller (`Wal.tla:15-18`). The first one is
the subject of section 3.5.

## 2. Question 1: the next whole module

### 2.1 What "whole" means today

The gate enforces rule 1 of round one's proposal only: each function has
a contract line (`docs/contributing.md:42-44`, `tests/proved.rs:13`).
`tree::alloc` also meets rule 3 (a model, and each encoder has a round
trip with its decoder). `tree::meta` meets it for its two formats
(`docs/design.md:3917-3918`).

So there are two bars. The table below gives both for each candidate.

### 2.2 The candidates, ranked again

**Checked**: the code and line numbers. **Probe**: the column "What
Verus says"; the probe bodies are in 2.4. **Judgment**: the order.

| # | Module | Left for the gate (rule 1) | Left for a model and round trips (rule 3) | What Verus says | Plain rewrite first |
|---|---|---|---|---|---|
| 1 | The ring of the log (`Shape`, `State`, `encode`, helpers; 22 functions) | Nothing but a move: the gate lists files, and `Wal<D>` is in the same file | `check_unit` accepts what `encode` wrote, and a unit it returns has the right checksum and is filled by its records (`docs/design.md:3719-3721`, `:3928-3930`). `position_after` gives the unit of the next record; `release` stops at its position (`:3679-3681`). An invariant that the units are a chain | All 22 pass today | Move them to `src/wal/ring.rs`. No other change |
| 2 | `tree/batch.rs` | 7 functions | `clear` keeps the payload and gives no operation (`docs/design.md:3930`). `Ops::next` gives what `next_op` gives. The length cut at 4 GiB is checked by code (`:3961`) | `clear`, `is_empty`, `into_bytes`, `ops` pass as they are (probe b1). `impl Iterator`: the whole impl must be marked, and `vstd`'s contract of `next` must be met (probe b2) | A check of the slice lengths in `put`, `del`, `del_range`, `with_payload` |
| 3 | `tree/page.rs` | 7 functions | `init` gives a valid empty page (`docs/design.md:4179`, `:4350`). `seal` then `validate` is `Ok`. `validate` accepts every valid page (`:3991`). `split_point` is at most `nslots` and leaves no empty half (`:4422`) | Not probed again. Round one: `unwrap_or_else` and `<` on slices pass | Maybe none |
| 4 | `tree/delta.rs` | 7 functions | `start`, `append`, `seal`, then `entries` gives the entries back (`docs/design.md:3884`). `merge` then `apply` equals `apply` of each list. `apply` is `Ok` for changes that fit (`:4514`) | `Option::filter` is refused (probe d1). `p[16..20].try_into().unwrap()` is refused: `TryFromSliceError is not supported` (probe d2). `for (k, v) in map` over a `BTreeMap` by value is refused; over `map.iter()` it is taken, and the `while let` then needs a `decreases` (probe d3) | `room`: an `if`. `append`: read the count with `u32_at`, as `entries` does (`src/tree/delta.rs:213`). `merge`: `last.iter()` |
| 5 | `tree/core.rs` | 129 functions | The tree as a map across pages | See 3.1: reachable, with four changes | See 3.1 |
| - | `Wal<D>`, `tree.rs`, `Store` | All | | `RefCell` is refused (round one, 3.2). Not probed again | Not in reach |

### 2.3 Which one first (Judgment)

The ring of the log, in two steps.

- **Step one is a move.** `Shape`, `State`, `Unit`, `Group`, `encode`
  and the four helpers go to `src/wal/ring.rs`; `wal.rs` keeps `Wal<D>`,
  the errors and `Position`. The gate then lists the file. It is the size
  of PR #153 (+124 -91).
- **Step two makes it whole in the strong sense.** The three "not
  proved" rows above. This is where the ring proof is thin, and it is
  next to #157: which units `release` gives up is what that bug is about.

`tree::batch` is the second. It is small, Verus takes four of its seven
functions as they are, and it closes the one row of `design.md` that
says "**No code checks it**" (`docs/design.md:3961`).

`tree::page` stays third, for the reason round one gave: the file is
near the limit of the solver (`src/tree/page/proof.rs:1382`).

### 2.4 The probes of this section

Each is one file given to `verus --edition 2024`. **Probe.**

b1, `Batch` as it ships, contracts through closed spec functions:
`4 verified, 0 errors`.

```rust
#[verus_verify] pub struct Batch { buf: Vec<u8>, ops_at: usize }
#[verus_verify] pub struct Ops<'a>(&'a [u8]);
verus! {
pub closed spec fn ok(b: &Batch) -> bool { b.ops_at <= b.buf@.len() }
pub closed spec fn bytes(b: &Batch) -> Seq<u8> { b.buf@ }
pub closed spec fn ops_at(b: &Batch) -> int { b.ops_at as int }
pub closed spec fn of(o: Ops<'_>) -> Seq<u8> { o.0@ }
}
impl Batch {
    #[verus_spec(requires ok(old(self)) ensures ok(final(self)),
        bytes(final(self)) == bytes(old(self)).subrange(0, ops_at(old(self))))]
    pub fn clear(&mut self) { self.buf.truncate(self.ops_at); }
    #[verus_spec(r => ensures r == (bytes(self).len() == ops_at(self)))]
    pub fn is_empty(&self) -> bool { self.buf.len() == self.ops_at }
    #[verus_spec(r => ensures r@ == bytes(&self))]
    pub fn into_bytes(self) -> Vec<u8> { self.buf }
    #[verus_spec(r => requires ok(self)
        ensures of(r) == bytes(self).subrange(ops_at(self), bytes(self).len() as int))]
    pub fn ops(&self) -> Ops<'_> { Ops(&self.buf[self.ops_at..]) }
}
```

So `ops` needs `ops_at <= buf.len()` from its caller. `Store::commit_with`
calls it (`src/kv.rs:627`). That is one more "asked of the caller" row,
or a type invariant of `Batch`; I did not probe a type invariant.

b2, `impl Iterator for Ops` with a bare `#[verus_spec]` on `next`:

```text
error: in order to verify any items of this trait impl, the entire impl must be verified
```

With `#[verus_verify]` on the impl: `postcondition not satisfied`, at
`vstd`'s contract of `Iterator::next` (`vstd/std_specs/iter.rs:75-93`).
That contract speaks of `obeys_prophetic_iter_laws()`, which the type
must define. A trait method cannot get a `requires` of its own, so
"the bytes were checked" cannot be asked there.

d1, `Some(used + 24 + len).filter(|&end| end <= psz)`:
`core::option::impl&%0::filter is not supported`. With an `if`:
verified.

d2, `u32::from_le_bytes(p[16..20].try_into().unwrap())`:
`core::array::TryFromSliceError is not supported`. With four indexed
bytes: verified.

d3, `delta::merge` as it ships: `alloc::collections::btree::map::IntoIter
is not supported`. With `last.iter()`: `loop must have a decreases
clause`, at the `while let`.

## 3. Question 2: the gaps

Most important first.

| # | Gap | Evidence | Tool | Section |
|---|---|---|---|---|
| 1 | A root slot that is damaged after it was durable. Both models leave it out; the code falls back to the older slot | #157 | TLA+ | 3.5 |
| 2 | The order of keys across pages, and what a step may do when a page is not in its place | #137, #112 | Verus on `core.rs`, far; tests until then | 3.5 |
| 3 | `core.rs` has no contract | 129 functions | Verus | 3.1 |
| 4 | The glue of `Wal<D>`; the weak contracts of the ring | 1.5 | Verus | 3.2 |
| 5 | Decoders that are not proved to accept good input | `check_unit`, `entries`, `validate`, `apply` | Verus | 3.2 |
| 6 | A checkpoint never writes over a page of the latest durable checkpoint | In no proof and no model | TLA+ | 3.3 |
| 7 | The seam between the two models | Two copies of `PositionAfter` and `Released` | TLA+ | 3.4 |
| 8 | Tests with no trace check | About 30 of `kv`, all of `tree` | TLA+ | 3.4 |

### 3.1 The spike: a contract on `Core<D>`

Round one's probe was a toy. This time I did it on a copy of the
repository (`git archive HEAD` into a scratch folder; no worktree, and
the working tree was not touched). **Probe.**

**Result: it works. `498 verified, 0 errors`**, with contracts on
`Core::check_entry` (`src/tree/core.rs:1128`), `Core::frame` (`:649`)
and `Core::buf` (`:657`). A wrong contract is refused: with
`psz / 4 - 31` for `psz / 4 - 32` in the contract of `check_entry`,
Verus says `postcondition not satisfied` and `495 verified, 1 errors`.
The copy still builds with plain `cargo build`.

It took four changes. Each row is what Verus said, in the order I met it.

| # | Verus said | What made it pass |
|---|---|---|
| 1 | `cannot use type Core which is ignored because it is either declared outside the verus! macro or it is marked as external`. With an `external_type_specification` for it: `private fields not supported for transparent datatypes` | One attribute on the struct itself: `#[cfg_attr(feature = "verify", vstd::prelude::verus_verify)]` at `src/tree/core.rs:212`. `Batch` has an attribute on its struct too (`src/tree/batch.rs:48`) |
| 2 | `trait Device not declared to Verus` | An `external_trait_specification` for `IoBuf` and for the sync members of `Device`, in `src/io/device/proof.rs`. The guide: "The specification trait is not required to include all members of the external trait" ([external_trait_specifications.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/external_trait_specifications.md)) |
| 3 | Verus **panicked**: `rustc_middle/src/ty/assoc.rs:42:25: name of non-Rpitit assoc item` | The two forwarding impls, `forward_device!(&D)` and `forward_device!(Rc<D>)` (`src/io/device.rs:175-176`), hidden from Verus with `#[cfg(not(verus_only))]`. See below |
| 4 | Verus **panicked**: `vir/src/traits.rs:2294:9: compute_dyn_compatibility: missing trait core::convert::AsRef` | An `external_trait_specification` for `AsRef` and `AsMut`. Their bound is `PointeeSized`, so `lib.rs` needs `#![cfg_attr(verus_only, feature(sized_hierarchy))]` beside the line it has at `src/lib.rs:29`. With `T: ?Sized` Verus says `external_trait_specification requires trait bounds to match exactly` |

After that, Verus asked for each type in a field of `Core`: `Frame`,
`Base`, `Chain`, `Dead`, `DeltaPage`, `Hop`, `Ckpt`, `AddrHasher`,
`core::hash::BuildHasherDefault`, and `core::cell::Cell` (in
`Frame::referenced`, `src/tree/core.rs:77`). I declared `Frame` with its
fields and the others as opaque (`external_body`), in a new
`src/tree/core/proof.rs`.

The declarations that matter:

```rust
// src/io/device/proof.rs
#[verifier::external_trait_specification]
pub trait ExAsRef<T: core::marker::PointeeSized>: core::marker::PointeeSized {
    type ExternalTraitSpecificationFor: AsRef<T>;
    fn as_ref(&self) -> &T;
}
// ExAsMut: the same, with as_mut
#[verifier::external_trait_specification]
pub trait ExIoBuf: AsRef<[u8]> + AsMut<[u8]> + 'static {
    type ExternalTraitSpecificationFor: super::IoBuf;
}
#[verifier::external_trait_specification]
pub trait ExDevice {
    type ExternalTraitSpecificationFor: super::Device;
    type Buf: super::IoBuf;
    fn geometry(&self) -> super::Geometry;
    fn alloc(&self, len: usize) -> Self::Buf;
    fn alloc_for_read(&self, len: usize) -> Self::Buf;
}
```

**The panic of row 3** is the one real obstacle. Small probes narrow it
down:

| Probe: a trait `Dev` with `async fn`s and an `external_trait_specification` of its sync half, plus | Result |
|---|---|
| no impl | `2 verified` (this was round one's probe) |
| `impl Dev for Mem` (a type of the crate) | `2 verified` |
| `impl<D: Dev> Dev for Wrap<D>`, the bodies await the inner device | `2 verified` |
| `impl<D: Dev> Dev for &D`, or `for Rc<D>`, with or without `?Sized` | The panic |
| the same impl marked `#[verifier::external]` | The panic |

The backtrace ends in `rust_verify::rust_to_vir_impl::collect_external_trait_impls`,
which calls `assoc_item.ident(tcx)`
([rust_to_vir_impl.rs:1063](https://github.com/verus-lang/verus/blob/7c69201/source/rust_verify/src/rust_to_vir_impl.rs#L1063)).
An `async fn` in a trait gives the impl a hidden item with no name. The
file is the same on Verus `main` of 2026-12-27 (`fb52791`; `cmp` of the
two files), so a newer release does not fix it yet.

There are three ways around it (**Judgment**):

| Way | Cost | Against it |
|---|---|---|
| `#[cfg(not(verus_only))]` on the two lines | Two lines. Verus then checks a crate without these two impls; the library does not use them (the run passed) | `CLAUDE.md` says "Never use `cfg` to give Verus another executable body". This gives Verus no other body, but it does give it another crate. The owner should say if that is inside the rule |
| A sync trait of its own for what `Core` needs (`alloc`, `geometry`), with one blanket impl for every `Device`; `Core` is generic over that | A plain-Rust commit that changes `Core<D>` and `tree.rs`. A toy of it passes: `2 verified` (probe below) | It moves a type parameter for the prover's sake. It must also read well as plain Rust |
| Wait for a fix in Verus | None here | Unknown time. Needs a bug report upstream |

The toy of the second way:

```rust
pub trait Bufs { type Buf; fn alloc_buf(&self, len: usize) -> Self::Buf; }
impl<D: Dev> Bufs for D { type Buf = D::Buf; fn alloc_buf(&self, len: usize) -> Self::Buf { self.alloc(len) } }
pub struct Core<A: Bufs> { pub dev: A, pub psz: usize }
// `Dev` keeps its `impl<D: Dev + ?Sized> Dev for &D` and is never declared to Verus
```

**How far is the leaf path from here?** I put a bare `verus_spec` on
`resident`, `is_in_use`, `is_named` and `no_tree_page`
(`src/tree/core.rs:751-836`) to see what is refused:

| Verus said | Where |
|---|---|
| `cannot use type Stop`, `Want` | They need a declaration, as the others |
| `core::cell::impl&%9::set is not supported` | `self.frame(f).referenced.set(true)` (`:760`). `evict_one` uses `replace` (`:921`) |
| `Option::is_none_or is not supported`, `Option::is_some_and is not supported` | `:787`, `:831` |
| `field expression for an opaque datatype` | Each type I had made opaque needs its fields once a function reads them |

None of these is a wall. Each is a plain rewrite or a trusted line. But
there are many, and `core.rs` has 129 functions. What the spike does not
show: the `HashMap` with its own hasher (`AddrMap`,
`src/tree/addr.rs:32`), for which `vstd` knows little unless
`builds_valid_hashers` is assumed (round one, 3.1), and `format!` in the
error paths.

### 3.2 Contracts that say less than the tests check

**Checked** against `docs/design.md` at the lines named.

| Function | The contract does not say | A test checks it? |
|---|---|---|
| `Shape::check_unit` | That every whole unit is accepted; that a returned unit has the right checksum and is filled by its records. `Wal::open` relies on the last when it cuts the records out (`src/wal.rs:558-563`) | `docs/design.md:3719-3721`; `records_that_do_not_fill_their_unit_are_not_a_unit` (`src/wal/tests.rs:757`) |
| `State::position_after`, `release` | Which unit | `docs/design.md:3679-3681`; `a_release_stops_at_its_position` (`src/wal/tests.rs:745`), added by PR #156 because "no test failed when `release` dropped every unit" |
| `wal::encode` | The records: their length fields and bytes | `docs/design.md:3928` |
| `delta::entries` | That a good page is accepted, that every entry comes back | `docs/design.md:3884` |
| `delta::apply` | That it is `Ok` for whole changes that fit | `docs/design.md:4514` |
| `page::validate` | That every valid page is accepted; which error | `docs/design.md:3991` |
| `page::init`, `split_point` | Anything | `docs/design.md:4179`, `:4350`, `:4422` |
| `Batch::clear`, `Ops::next` | Anything | `docs/design.md:3576`, `:3930` |
| `Geometry::check`, `Config::check`, `Layout::of` | Which error; that a configuration that fits is accepted | `docs/design.md:3430`, `:3489`, `:3511` |
| The bitmap | That the callers keep what it asks; that a reopen may toggle the lists in any order | `docs/design.md:4733-4741` |

One row is gone since round one: `Bitmap::from_bytes` now "takes exactly
the bytes of a map of that many pages" (`docs/design.md:4680`).

The pattern is the one round one named. A decoder is proved to take
only good input, not every good input. A function that always refuses
would pass. For `check_unit` this matters most: it is the only decoder
on the path of every commit after a crash, and its second half is in no
proof.

All of these are for Verus: one function, every input.

### 3.3 Rules of the plan that no proof and no model covers

| Rule | Checked today by | Gap | Tool |
|---|---|---|---|
| No change spans an `.await` | The shape of the code: `core.rs` has no `async fn`. **New, a probe:** clippy's `await_holding_refcell_ref` is on. A toy crate with `[lints.clippy] all = "warn"`, as `Cargo.toml:33-34` has, gets `this RefCell reference is held across an await point`, "implied by `-W clippy::all`"; CI denies warnings (`.github/workflows/ci.yml:16-17`), and `src/` has no `allow` for it | The lint sees a borrow, not a change. Two steps that must be one, with an `.await` put between them and the borrow dropped, pass it. Example: `apply_if` then `wal.append` (`src/kv.rs:625-643`), which the `Kv` model takes as one step (`Kv.tla:92`, `docs/design.md:3865`). The state in `Cell`s (`Wal::torn`, `Store::checkpointed`) is outside the lint too | TLA+ traces show it for the traced runs. No tool proves it |
| Visible before durable | `VisibleBeforeDurable` (`Kv.tla:249`) and the traces | Only at the size of the model | TLA+: done, as far as a model goes |
| Apply order = LSN order = WAL order = replay order | `Order`, `Recovery` (`Kv.tla:261`, `:267`); `Replay` of `Wal` (`Wal.tla:256`) with the chain | `Kv` replays by LSN only (`Kv.tla:20`); `Wal` has the chain but no batches. Nothing joins the two: see 3.4 | TLA+ |
| Nothing read from the device may panic | Verus, for `validate`, the decoders, `check_header`, `check_unit` (new), `delta::apply` | `core.rs` on a page that is valid alone but wrong in its place (#112, #137); `Wal::open` cuts records with `u32_at` on a buffer that `check_unit` passed, but that the records fill the unit is not in the contract (3.2); `tree.rs` and `Store::open` | Verus |
| A checkpoint never writes over a page of the latest durable checkpoint | The crash test `src/tree/tree.rs:3665`; the model tests | `Kv` takes it from `tree` (`Kv.tla:14-16`). The bitmap proof says `alloc` gives a free page; nothing says when a page may become free (`retired`, `src/tree/core.rs:229-231`) | TLA+ first, as round one said |
| A failed write poisons the store | Tests | Errors are in neither model (`Kv.tla:23-24`, `Wal.tla:28`) | TLA+, low value |
| Changes without a log record stay in step with their checkpoint | The traced test `src/kv/tests.rs:775` | Left out of the model (`Kv.tla:25`) | TLA+ |

A side result of the probe in 3.5 belongs to the fifth row. In the
`Kv` model with a damaged slot, TLC also finds this run: slot 1 is
durable, slot 1 is damaged, the next checkpoint writes its pages, crash.
The store that was running did not know of the damage, so it wrote over
pages that only the older slot names. In the model `open` then sees that
the pages are not those of the slot (`Kv.tla:216`). So the fall back to
the older slot is safe only as far as the checksums of the pages catch
it. That is a property of `tree`, and no model has it.

### 3.4 TLA+: what the two models leave out, and where they meet

Left out of both (**Checked**: `Kv.tla:11-29`, `Wal.tla:20-31`):

| Left out | Risk if wrong (**Judgment**) |
|---|---|
| Bad reads: a block that was durable and no longer reads as written | **High. #157 is this** |
| Page contents, leaf deltas, the bitmap, which pages a checkpoint writes | High for the rule of 3.3; the rest is for Verus |
| `apply_unlogged`, the checkpoint hook | Medium |
| Errors, a poisoned store | Medium |
| A crash during `Store::create` or `Wal::create` | Low |
| That a call ever returns | Low for safety |
| A larger size | Unknown. Both models end in seconds (1.1), so there is room to grow |

Where the two models meet:

| Seam | `Kv` | `Wal` | Do they agree? |
|---|---|---|---|
| `position_after`, `release` | `PositionAfter` (`Kv.tla:131`), `Released` (`:137`) | The same text (`Wal.tla:169`, `:174`) | Yes today. They are two copies; nothing fails if one changes |
| Where a log may be opened from | The rule `Release` (`Kv.tla:271-274`): whatever slot a crash leaves, the ring holds its start | An assumption: the caller opens only from a position it holds (`Wal.tla:16`, `:213`) | They agree, and `Kv` proves what `Wal` assumes. But only for a slot that a **crash** leaves. The code also takes the older slot when the newer one is **damaged** (`src/tree/tree.rs:173-181`, test `:3715`). Then the assumption of `Wal` is broken, and no rule of `Kv` says so |
| A unit | One block, all waiting records, LSN only | Several blocks, the chain, pads | By design (`Kv.tla:17-21`). No refinement between them is checked |
| The sync before an open after a dead process | The step `Die`, and a mistake for it | An assumption (`Wal.tla:18`) | Yes |
| A new log over an old one | Left out (`Kv.tla:26`) | The step `Create` | `Kv` has nothing to say |

Tests with no trace check (**Checked**: the script takes only
`a_crash_`, `scripts/tla.sh:84-86`):

| Tests | Where |
|---|---|
| 32 of the 35 tests of `kv`, among them a restart, two power losses and the open with a damaged slot | `src/kv/tests.rs:81`, `:883`, `:1174`, `:1191` |
| 24 of the 27 tests of `wal`, among them the pad at the place of a torn unit, the release during a clear, the wrap | `src/wal/tests.rs:292`, `:316`, `:346` |
| All of `tree` | `src/tree/tree.rs:3665` is its crash test; there is no model |
| `tests/uring.rs` | A real device |

A trace of `kv` still cannot hold a pad or a wrap: the recorder panics
at a pad (`src/kv/tests/tape.rs:179`, `KvTrace.tla:13-14`). The traces
of `wal` have them, but with one caller that does one thing at a time
(`WalTrace.tla:21`).

### 3.5 What the two open bugs say

**#157: `open` loses durable commits when the newest root slot is
damaged and the log has wrapped.**

| Question | Answer |
|---|---|
| Would Verus have caught it? | No. It is an order of steps over two layers and a fault, not one function |
| Would a model have caught it? | **Yes, with one more step. Probe below** |
| What is missing | A fault step in `Kv`: a root slot that was durable no longer reads. And a rule for what `open` may do then |

The probe: a copy of `Kv.tla` in a scratch folder with this step, and
`Kv.cfg` as it is.

```tla
Damage ==
    /\ \E a \in 0 .. 1 :
        /\ dev.slot[a].ok /\ dev.slot[1 - a].ok /\ safe.slot = dev.slot /\ pc = "idle"
        /\ dev' = [dev EXCEPT !.slot[a] = NoSlot]
        /\ safe' = [safe EXCEPT !.slot[a] = NoSlot]
    /\ UNCHANGED <<mem, wal, ckpt, made, returned, ckpts, crashes>>
```

TLC reports, after 10 states:

```text
Error: Invariant Release is violated.
Initial, Apply, StartUnit, FinishUnit, Freeze, WritePages, SyncPages, WriteSlot, SyncSlot, Damage
```

That is the bug as the issue tells it: one commit, one checkpoint that
releases the log up to its position, then the slot of that checkpoint is
damaged. The rule that breaks is one the model already has. It was never
broken because the model has no step that takes a durable slot away.

So the model was right and its fault model was too narrow. The same
holds for `Wal`: its first assumption about the caller (`Wal.tla:16`) is
the thing #157 breaks, and the second effect in the issue (a pad written
again byte for byte, and a replay that follows it into old units) is
what happens to `Wal` when that assumption fails. `Wal` cannot show it:
"no two records are the same" there (`Wal.tla:22`).

With `Release` taken out of the rules, TLC reports `Recovery` for the
run of 3.3. In that run `open` fails loudly, which is fine. So a model
with `Damage` needs a weaker rule: after damage, `open` refuses or keeps
every commit that returned. That rule is the specification of the fix
of #157.

**#137: a range delete hides two entries that have changed places.**

| Question | Answer |
|---|---|
| Would the proofs of today have caught it? | No. `page.rs` is proved one page at a time. The bug is in `Core::del_range_in` and `Core::finish` (`src/tree/core.rs:1366`, `:1702`), which have no contract, and it is about two pages and their parent |
| What property is missing | "The keys of a child lie in the range its parent gives it." And for a damaged tree: a step may not make the range of an entry larger unless the page of that entry was checked against its old range. Then `Corrupt` can never turn into `None` |
| Which tool | Verus, on `core.rs`: a contract on `unlink` (`:1822`) that asks for that check would fail at each caller that does not make it. It is the first real use of step 5 of section 4. It is far |
| Could TLA+ do it? | A small model could: three leaves, `get`, `del_range`, and a step that swaps two entries; the rule "a `get` is the value of the model, or `Corrupt`". But the model would have to hold the very detail that is wrong (whose range grows when an entry goes), so it would be written by whoever already knows the bug. **Judgment:** not worth a model. The random test with swapped entries that the issue's comment describes found it and measures the fix |
| What the comment on the issue adds | The fix can make a replay refuse a batch that was accepted, in a damaged tree. That is "apply order = replay order" under damage: again a rule that holds in the models only because they have no damage |

**What both say (Judgment).** The coverage is thin where the device
breaks its word. Verus proves that no bytes make one function panic.
The models prove the order of steps on a device that loses only what was
not synced. Between them is the case "a block that was good is bad now,
and the code goes on": the fall back to the older slot, a parent with
swapped entries. `CLAUDE.md` has a rule for it ("a bad page returns
`Corrupt` for that operation"), and nothing checks that rule past one
function.

### 3.6 Verus or TLA+? (Judgment)

| Kind of gap | Tool | Why |
|---|---|---|
| A fault step: a durable block goes bad (#157) | TLA+ | The model has the rule already. One step and one weaker rule are a day, not a proof |
| Which unit `release` and `position_after` pick; that the units are a chain | Verus | One function each, on a state that Verus already reads |
| `check_unit` accepts what `encode` wrote | Verus | A round trip, like those of section 48 of `design.md` |
| The order of keys across pages (#137) | Verus on `core.rs` | A model would be a second copy of the routing code |
| When a page may become free | TLA+ | Two checkpoints, a crash and the allocator. A wrong order shows in a small model |
| The glue in `Wal<D>`, `tree.rs`, `Store` | Traces | `RefCell` is refused. The traces tie the real order to the model for the runs they have. More traced runs is the cheap way on |

## 4. Next steps, ranked

**Judgment** throughout. The cost is measured against the PRs of round
one (**Checked** with `gh pr view`):

| Size | Like | Lines, commits |
|---|---|---|
| S | #152 (plain loops), #153 (the move in `wal`), #154 (the gate) | +11 to +151, 1 or 2 commits |
| M | #155 (the ring model), #156 (the ring proof), #158 (`alloc` whole) | +933 to +1057, 7 to 10 commits |
| L | All of `page.rs` in round one | Several M |

All six PRs of round one were opened and merged on one day.

| # | Step (one issue each) | Cost | Blocked by | What it buys |
|---|---|---|---|---|
| 1 | `Kv` model: a step for a root slot that is damaged after it was durable; the rule "`open` refuses, or keeps every commit that returned"; a mistake line; the test of #157 traced | S to M | The owner's answer to question N1. It can land with the fix of #157 or just before it, as its failing specification | The bug class of #157 is in a model. `Release` then covers what `Wal` assumes of its caller |
| 2 | Move the ring to `src/wal/ring.rs` and list it in the gate | S | Question N5 | The third whole module, by the gate's rule. The 22 contracts cannot decay |
| 3 | The ring, strong: an invariant that the units are a chain (each starts where the one before ends, LSNs rise, the head is behind the last); `position_after` gives the first unit with a later LSN; `release` stops at its position; `check_unit` accepts what `encode` wrote, and a returned unit is filled by its records | M | 2 | The two "not proved" notes of `design.md:3679` and `:3719` go. `Wal::open` no longer relies on a test when it cuts records out of device bytes |
| 4 | `tree::batch` whole. First a plain commit: the slice lengths are checked. Then `clear`, `is_empty`, `into_bytes`, `ops`, `new`, `default`, `Ops::next` | S to M | Question N4 | The fourth whole module. The row "No code checks it" goes |
| 5 | `core.rs`, the way in: the declarations of 3.1, and contracts on `check_entry`, `frame`, `buf`, `thin`, `block_of` | S | Question N2 | Verus reads `Core<D>`. Every later step on `core.rs` starts here |
| 6 | `tree::page` whole: `init` gives a valid page, `seal` then `validate`, `set_child` with `ChildRef::write`, `lsn`, `free_space_for`, `split_point` in bounds | M | None | "A page in memory is valid" starts from a proof |
| 7 | A TLA+ model of a checkpoint and the allocator in `src/tree/model/`: retired pages, two slots, a crash; the rule "no page that a readable slot names is written". With the `Damage` step of 1 | M | 1, for the fault step | Checks what `Kv` takes from `tree`. `tree` gets its first model, and the script already runs every `src/*/model/*.cfg` |
| 8 | `tree::delta` whole: the writers, the round trip with `entries`, `merge` | M | None | The last format whose writer has no contract |
| 9 | More traces: let the script take every test that records, not only `a_crash_` names; trace the tests at `src/kv/tests.rs:81`, `:883`, `:1174`, `:1191` and `src/wal/tests.rs:292`, `:316`, `:346` | S | None | More real runs tied to the models, for little code. It is the only check on the glue of `Wal<D>` and `Store` |
| 10 | One module for `PositionAfter` and `Released`, used by both models | S | None | The two copies cannot drift |
| 11 | `core.rs`, the leaf path: `resident`, `find_leaf`, `put_in`, `del_in`, with a spec of "this page lies in the range its parent gives" | L | 5, 6 | The "asked of the caller" rows of `page.rs` are checked. The property of #137 has a place to live |
| 12 | A larger TLC run on a schedule | S | Question 7 of round one | Unknown; both models end in seconds today |

My top three: **1, then 2 with 3, then 5.** Step 1 is the one with a
known bug behind it. Steps 2 and 3 answer question 1 of the issue with
the least new code. Step 5 is small and decides how far question 2 can
go.

Round one's step 12 (the clippy lint) is done without a change: it is on
(3.3).

## 5. Open questions for the project owner

### 5.1 The seven questions of round one

| # | Question | State |
|---|---|---|
| 1 | Is the definition of "whole" the one you want? | **Half answered.** The gate has rule 1 only (`docs/contributing.md:42-44`). `alloc` was done to rule 3 as well. Still open: must a module meet rule 3 before it is listed? Step 2 lists the ring by rule 1; step 3 brings rule 3 |
| 2 | A `std` function without a `vstd` contract: rewrite, or a trusted line? | **Answered by what was merged: rewrite.** #152 and the plain-loop commit of #156 (`e4d1aba`) rewrote; no trusted file grew (1.3) |
| 3 | May `wal.rs` be split? | **Answered: yes**, inside the file (#153). New form of it: N5 |
| 4 | A second TLA+ model, or should `Kv.tla` grow? | **Answered: a model of its own** (#155). It leaves a seam (3.4) |
| 5 | How far should `core.rs` go? | **Open**, now with data: it is reachable (3.1), and #137 is a bug that only a proof there would catch |
| 6 | Should every decoder be proved to accept good input? | **Open.** Done for `Bitmap::from_bytes`. Not for `check_unit`, `entries`, `validate`, `apply` (3.2) |
| 7 | A larger TLC run on a schedule? | **Open.** New fact: the whole script takes 4 minutes here, the two models 2 s and 8 s |

### 5.2 New questions

| # | Question | Why it matters |
|---|---|---|
| N1 | Should the models have damage (a durable block that goes bad)? And what must `open` do with a damaged newest slot: refuse, or fall back only if the log from the older slot is whole? | It is the specification of the fix of #157, and of step 1. It also decides if the fall back to the older slot stays a feature of `tree` (`src/tree/tree.rs:3715`) |
| N2 | For `core.rs`, which way around the panic of Verus: two `#[cfg(not(verus_only))]` lines on the forwarding impls, a sync trait for what `Core` needs, or wait for Verus? Is the first inside the rule "never use `cfg` to give Verus another executable body"? | Step 5 and all of step 11 |
| N3 | May a bug be reported to the Verus project for that panic, with the small file of 3.1? | It is a post outside this repository, so I did not make it |
| N4 | A slice of 4 GiB or more in `put`, `del`, `del_range`, `with_payload`: a panic, an error, or a length field that cannot be cut? | It is a change a caller sees. Step 4 needs it |
| N5 | May the ring move to a file of its own, `src/wal/ring.rs`, so that the gate can list it? | Step 2. It moves code that PR #153 moved a day ago |
| N6 | Are an attribute on `struct Core` and a second nightly feature behind `verus_only` in `lib.rs` (`sized_hierarchy`) acceptable? | Both were needed in the spike. `CLAUDE.md` allows one attribute line on a function; a struct is not named there |
| N7 | `Frame::referenced` is a `Cell<bool>`, and Verus has no contract for `Cell`. A trusted line for `Cell::set` and `replace`, or the bit kept elsewhere? | Every read path of `core.rs` calls `resident`, which sets it (`src/tree/core.rs:760`) |
| N8 | Should `tree` get a TLA+ model at all (step 7)? | It would be the third model, and the first one that needs pages and a bitmap |

## 6. What I could not verify

| Not verified | Why |
|---|---|
| That `scripts/tla.sh` passes with a jar at `~/.cache` | The jar is still not there. I ran the script with `TLA_JAR` set to a copy of the pinned release whose SHA-256 matches `scripts/tla.env:3`. The script itself was not changed |
| That the spike holds for more of `core.rs` | Three functions verified. `AddrMap` (a `HashMap` with its own hasher), `format!` in error paths, `Arc`, `Cow` and the closures of `core.rs` were not reached. The list in 3.1 is what four more functions asked for, not the whole cost |
| That hiding the two forwarding impls from Verus changes nothing it proves | The run passed with 498, so the library does not need them under Verus. I did not check each of the 495 older results one by one against a run without the change; the count rose by exactly the three new functions |
| That the sync-trait way works on the real `Core` | Only a toy (3.1) |
| A type invariant for `Batch`, and `debug_assert!` under Verus | Not probed. Probe b2 stopped at the contract of `Iterator::next` |
| The probes of round one for `page.rs` | Not run again; I reused its two rows and say so in 2.2 |
| That Verus has no fix for the panic in an open pull request | I compared one file at the pinned commit and on `main` of 2026-12-27. I did not search the issues of the Verus project |
| The exact rule for step 1 | The probe shows that `Release` breaks. The weaker rule ("`open` refuses or keeps every commit") is stated, not written in TLA+ or run |
| That #137 cannot be found by a small model at lower cost than I judge | I wrote no such model. The row in 3.5 is an opinion |
| The cost column of section 4 | From the six PRs of one day. The ring proof and `alloc` were M with a model at hand; `core.rs` has none |
| The test counts in 3.4 | From `grep -c '#\[test\]'`: 35 in `src/kv/tests.rs`, 27 in `src/wal/tests.rs` |
| What issue #157 and #137 say beyond their text | I read the issues and the one comment on #137. I did not run their tests |
