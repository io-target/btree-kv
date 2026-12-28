# Contributing

How work is done here, and the rules a change must keep. New to the
code? Read [`architecture.md`](architecture.md) and
[`code-map.md`](code-map.md) first.

## Contents

- [1. Before you send a change](#1-before-you-send-a-change)
- [2. How a change is shaped](#2-how-a-change-is-shaped)
- [3. The rules of the code](#3-the-rules-of-the-code)
  - [A common mistake](#a-common-mistake)
- [4. Tests](#4-tests)
  - [4.1 The tools](#41-the-tools)
  - [4.2 What a change should bring](#42-what-a-change-should-bring)
  - [4.3 The usual crash test](#43-the-usual-crash-test)
  - [4.4 Names](#44-names)
- [5. Writing docs](#5-writing-docs)
- [6. Good first steps](#6-good-first-steps)

## 1. Before you send a change

All of these must pass. CI runs them too.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo publish --dry-run --allow-dirty   # what crates.io would get; uploads nothing
```

`--allow-dirty` lets the dry run work on changes not committed yet. CI
runs it without, on a clean checkout.

A change to an item with a `verus_spec` attribute line, or to a proof
file (`proof.rs`), must also pass `scripts/verus.sh`, the Verus proofs.
If the right Verus or its Rust is missing, it says what to install; see
[`design.md`](design.md) section 42. CI runs the proofs in a job of
their own.

A module is *proved whole* when every function that ships in it has a
contract line. `WHOLE` in `tests/contracts/mod.rs` lists the files of
such modules, and `tests/proved.rs` fails with the name of a function
that has none. Test code under `#[cfg(test)]` is not counted. To add a file:

1. Give each of its functions a contract line,
   `#[cfg_attr(feature = "verify", verus_spec(...))]`.
2. Run `scripts/verus.sh`: the test sees that a contract is there, only
   Verus proves it.
3. Add the path of the file to `WHOLE`. A submodule in a file of its own
   needs its own entry.

`scripts/coverage.sh` writes `target/coverage.html`, a page that shows
for each file which functions have a contract, which do not, and what the
proofs trust. It reads the source only, in about a second, so it needs
neither Verus nor Java. It shows that a contract is there, not that the
proofs pass. An `async fn` is shown as one that Verus cannot read today.
For any other function that it cannot read, add an entry with the reason
to `UNREADABLE` in `tests/contracts/mod.rs`. For each TLA+ model the page
has its rules, its planted mistakes, and the tests of the layer that are
replayed against it, and those that are not.

The page also has the table of [`coverage.md`](coverage.md), which says for
each rule of the project what checks it. The script fails if a row names a
proof, a model rule or a test that is not there: a commit that renames or
removes one changes the row too. A PR that adds a proof or a model rule for
a row changes the table in a docs commit of its own. CI runs the script and
keeps the page as an artifact of the run.

A change to a TLA+ model (`src/*/model/`), to the order in which `kv`
writes the tree and the log, or to the order of the writes and syncs of
`wal`, must also pass `scripts/tla.sh`. It checks each model with TLC, then
runs the crash tests of `kv` and `wal` and checks that the models accept
what they did. If cargo, Java or the pinned `tla2tools.jar`
is missing, it says what to get. CI runs it in a job of its own.

## 2. How a change is shaped

| Rule | Meaning |
|---|---|
| One thing per commit, with its test | The first commit of a feature is its simplest shape |
| `design.md` is not changed in each commit | A commit that changes the design leaves [`design.md`](design.md) alone; it catches up in a docs commit of its own |
| The plan is kept true | If a decision in [`plan.md`](plan.md) changes, change the plan too |
| Measure before and after | A performance change comes with its numbers, as in `design.md` from section 18 on |
| No AI attribution in commit messages | No `Co-Authored-By` trailer or "generated with" line |

Open work and its order: [`plan-next.md`](plan-next.md).

## 3. The rules of the code

Each rule has a reason in [`plan.md`](plan.md). Break one and a test
should fail; if none does, add the test.

| Rule | In practice | Guarded by |
|---|---|---|
| **No change spans an `.await`** | Load every page first, then change the tree in one step. Never hold a `RefCell` borrow across an `.await`. New tree logic goes in `core.rs`, which has no `async fn` | Interleaving tests with a seeded executor |
| **Visible before durable** | Apply, then log. Apply order = LSN order = log order = replay order | Crash tests in `kv` |
| **The device owns its buffers** | Buffers go into `read_at` / `write_at` by value. The cache holds `D::Buf` directly | The type system |
| **Zero-copy budget** | Reads and device traffic copy nothing. No new allocation on a cached read | `tests/budget.rs` |
| **No runtime dependency** | No spawn, no thread, no `dyn` device, no tokio types in public APIs | Review |
| **Nothing read from the device may panic** | Validate first; return `Corrupt` | Fuzz tests of pages, deltas, batches, root slots, log units |
| **Keep sharing possible later** | No `Rc` or other thread-bound types in public signatures | Review |
| **No `unsafe` in the engine** | Only the `uring` module and the counting allocator of `tests/budget.rs` may use it | `lib.rs` forbids it without the feature `uring`, and so does each example and integration test but `budget.rs`; the lints in `Cargo.toml` deny it everywhere else |
| **The layers** | `tree` and `wal` must not know each other; no layer names one above it | `tests/layers.rs` |
| **A module proved whole stays whole** | A new function in a file that `WHOLE` lists comes with its contract line | `tests/proved.rs` |
| **Few, small dependencies** | Today: `crc32c`; `io-uring` and `libc` behind the feature `uring`; `bytes` behind a feature; `vstd` behind the internal feature `verify` | Review |

### A common mistake

```rust
// WRONG: the borrow lives across the await; another task that touches
// the tree panics, and the tree may be half changed while it runs
let mut core = self.core.borrow_mut();
let page = self.dev.read_at(block, buf).await;
core.install(page);

// RIGHT: a step that cannot finish says what it wants and changes nothing
loop {
    let want = match self.core.borrow_mut().step() {     // borrow ends here
        Ok(done) => return Ok(done),
        Err(want) => want,
    };
    self.make_available(want).await?;                    // wait with no borrow held
}
```

(The names are simplified; see any read in `tree.rs` for the real loop.)

## 4. Tests

### 4.1 The tools

| Tool | Where | What it checks |
|---|---|---|
| Simulated device | `btree_kv::sim::SimDevice` | Every write can be a crash point: `crash_at_write(n)`, `lose_write(n)`, `flip_byte` |
| Model test | Against `std::collections::BTreeMap` | Every operation gives the model's answer |
| Seeded executor | `btree_kv::sim::Executor` | Interleavings of calls in flight; a seed repeats a run exactly |
| Simulated clock | `btree_kv::sim::SimClock` | Timers and triggers without real time |
| Whole-tree checker | `Tree::check`, `Store::check` | Key order, every page reached once, the bitmap equals what is reachable |
| Counting allocator | `tests/budget.rs` | The allocation budget |
| Fuzz-style tests | In `page.rs`, `delta.rs`, `batch.rs`, `meta.rs`, `wal/tests.rs` | Damaged bytes never panic |

### 4.2 What a change should bring

What a new feature should bring:

| Change | Tests to add |
|---|---|
| A tree operation | A model test; a run with a small cache so pages are loaded and evicted |
| Anything written to the device | A crash at every write: after a restart the store is the old or the new state, and passes `check` |
| A new byte format | Random damage: an error, never a panic. An older version still opens |
| Something on the read path | Check the allocation count in `tests/budget.rs` |
| A performance change | The benchmark before and after, in `design.md` |

### 4.3 The usual crash test

The usual crash test, in words:

```
 for n in 1, 2, 3, ...:
     run the same workload on a fresh SimDevice with crash_at_write(n)
     restart the device, open the store
     the store holds a prefix of the commits that includes every acknowledged one
     check() passes, and the store works on
```

A crash test of `kv` or `wal` has a name that begins with `a_crash_` and
records its runs with the `tests/tape.rs` of its layer: `scripts/tla.sh`
replays the traces of every test with such a name, and fails if one has
none.

### 4.4 Names

Test names are sentences: `a_committed_batch_survives_a_restart_without_a_checkpoint`.
Run one by a part of its name: `cargo test survives_a_restart`.

## 5. Writing docs

| Rule | Example |
|---|---|
| Simple English, short paragraphs | "A page that was written is never written again in place." |
| A table or a diagram before prose | Most sections of `design.md` |
| Say why, not only what | The "Why" column of the rule tables in `design.md` |
| Give numbers with their conditions | "One run, on one machine" |

Diagrams: `docs/diagrams/*.html` are the sources. `.svg` and `.png` are
exported from them and committed next to the source.

## 6. Good first steps

| Want to | Start with |
|---|---|
| Learn the code | The reading tour in [`code-map.md`](code-map.md) section 4 |
| See the engine run | `cargo run --release --example bench` |
| Add a backend | Implement `Device`; `src/io/file.rs` is the model. The store's tests can then run on it, as `tests/uring.rs` does for io_uring |
| Pick up open work | [`plan-next.md`](plan-next.md), and "partly" or "put off" rows in `plan.md` section 7a |
