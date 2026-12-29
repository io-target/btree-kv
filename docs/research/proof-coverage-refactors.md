# Refactors that raise Verus coverage

Research on commit `5744110`, 2026-12-29. Nothing in the code was changed
for it.

The question: which changes of the code would let Verus prove more, under
four rules that must hold.

| # | Rule | Source |
|---|---|---|
| 1 | No loss of speed: no new copy, allocation or pointer hop on a hot path | `CLAUDE.md` ("Zero-copy budget"), `tests/budget.rs:1-4` |
| 2 | The code reads well for someone who does not know Verus | `CLAUDE.md` ("Keep the source clean") |
| 3 | The layers stay as they are; `tree` does not know `wal` | `CLAUDE.md` ("Architecture"), `tests/layers.rs` |
| 4 | The Verus rules: no `verus!` in shipped files, one attribute line, the body that ships is the body proved, a rewrite is a plain commit of its own | `CLAUDE.md` ("Verus proofs") |

Short answer:

| # | Refactor | Gain | Size, risk |
|---|---|---|---|
| 1 | `Tree::open`: the checks of device bytes move out of the `async fn` into `meta.rs` and `alloc.rs` | About 5 functions in files that are whole already; closes a hole that `docs/coverage.md` names | S, low |
| 2 | `Wal`: no arithmetic and no cut of bytes is left in `wal.rs`; it moves to `ring.rs` | About 6 functions in a whole file; the last walk over log bytes without a contract | S, low |
| 3 | `page.rs`, `delta.rs`, `addr.rs` whole, with their three small rewrites | 16 functions, three more files for the gate | M, low |
| 4 | `Core::install`: the check of an arriving page becomes a function of bytes | 2 functions; the first proved link from `page.rs` into `core.rs` | S, low |
| 5 | The page cache of `Core` becomes a type and a file of its own, with an invariant | About 15 functions first. It is the only way on to the other 95 of `core.rs` | M to L, medium |
| 6 | `Store`: the decisions on plain numbers become functions beside `Layout::of` | About 4 functions | S, low |

The first note, [`verus-tla-proof-plan.md`](verus-tla-proof-plan.md),
ranked what to prove. This note ranks what to move so that it can be
proved. It does not repeat the Verus lessons of
[`verus-guide.md`](verus-guide.md); it points to them.

How to read this file:

| Mark | Meaning |
|---|---|
| **Checked** | I read it in the file and line named, or ran it |
| **Probe** | A file of a few lines that I gave to the pinned Verus. It shows what Verus takes. It is not the code of this crate |
| **Judgment** | My opinion. Sections 3 and 4 are mostly this |

## Contents

- [1. Where coverage stands](#1-where-coverage-stands)
- [2. What blocks proofs today](#2-what-blocks-proofs-today)
- [3. Candidate refactors, ranked](#3-candidate-refactors-ranked)
- [4. Refactors to reject](#4-refactors-to-reject)
- [5. Open questions for the owner](#5-open-questions-for-the-owner)
- [6. What I could not verify](#6-what-i-could-not-verify)
- [7. Sources](#7-sources)

## 1. Where coverage stands

### 1.1 What ran

| Tool | Result | Mark |
|---|---|---|
| `scripts/coverage.sh` | Wrote `target/coverage.html`. Its numbers are the tables below | Checked |
| `scripts/verus.sh`, with Verus `0.2026.12.20.7c69201` first on the `PATH` | `518 verified, 0 errors`, 49 s | Checked |
| `scripts/tla.sh` | Not run. This note is about Verus | |

The page counts where a contract line is. It does not say that the proof
passes; the second row does (`scripts/coverage.sh:2-4`).

### 1.2 By module

From `target/coverage.html` (**Checked**). "Cannot read" is an `async fn`,
a body with a `RefCell`, or `uring`
(`tests/contracts/mod.rs:23-80`).

| Module | Functions | With a contract | Marked `external` | Cannot read | No contract |
|---|---|---|---|---|---|
| `io` | 81 | 3 | 0 | 30 | 48 |
| `wal` | 43 | 22 | 0 | 17 | 4 |
| `tree` | 281 | 114 | 1 | 29 | 137 |
| `kv` | 44 | 11 | 0 | 15 | 18 |
| `uring` | 38 | 0 | 0 | 38 | 0 |
| All | 487 | 150 | 1 | 129 | 207 |

### 1.3 By file

| File | With a contract | Note |
|---|---|---|
| `src/io/crc.rs` | 1 of 1 | Not in the gate |
| `src/io/device.rs` | 2 of 19 | `Geometry::check:43`, `check_region:57`. 6 are `async fn` |
| `src/io/slice.rs`, `clock.rs`, `event.rs`, `file.rs` | 0 of 7, 4, 3, 11 | 8 are `async fn`, 2 use a `RefCell` |
| `src/io/sim.rs` | 0 of 36 | The test tool |
| `src/wal/ring.rs` | 22 of 22 | **Whole** (`tests/contracts/mod.rs:12-17`) |
| `src/wal.rs` | 0 of 21 | 9 `async fn`, 8 with the `RefCell`, 4 others |
| `src/tree/alloc.rs`, `batch.rs`, `meta.rs` | 25 of 25, 16 of 16, 12 of 12 | **Whole** |
| `src/tree/page.rs` | 52 of 59 | Left: `init:180`, `lsn:210`, `set_child:325`, `free_space_for:498`, `split_point:705`, `seal:774`; `ChildRef::write:116` is `external` |
| `src/tree/delta.rs` | 6 of 13 | Left: `push_put:38`, `push_del:47`, `merge:129`, `start:160`, `room:167`, `append:175`, `seal:193` |
| `src/tree/addr.rs`, `error.rs` | 0 of 3, 0 of 1 | A hasher; a `fmt` |
| `src/tree/core.rs` | 3 of 110 | `frame:653`, `buf:662`, `check_entry:1134` |
| `src/tree/core/scan.rs` | 0 of 4 | |
| `src/tree/tree.rs` | 0 of 38 | 21 `async fn`, 8 with the `RefCell`, 9 others |
| `src/kv.rs` | 11 of 44 | 14 `async fn`, 1 with a `RefCell`, 18 others |
| `src/uring.rs` | 0 of 38 | `unsafe`; Verus runs without the feature |

### 1.4 The 207 functions with no contract, by kind

My own count from the lists of the page (**Checked**); the last column is
**Judgment**.

| Kind | Count | Worth a contract? |
|---|---|---|
| `core.rs` and `core/scan.rs` | 107 + 4 | Yes. This is more than half of the gap |
| `io/sim.rs` | 22 | No: the test tool |
| `page.rs`, `delta.rs`, `addr.rs` | 6 + 7 + 3 | Yes, and close |
| `kv.rs` | 18 | 5 of them are `fmt`, `from`, `default`; about 4 hold a decision |
| `tree.rs` | 9 | `Misses::note:93` holds a rule; the others are getters |
| `wal.rs` | 4 | 2 are `fmt` |
| `io`: `device.rs`, `file.rs`, `slice.rs`, `clock.rs`, `event.rs` | 26 | Mostly glue of a trait impl |
| `tree/error.rs` | 1 | A `fmt` |

14 of the 207 are `fmt`, `from` or `default`. Verus lists `Debug` as "Not
supported" ([features.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/features.md)),
so a `fmt` will never have a contract.

### 1.5 What is trusted

| Trusted | Where |
|---|---|
| `crc32c_append`, `<[T]>::fill`, `to_le_bytes` of `u16`, `u32`, `u64` | `src/io/trusted.rs` (47 lines) |
| `usize::div_ceil` | `src/wal/trusted.rs` (16 lines) |
| `<[T]>::to_vec`, `u64::div_ceil`, `u64::from_be_bytes`, the order of byte slices (an `axiom`) | `src/tree/trusted.rs` (72 lines) |
| `ChildRef::write`, marked `external` | `src/tree/page.rs:115-116` |
| The declared members of `IoBuf`, `Device`, `AsRef`, `AsMut` return for every input | `src/io/device/proof.rs:23-56`; `docs/design.md:4915` |

No `external_body` is on a function in `src/`; the ones in
`src/tree/core/proof.rs:27-69` are on types, and only hide their fields.

### 1.6 Proof text in the shipped files

The rule is "one attribute line at the function". Lines inside a body are
"the last resort". A count of the lines behind `cfg(feature = "verify")`
or `cfg(verus_only)` that are not a contract line (**Checked**, with
grep):

| File | Lines |
|---|---|
| `src/tree/page.rs` | 67 |
| `src/tree/alloc.rs` | 57 |
| `src/wal/ring.rs` | 19 |
| `src/tree/delta.rs` | 7 |
| `src/tree/batch.rs` | 5 |
| All others | 11 |

So rule 2 is already under some stress in two files. A refactor that
needs fewer such lines is worth more than its function count says.

## 2. What blocks proofs today

| # | Blocker | Where | Class | Source |
|---|---|---|---|---|
| 1 | An `async fn` in a trait | `Device`: `src/io/device.rs:126-132`; `Clock`: `src/io/clock.rs:15` | Verus limitation: "does not currently support `impl Trait` types in trait definitions" | Probe of the first note (`verus-tla-proof-plan.md`, section 3.2); `verus-guide.md:1757` |
| 2 | Verus panics on an impl that forwards `Device` | `src/io/device.rs:175-180`, behind `cfg(not(verus_only))` | Verus bug | [verus#3455](https://github.com/verus-lang/verus/issues/3455), open; its fix, [pull 3459](https://github.com/verus-lang/verus/pull/3459), open (**Checked** with `gh`, 2026-12-29) |
| 3 | `RefCell` | `src/wal.rs:104`, `src/tree/tree.rs:55`, `:57`, `:74`, `src/kv.rs:439` | Verus limitation: `Cell, RefCell: vstd alternatives` | [features.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/features.md); [interior_mutability.md](https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/interior_mutability.md) |
| 4 | Checks of device bytes written inside an `async fn`, between the reads | `Tree::open`: `src/tree/tree.rs:183-262`; `Wal::open`: `src/wal.rs:194-199`; `Wal::later_unit`: `src/wal.rs:263-285`; `Core::install`: `src/tree/core.rs:856-871` | Code shape | `docs/coverage.md:50`: "`src/tree/tree.rs`, `Wal::open` and `Store::open` have no contract" |
| 5 | A change of the state written inline in the shell | `Wal::durable`: `src/wal.rs:374-380`; `free_blocks:306`, `bytes_written:330`, `last_lsn:335` | Code shape | |
| 6 | Decisions on plain numbers inside `Store` | `src/kv.rs:557`, `:583`, `:667`, `:798-804` | Code shape | |
| 7 | `Core` is one type with about 60 fields, and Verus sees most field types as opaque | `src/tree/core.rs:215-310`; `src/tree/core/proof.rs:27-69` | Code shape, and missing spec | `docs/design.md:4908`: "No contract can speak of their fields" |
| 8 | No invariant of `Core`. The three contracts ask "frame `f` holds a page", and no caller is checked | `src/tree/core/proof.rs:72-85`; 37 `expect` in `core.rs` | Missing spec | `docs/design.md:4925-4933` |
| 9 | Nothing is known of the bytes of a buffer: `as_ref` has no contract | `src/io/device/proof.rs:23-35`; `Core::buf`: `src/tree/core.rs:662` | Missing spec | `docs/design.md:4897`: "Nothing about the bytes" |
| 10 | `Cell<bool>` in a frame | `src/tree/core.rs:77`, `:760`, `:921` | Missing spec: `vstd` has none for `Cell` | Probe P2 below |
| 11 | A `HashMap` with the crate's own hasher | `AddrMap`, `AddrSet`: `src/tree/addr.rs`; 7 fields of `Core` and 2 of `Ckpt` | Missing spec: "the specification won't specify much unless you assume `builds_valid_hashers`" | `vstd/std_specs/hash.rs:5-8`; Probe P1 |
| 12 | `std` functions without a `vstd` contract | In `core.rs`: `is_some_and`, `is_none_or`, `map_or` at 21 places (`:516` ... `:2767`); `mem::take` and `mem::replace` at 10 (`:540` ... `:2379`). In `tree.rs`: `try_into` to an array, `:221`, `:254-257` | Missing spec | Probes Q3, Q4, Q6, P6, P7 |
| 13 | Closures and iterator chains | 87 lines of `core.rs` have a closure; `apply`: `:1155` | Code shape. Verus takes many, not all: "no mutable captures" | features.md; the commit message of `e4d1aba` |
| 14 | `Box<dyn FnMut>`; an `async` closure | `src/kv.rs:442`; `src/tree/tree.rs:177` | Verus limitation | `verus-guide.md:1756`, `:1766` |
| 15 | `unsafe` and system calls | `src/uring.rs` | Out of reach | `tests/contracts/mod.rs:24-29` |

### 2.1 What is not a blocker (Probe)

I gave small files to the pinned Verus. The feature table of the guide is
dated 2026-05-13 and is behind the tool.

| # | Construct | Result |
|---|---|---|
| P4 | `format!` in a verified function, also in a `#[cold]` helper | `2 verified` |
| Q1 | Destructuring assignment, `(f.a, f.b) = (1, false)`. The table says "Not supported" | `1 verified` |
| Q2 | `let ... else` | `1 verified` |
| Q5 | `for run in part.chunks(8)` | `2 verified` |
| Q7 | `v.sort_unstable()` | `1 verified`. Nothing was asked about the order |
| P5 | A verified function that calls its argument `f: impl FnMut(u64, &[u8])` in a loop | `2 verified`, with `f.requires(..)` in the contract and in the loop invariant |
| Q8 | An `async fn` method of `W<D: Dev>` with a contract, that awaits one `external_body` wrapper of the trait's `async fn` | `2 verified` |

### 2.2 Probes for the blockers

| # | Construct | Result |
|---|---|---|
| P1 | `HashMap<u64, u32, BuildHasherDefault<AddrHasher>>` in a struct with an invariant "the map and the frames agree"; a lookup and an insert | Fails as written. `2 verified` once the contract assumes `builds_valid_hashers::<BuildHasherDefault<AddrHasher>>()` and the invariant holds `hash_map_wf(&c.map)` |
| P2 | `Cell<bool>` in a struct; `Cell::set` and `Cell::get` declared with `assume_specification` and no `ensures`; a function that sets it and returns another field | `2 verified` |
| P3 | A buffer trait with a spec function for its bytes, added with `external_trait_extension`; a generic function that asks "the bytes of this frame are a valid page" and reads one | `2 verified` |
| P6, P7 | `is_some_and`, `is_none_or`, `map_or` | Refused: "is not supported" |
| Q3, Q4 | `mem::replace`, `mem::take` | Refused |
| Q6 | `e[..8].try_into()` to `[u8; 8]` | Refused: `TryFromSliceError` is not supported |

P3 used a trait of its own with a method `bytes`. The crate's `IoBuf` gets
its bytes from `AsRef<[u8]>` of `std`, which the crate already declares
without an extension (`src/io/device/proof.rs:23-27`). Whether the
extension can be added there was not tried.

## 3. Candidate refactors, ranked

The order is gain over cost (**Judgment**). S, M, L as in the first note:
S is a few functions and one commit with its docs.

One pattern is behind 1, 2, 4 and 6. The repo has it for the tree:
`core.rs` holds every step that does not wait, `tree.rs` waits. `wal` has
it since `6a3c094` (`ring.rs`). The pattern, said as a rule for the shell:

> A function of the shell borrows, calls one step, and awaits. It does no
> arithmetic, indexes no slice, and reads no number from device bytes.

Verus cannot read the shell (blockers 1 and 3). So every line of logic in
the shell is a line no proof will reach. What is left to move is small.

### 3.1 `Tree::open`: the checks move to `meta.rs` and `alloc.rs`

| | |
|---|---|
| What moves | From `src/tree/tree.rs:183-262`: which slot is newer (`:188`), the three checks of the slot's counts (`:197`, `:234`), "this address is a page of the tree" (four times: `:202`, `:215`, `:239`, `:259`), the runs of a change list (`:220-226`), an entry of the delta directory (`:249-261`) |
| Where to | `meta.rs`: `Slot::newer`, `Slot::counts_ok`, `in_tree(addr, pages)`, `dir_entry(e, pages)`. `alloc.rs`: `Bitmap::toggle_runs(part)`. Both files are whole, so the gate asks for a contract on each |
| Gain | About 5 functions with a contract. "No panic for any bytes" for all that `open` reads, except the three lines that glue it. `u64_at` of `meta.rs:59` replaces `try_into`, which Verus refuses (Q6) |
| Run time | `open` runs once. The functions take slices and return numbers: no new `Vec` |
| Readability | Better: `open` loses about 30 lines and five `map_err(\|_\| bad())` |
| Interface | Five `pub(super)` or `pub(crate)` functions inside `tree`. No layer learns a name |
| Precedent | `a8da3a3` (`read_superblock` takes a `Geometry`), `7d7799a` (`check_region` decides for `Slice::new`), `ed78261` |
| First commit | `Bitmap::toggle_runs`, plain Rust, tests unchanged. Then its contract |

Before, `src/tree/tree.rs:220-226`:

```rust
for run in part.chunks(8) {
    let run = u64::from_le_bytes(run.try_into().map_err(|_| bad())?);
    let (addr, len) = crate::tree::alloc::unpack_run(run);
    if !alloc.toggle(addr, len) {
        return Err(bad());
    }
}
```

After, in `tree.rs`:

```rust
if !alloc.toggle_runs(part) {
    return Err(bad());
}
```

The loop itself goes to `alloc.rs`, as it is, with one contract line.

### 3.2 `Wal`: nothing is computed in `wal.rs`

| | |
|---|---|
| What moves | The cut of records in `open` (`src/wal.rs:194-199`). In `later_unit`: the position a header gives itself (`:263-267`) and the skip (`:282-285`). In `durable`: what the end of a write does to the state (`:374-380`). The bodies of `free_blocks:306`, `bytes_written:330`, `last_lsn:335` |
| Where to | `ring.rs`: `Shape::deliver(b, at, unit, f)`, `Shape::header_at(b, block)`, `State::wrote(unit, r)`, `State::free(shape)`, `State::last_lsn()`, `State::bytes_written(shape)` |
| Gain | About 6 functions in a whole file. `open` cuts records "on a proved fact" today only by a comment (`src/wal.rs:193`): `check_unit` proves it, but the loop that uses it has no contract. `next_lsn - 1` and `blocks - used` get a proof that they do not wrap |
| Run time | `deliver` is the replay, not the commit path. `wrote` and the getters are a few instructions; see 3.7 for inlining |
| Readability | The same or better. `Wal` becomes the list of what is awaited, in order |
| Interface | `pub(super)` inside `wal`. `kv` sees no change |
| Precedent | `ed78261`, `92c9ba9`, `e4d1aba`, `6a3c094`, `beb6c2f` |
| First commit | `State::wrote` and the three getters: a plain move of four bodies |

`deliver` calls the caller's `f`. Verus takes that (probe P5). The
alternative is a function `cut(rest) -> (record, rest)` and the loop left
in `open`; it proves less, because the loop stays in the shell.

Before, `src/wal.rs:374-380`:

```rust
let mut st = self.st.borrow_mut();
st.writing = false;
match r {
    Ok(()) => st.durable = unit.last,
    Err(e) => st.failed = Some(Error::Io(e)),
}
drop(st);
```

After:

```rust
self.st.borrow_mut().wrote(&unit, r);
```

### 3.3 `page.rs`, `delta.rs`, `addr.rs` whole

This is steps 6 and 8 of the first note, and still open. It is here
because it is the most functions for the work, and because three small
rewrites come first.

| Rewrite | Where | Why |
|---|---|---|
| `room`: an `if` in place of `.filter(..)` | `src/tree/delta.rs:167-168` | `Option::filter` has no contract (first note, 3.3) |
| `merge`: take the entries of a chain as a slice, `&[(Vec<u8>, u64)]`, not `impl Iterator` | `src/tree/delta.rs:129` | Nothing is known of an iterator argument (first note, 3.3). A slice of lists, as the first note has it, would cost a `Vec` at the one caller, `src/tree/core.rs:2087` |
| `ChildRef::write`: off the mark `external` | `src/tree/page.rs:115-116` | The last `external` function of `tree` |

| | |
|---|---|
| Gain | 16 functions; `page.rs`, `delta.rs` and `addr.rs` go into `WHOLE` |
| Run time | None of the three rewrites adds work, if `merge` takes the entries as they are stored. It has one caller that ships and one test |
| Risk | The proofs, not the rewrites: `split_point` and "`validate` accepts every valid page" are real proofs, and the file is "near the limit of the solver" (first note, 2.3) |
| Precedent | `bbcf722`, `bc68027`, `536b066`, `c28d155` |
| First commit | `room` with an `if` |

### 3.4 `Core::install`: the check is a function of bytes

`install` (`src/tree/core.rs:844-899`) takes a page from the device. It
is the door from device bytes into the cache, and it has no contract.
Its first half uses no state of `Core` but `psz`.

| | |
|---|---|
| What moves | `src/tree/core.rs:856-871`: the length, `validate`, the checksum the parent names, the level. Also the test in `is_named` (`:789-800`) |
| Where to | `page.rs`: `arrives(p, psz, child, level) -> Result<u64, &'static str>`, which returns the checkpoint number of the page (`page::lsn`) |
| Gain | 1 or 2 functions. The contract can say: `Ok` only for a valid page of that address, checksum and level. That is the fact every later proof of `core.rs` starts from |
| Run time | The same calls in the same order. `install` runs once per page read |
| Readability | `install` then reads: skip, check, apply the chain, add the frame |
| Interface | One `pub(crate)` function in `page.rs` |
| Precedent | `1cfdb27` ("the header check is a function of the plain state"), `68d7725` |
| First commit | The move, plain Rust |

### 3.5 The page cache of `Core` is a type of its own

`Core` has about 60 fields (`src/tree/core.rs:215-310`). A proof of any
step needs an invariant, and an invariant of 60 fields at once is out of
reach. The ring proof worked because `State` is small and has `state_ok`.

| | |
|---|---|
| What moves | The fields `frames`, `free_frames`, `map`, `dirty`, `cache_pages`, `hand`, `installs`, `evictions` (`:222-226`, `:250`, `:290-295`) into `struct Cache<B>`. With them: `frame:653`, `frame_mut:657`, `buf:662`, `buf_mut:666`, `add_frame:682`, `set_dirty:700`, `evict:747`, `state_of:822`, `make_room:901`, `evict_one:908`, `dirty_pages:931`, `cache_pages`, `set_cache_pages` |
| Where to | `src/tree/core/cache.rs`, with `src/tree/core/cache/proof.rs`. `Core<D>` keeps one field `cache: Cache<D::Buf>` |
| Gain | About 15 functions, and a file the gate can list. The invariant: the map and the frames agree, `dirty` is the count of dirty frames, the free list is the empty places. It is what `debug_assert` checks today at `:749-750`, `:932`. `live` and `in_memory` (`src/tree/core/proof.rs:72-85`) then follow from a lookup, so callers can be checked |
| Run time | A struct inside a struct is the same memory: no pointer, no allocation. `Cache<B>` is generic, so its methods are compiled where `Core<D>` uses them |
| Readability | Better. A reader of `core.rs` meets the cache as one thing with 13 methods, not as 8 fields among 60 |
| Interface | Private to `tree::core`. `tree.rs` and `kv` see no change. `Cache<B>` names no `Device`, so blocker 2 does not touch it |
| Trust it adds | Two lines for `Cell::set` and `Cell::replace`, with no `ensures` (P2). One assumption that the hasher of `AddrMap` is a valid one (P1) |
| Precedent | `6a3c094` (the ring in a file of its own), `5f8f0ea`, `ff6306b` |
| First commit | `struct Cache<B>` with the fields and `frame`, `frame_mut`, `buf`, `buf_mut`, `state_of`. A plain move; `tests/budget.rs` and the bench before and after |

The `Cell<bool>` is only the "used lately" bit of the clock. No rule of
the tree depends on its value. So a contract that says nothing about it
loses nothing.

Risks:

- `touch:1072`, `drop_page:726` and `add_frame:682` use the cache, the
  bitmap and the running checkpoint together. With `self.cache.frame(f)`
  the borrow checker still sees separate fields, but some bodies will
  need to be reordered.
- The proofs of `core.rs` may need more than 15 functions before one
  step (`find`, say) can be stated. The spike of round two reached three
  functions; this would be the second data point.

After it, the same split can go on: the delta chains (`chains`,
`chain_bytes`, `dpages`, `dbases`, `dir`, the `fold_*` fields), then the
running checkpoint (`Ckpt`, which is a type already, `:181-205`). Each
is a commit pair of its own. I would not plan them before the cache has
shown its cost.

To say "the page in frame `f` is valid", a proof also needs the bytes of
a buffer (blocker 9). That is proof text only: a spec function for the
bytes in `src/io/device/proof.rs` (P3). It changes no shipped line, but
it adds trust: every buffer type, also a caller's, gives the same bytes
from `as_ref` and `as_mut`. See question 5.

### 3.6 `Store`: decisions on plain numbers

| | |
|---|---|
| What moves | `wants_checkpoint` (`src/kv.rs:798-804`): the two "is due" tests. In `open`: `start.lsn - 1 > ckpt` (`:557`) and `ckpt > wal.last_lsn()` (`:583`). In `commit_with`: "the record can never fit" (`:667`) |
| Where to | Free functions in `kv.rs`, beside `Layout::of` and `decode_meta`: `due(used, total, percent)`, `replay_reaches(ckpt, start, last)` |
| Gain | About 4 functions. The proof must say why `start.lsn - 1` and `log_blocks - free_blocks` do not wrap. Today `decode_meta` refuses an LSN of 0 at `:400`, 150 lines from its use, and nothing ties the two |
| Run time | `wants_checkpoint` runs once per tick of `run`; the `open` checks once |
| Readability | The same. `open` reads `replay_reaches(..)?` where it has two `if` blocks with a `format!` |
| Interface | Private to `kv` |
| Precedent | `Config::check` and `Layout::of` (`docs/design.md` sections 42.1, 42.2), `a8da3a3` |
| First commit | `due`, and `wants_checkpoint` calls it twice |

The five `Cell`s of `Store` (`src/kv.rs:429-437`) stay. They are flags,
and the rule they serve ("no change spans an `.await`") is one that Verus
does not check (`verus-guide.md:1840`).

### 3.7 How to check rule 1 for each

| Check | Says |
|---|---|
| `cargo test --test budget` | No new allocation on a read or a commit (`tests/budget.rs:69`, `:104`) |
| `cargo run --release --example bench`, before and after, on the same machine | No loss of speed. The budget test counts allocations, "not copies into memory that is there already" (`docs/coverage.md:56`) |

One point is open. A moved function lands in another module. `Cargo.toml`
has no `[profile]` section, so a release build has several code
generation units and no LTO. I did not check whether rustc still inlines
a small function across them. The ring move (`6a3c094`) took the same
risk on the commit path, for `check_room` and `append`. If the bench
shows a loss, `#[inline]` on the moved function is the fix; `src/` has
two such lines today.

For loops: write `for x in v.iter()`, not `for i in 0..v.len()` with
`v[i]`, where the loop is hot. Verus takes both, and the second can add a
bounds check.

### 3.8 Later, and only with a decision

| Idea | What it gives | Why it waits |
|---|---|---|
| `freeze_step` (`src/tree/tree.rs:559-606`) as two steps of `Core` around the hook | The fold loop (`:569-577`) and the order "apply, then freeze" get a contract | Wants 3.5 first |
| An `async fn` of the shell with a contract, where it holds no `RefCell`: `Tree::open`, `Store::create`, `Wal::create` | "No panic" for the whole function, glue included (Q8) | It needs three `external_body` wrappers for `read_at`, `write_at`, `sync`. They would be the first `external_body` functions in `src/`. Question 7 |
| `scan_leaf` and its callback (`src/tree/core/scan.rs:45`) | The scan path | Wants 3.5; P5 shows the callback is no wall |
| The leaf path of `core.rs`: `resident`, `find_leaf`, `put_in`, `del_in` | The property that issue #137 needs | Step 11 of round two; wants 3.4 and 3.5 |

## 4. Refactors to reject

| Refactor | Reason |
|---|---|
| A sync `Device`, or a second sync trait that `Core` is generic over | Interface. It changes a public trait, or a type parameter, for the prover. The owner chose the two `cfg(not(verus_only))` lines instead (decision N2 on issue #159) |
| `vstd`'s `PCell` or `InvCell` in place of `RefCell` | Rules 2 and 4. `vstd` would be a dependency of the normal build, and ghost permissions would be in shipped signatures. `InvCell` also cannot say what the cell holds now (`verus-guide.md:1758`) |
| `Core<B>` in place of `Core<D>`, with the device passed to each step that allocates | No gain: Verus reads `Core<D>` already (`docs/design.md` section 58). `dev.alloc` is called at 7 places deep inside steps (`src/tree/core.rs:708`, `:1079`, `:2300` ...), so many signatures would change |
| A type `Page<'a>` around `&[u8]` with a type invariant | Size and speed. `page.rs` has 52 proved functions on `&[u8]` and 3574 lines of proof. And a `Page` made from a frame's buffer must check again (a loss on the read path) or be trusted |
| `external_body` on the shell's functions, so that they count | It raises the number of the page and proves nothing. The page counts contract lines (`scripts/coverage.sh:2-4`) |
| A model of a function in the proof file | Rule 4, "never prove a copy". `beb6c2f` removed the one that was there |
| A helper `fn step<R>(&self, f: impl FnOnce(&mut Core<D>) -> R)` for the borrows | No gain: the `RefCell` is still in it. One more closure at each call |
| `dyn Device` to be rid of the generic | `CLAUDE.md`: "no `dyn`". A pointer hop on each call |
| Rewriting all 21 `is_some_and`, `is_none_or`, `map_or` of `core.rs` into `match` now | Rule 2, and too early. Rewrite a function when its proof is written, as `e4d1aba` did; or trust three lines. Question 2 |
| Contracts for `sim.rs`, `file.rs`, `uring.rs` | The test tool, and system calls. "Only assumptions would be possible" (`verus-guide.md:1859`) |
| One `Cell` of a struct for the five `Cell`s of `Store` | A larger copy at each read of a flag, and Verus reads no `Cell` anyway |

## 5. Open questions for the owner

1. **What is coverage?** The page counts functions. By that count, 3.1,
   3.2 and 3.6 add about 15 and leave `wal.rs` and `tree.rs` at 0. Their
   real gain is that no check of device bytes is left where Verus cannot
   read. Should the page also show "functions of the shell that compute",
   or leave `fmt` and `sim.rs` out of the total?
2. **Trust or rewrite** for `Option::is_some_and`, `is_none_or`,
   `map_or`, `mem::take`, `mem::replace`? 31 places in `core.rs`. Five
   lines in `src/io/trusted.rs` would cover them. The wal rewrite
   (`e4d1aba`) chose to rewrite; `core.rs` is ten times larger.
3. **`Cell<bool>` in a frame:** are two trusted lines that say nothing
   about the value acceptable? The other way is to keep the bit outside
   the frame, which changes shipped code for the prover.
4. **The hasher of `AddrMap`:** is one assumption "it is a valid hasher"
   acceptable? Without it, no proof can use any of the 9 maps and sets
   by address in `Core` and `Ckpt`.
5. **The bytes of a buffer:** may the proofs assume that `as_ref` and
   `as_mut` of every `IoBuf` give the same bytes, also for a caller's
   type? "A page in memory is valid" cannot be said without it.
6. **May `Core` be split** into parts with files of their own, the cache
   first (3.5)? It moves stable code, as the ring move did. And how far
   should `core.rs` go: this is still open from issue #159.
7. **May the shell have `external_body` wrappers** for the three device
   calls (3.8)? It would let `Tree::open` carry a contract as a whole,
   but it is a new kind of trusted line.
8. **Inlining:** is `#[inline]` on a moved function acceptable where the
   bench asks for it (3.7)?
9. **Should the shell rule of section 3 be written down** in
   `docs/contributing.md`, once 3.1 and 3.2 show that it holds?

## 6. What I could not verify

| Not verified | Why |
|---|---|
| Any refactor of section 3 on the real code | The task was to read. Gains are counted from the lines that would move |
| That P1, P2 and P3 carry over to `Core` | Toys of 20 to 30 lines. P3 used a trait of its own, not `AsRef` of `std` |
| That rustc inlines a small moved function across code generation units | Not measured; see 3.7 |
| No bench was run | Nothing changed, so there was nothing to compare |
| The Verus SOSP 2024 paper on `async`, `RefCell` or unsupported features | I read its storage case study only (section 4.2.5). It does not discuss `async fn` |
| Anvil and VerusSync | Not read. Nothing here rests on them |
| That the CapybaraKV code never uses `async fn` | I read its two storage trait files and its README, not all of it |
| The size column | From the pace of the commits in `git log`, as in the first note |
| `docs/research/verus-tla-proof-plan-2.md` as merged text | It is not on `main`. I read it at commit `6d7f420` of the branch `ai/159-proof-plan-research` |

## 7. Sources

### 7.1 Local

| Source | Used for |
|---|---|
| `CLAUDE.md` | The four rules |
| `target/coverage.html`, from `scripts/coverage.sh` | Sections 1.2 to 1.5 |
| `scripts/verus.sh`, `scripts/verus.env:2-3` | The pinned release, the run of 1.1 |
| `tests/contracts/mod.rs:12-80`, `tests/proved.rs:1-6` | The gate, and what "cannot read" means |
| `docs/coverage.md:50`, `:56` | The named hole of 3.1; what the budget test counts |
| `docs/design.md:4887-4947` (section 58) | What Verus was told of `Core`, and what it does not say |
| `docs/research/verus-tla-proof-plan.md`, sections 2.2, 3.2, 3.3, 5 | The probes of round one, and the steps this note builds on |
| `docs/research/verus-guide.md:1747-1913` | What Verus accepts; "sync core, async shell"; the verdict for each public item |
| Issue #162, and the decisions in a comment on #159 (`gh issue view`) | N2, N5; what is out of scope |
| `git show` of `e4d1aba`, `ed78261`, `92c9ba9`, `6a3c094`, `beb6c2f`, `5f8f0ea`, `a8da3a3`, `7d7799a`, `bc68027`, `bbcf722`, `1cfdb27` | The precedents |
| `~/.cargo/registry/src/*/vstd-0.0.0-2026-12-20-0236/` (written `vstd/`): `std_specs/hash.rs:1-30`, `:411`, `:858`; `std_specs/option.rs:140-444`; `future.rs:69-81` | What `vstd` has a contract for |

### 7.2 Verus

All at the pinned commit `7c69201` (2026-12-20), or the issue tracker.

| Claim | Source |
|---|---|
| The feature table; `Debug`, `RefCell`, closures | https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/features.md |
| A cell's value does not depend on what it holds; `InvCell`, `PCell` | https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/interior_mutability.md |
| `external_trait_specification`; `external_trait_extension` adds spec functions; "All implementations of the trait ... are assumed to uphold the specification" | https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/external_trait_specifications.md |
| What counts as an assumption: `external_body`, `assume_specification`; a call of an `external` function from verified code is an error | https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/tcb.md |
| A type invariant needs a type of this crate with no field public outside it | https://github.com/verus-lang/verus/blob/7c69201/source/docs/guide/src/reference-type-invariants.md |
| `async fn` with a contract passes in the tool's tests | https://github.com/verus-lang/verus/blob/7c69201/source/rust_verify_test/tests/async_functions.rs |
| The panic on an impl that forwards a trait with `impl Trait`; open | https://github.com/verus-lang/verus/issues/3455 |
| Its fix; open | https://github.com/verus-lang/verus/pull/3459 |

I read the guide pages in a local copy of the Verus source at release
`0.2026.11.29.f823b28`, and checked with `gh api` that the pages exist at
`7c69201`. I did not compare the two texts line by line.

### 7.3 Verified storage systems

| Claim | Source |
|---|---|
| Verus "erases all but Rust content"; the verified log first copied each metadata structure into a slice, and a trait with spec methods for the byte layout removed that copy; throughput then "comparable" to libpmemlog | *Verus: A Practical Foundation for Systems Verification*, SOSP 2024, section 4.2.5. https://www.andrew.cmu.edu/user/bparno/papers/verus-sys.pdf (DOI 10.1145/3694715.3695952) |
| CapybaraKV puts crash safety into the preconditions of the storage calls, and is "competitive with similar unverified PM KV stores" | *PoWER Never Corrupts*, OSDI 2025. https://www.usenix.org/conference/osdi25/presentation/leblanc |
| Its storage trait has plain `fn`s with `requires` and `ensures` (`read_aligned`, `write`, `flush`), no `async fn` | https://github.com/microsoft/verified-storage/blob/876c277bab2e8926c2de51b5ba0de30f2168a004/capybaraKV/capybarakv/src/pmem/pmemspec_t.rs#L295 |
| Files that end in `_t.rs` are trusted and must be read; files that end in `_v.rs` are verified | https://github.com/microsoft/verified-storage/blob/876c277bab2e8926c2de51b5ba0de30f2168a004/capybaraKV/README.md |
| VeriBetrKV: "each handler invocation in the code corresponds to a `Next` transition"; a disk op is "a no-op ..., an I/O request, or an I/O response" | *Storage Systems are Distributed Systems (So Verify Them That Way!)*, OSDI 2020, sections 6.2.3 and 6.2.4. https://www.usenix.org/system/files/osdi20-hance.pdf |

What these say for this crate (**Judgment**):

- Both systems keep the code that is proved free of waiting. VeriBetrKV's
  handler returns an I/O request and is called again with the response.
  A step of `Core` that returns a `Want` (`src/tree/core.rs:39-46`) has
  that shape already. This supports the shell rule of section 3.
- The SOSP log shows a refactor for the prover that cost speed first (a
  copy into a slice) and was then replaced by one that does not. It is
  the case for rule 1: measure each move.
- The `_t.rs` and `_v.rs` split is this repo's `trusted.rs` and
  `proof.rs`. No change is suggested.
