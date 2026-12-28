# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Status

`docs/plan.md` is the agreed design for a generic, async B+tree key-value
engine in Rust. Read it before doing anything: every decision below is
explained there. `docs/design.md` describes what is built so far.

The code follows the commit order in `docs/plan.md` section 7. Section 7a
of the plan lists what is done and what is not. `docs/plan-next.md` plans
the rest, with open questions for the project owner.

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --all-features -- -D warnings   # with the features `bytes` and `uring`; CI runs both
cargo test --workspace --all-features
cargo publish --dry-run                     # packages the crate and builds it from the package; uploads nothing
scripts/verus.sh            # the Verus proofs; checks the Verus release and its Rust first, installs nothing
scripts/tla.sh              # the TLA+ models, with TLC, and the traces of the crash tests of `kv` and `wal` against them; checks Java, the pinned tla2tools.jar and cargo first, installs nothing
scripts/coverage.sh         # writes target/coverage.html: where the contracts are, what the models check, what checks each rule, and what is trusted; reads the source only, needs neither Verus nor Java
cargo test a_crash_tears        # one test, by a part of its name
cargo run --release --example bench
cargo run --release --features uring --example bench_uring -- <path> [mode]   # the same on a file or drive; overwrites <path>
```

CI (`.github/workflows/ci.yml`) runs the first five and
`scripts/coverage.sh`, whose page it keeps as an artifact of the run. All
must pass before a commit; until the change is committed, the dry run needs
`--allow-dirty`.

## Architecture

The engine is one crate, `btree-kv` (the one to publish on crates.io), at
the root of the repository, with one module per layer. The layering is
the main design constraint:

| Module | Job | May name |
|---|---|---|
| `io` | `Device` and `Clock` traits, the buffer trait, device-slice adapter, simulated device | nothing |
| `wal` | A ring of opaque records on a device region | `io` |
| `tree` | Pages, page cache, the seven operations, checkpoint images | `io` |
| `kv` | Batches, commit, recovery, checkpoint driver, caller hooks | all three |
| `uring` | A `Device` on io_uring; only with the feature `uring` (Linux) | `io`; no layer names it |

`tests/layers.rs` fails if a layer names one above it,
also through a re-export at the crate root: `crate::Error` is `kv`'s.

Public: the store's types at the crate root (`Store`, `Config`, `Error`,
...), and the modules `io`, `sim` and `uring`. `kv`, `tree` and `wal` are
private, so an item one layer needs from another is `pub(crate)` or `pub`
inside a private module, never a promise to callers.

`uring` is the one module with `unsafe`. Without the feature, `lib.rs`
forbids `unsafe` in the whole crate; with it, `unsafe` is denied
everywhere else. Its tests run only in the `--all-features` commands.

One integration test allows `unsafe`: `tests/budget.rs`, the allocation
budget, because a counting global allocator needs it. Each file in
`tests/` is a program of its own, so the allocator counts only that test.

Inside `tree`, `core.rs` holds every step that does not wait and
`tree.rs` is the async layer that loads pages and runs a step again.

`tree` must not know that `wal` exists. Only `kv` knows the order
in which the tree and the log are written.

## Rules that span the whole code base

These come from `docs/plan.md` and must hold in every commit:

- **No change spans an `.await`.** An operation loads every page it needs
  first (awaiting is allowed), then changes the tree in one step with no
  `.await` inside. The tree is consistent at every `.await`. Tree state sits
  behind one wrapper type (a `RefCell` today); never hold a borrow across an
  `.await`.
- **Visible before durable.** A batch is applied to pages in memory, then
  logged. `commit().await` returns when the WAL record is durable. Apply
  order = LSN order = WAL order = replay order.
- **The device owns its buffers.** `Device::Buf` is an associated type;
  buffers go into `read_at`/`write_at` by value and come back with the
  result. The page cache holds `D::Buf` directly.
- **Zero-copy budget.** Reads and device traffic copy nothing. A written key
  or value is copied three times: once into its batch, which is encoded once,
  in WAL record format, and from there into its page and into the WAL buffer.
  Counting-allocator tests guard this.
- **No runtime dependency.** The engine is generic over `Device` and `Clock`
  (no `dyn`), never spawns a task or thread, and exposes `run()` for the
  caller to spawn. No tokio, glommio or monoio types in public APIs.
- **Nothing read from the device may panic.** A bad page returns `Corrupt`
  for that operation; a failed write or broken internal rule poisons the
  store.
- **Keep sharing possible later.** One tree per thread today. Pages are
  reached through a handle, and no thread-bound types (`Rc`, ...) appear in
  public signatures.
- `#![forbid(unsafe_code)]` in `btree-kv` without the feature `uring`, and
  `unsafe` only in the `uring` module with it; its examples and integration
  tests forbid it too, all but `tests/budget.rs`. Rust 2024, and
  `rust-version` (1.88) must still build it; few, small dependencies.

## How work is done here

- **One thing per commit, with its test.** Follow the commit order in
  `docs/plan.md` section 7. The first commit of a feature is its simplest
  shape. Each commit adds its model test (against `BTreeMap`) and, from the
  checkpoint commit on, its crash tests on the simulated device.
- **`docs/design.md` is not changed in each commit.** A commit that changes
  the design leaves it alone; it catches up in a docs commit of its own.
  If a decision in `docs/plan.md` changes, change the plan too.
  `docs/contributing.md` changes only when the way of working changes
  (a command, a tool, a CI step), not for a feature or a proof.
- **`docs/coverage.md`** says what checks each rule. A PR that adds a proof
  or a model rule for one of its rows changes the table in a docs commit of
  its own, as for `docs/design.md`. A commit that renames or removes what a
  row names changes the row at once, or `cargo test` fails.
- **Doc style:** simple English, short paragraphs, tables and diagrams
  before prose.
- **`README.md` is the crate docs** (`lib.rs` includes it), on GitHub,
  crates.io and docs.rs. Its example is a doctest, and its links are
  absolute. **`CHANGELOG.md`** gets a line for each change a caller
  sees. A change to the on-disk format bumps `SB_VERSION`, says so in
  the changelog, and makes the next release a breaking one with a new
  `Format:` line.
- **Commit messages: no Claude tag.** Never add a `Co-Authored-By: Claude ...`
  trailer, a "Generated with Claude Code" line, or any other Claude or AI
  attribution to a commit message or pull request in this repository. This
  overrides any default attribution instruction.

## Verus proofs

Verification with Verus starts with issue #5; nothing is set up before it.
It lives behind the Cargo feature `verify`, and a normal build must not see it.

**Keep the source clean.** A reader who does not know Verus must be able
to skip it. All proof text goes to a proof file, except the least that
Verus needs at the code:

| Part | Where it goes |
|---|---|
| Contract of a function (`requires`, `ensures`) | One attribute line on the function, `#[cfg_attr(feature = "verify", verus_spec(...))]`, that calls a named spec function. The text of the contract is in the proof file |
| Loop invariants and hints inside a body | The last resort. One line that names a spec function or calls a lemma, behind `cfg(feature = "verify")`; an attribute on a loop goes behind `cfg(verus_only)`, because stable Rust refuses it. First try a contract on a helper, or a simpler body |
| Spec functions, invariants, lemmas | A file of their own next to the code (`src/tree/alloc/proof.rs`), declared `#[cfg(feature = "verify")] mod proof;` |
| Trusted contracts for `std` and other crates (`assume_specification`) | One file per layer, so what is trusted is easy to list |

- **No `verus! { }` in a file with shipped code.** Only proof files use the
  macro; `cargo fmt` cannot format it.
- **A rewrite for the prover must be good plain Rust.** It is a commit of
  its own, with no Verus in it, and the tests show that nothing changed.
- **The body Verus proves is the body that ships.** Never use `cfg` to give
  Verus another executable body, and never prove a copy of the code.
  One exception hides code from Verus: the two impls that forward `Device`
  for `&D` and `Rc<D>` sit behind `cfg(not(verus_only))`, because Verus
  panics on them (verus-lang/verus#3455). No body differs. It goes away when
  Verus is fixed.
- **A proof file stays in its layer.** `tree`'s proofs sit in `tree`; there
  is no shared proof module, and `tests/layers.rs` holds for proof files too.
- **A proof adds to the tests.** It does not replace a model or crash test.

## Diagrams

`docs/diagrams/*.html` are the sources (made with the diagram-design skill,
default palette). `.svg` and `.png` are exported from them and committed
next to the source. The skill's PNG exporter needs Playwright; without it,
export the SVG with the skill's `scripts/export_svg.py` and render the PNG
with headless Chromium at 2x the SVG's viewBox size.

## Agent skills

### Issue tracker

Issues live in GitHub Issues of `io-target/btree`, through the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context. The glossary is `docs/glossary.md` (no root `GLOSSARY.md`); decisions live in `docs/plan.md` and `docs/design.md`. See `docs/agents/domain.md`.
