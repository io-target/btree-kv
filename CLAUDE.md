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
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings   # with the feature `bytes`; CI runs both
cargo test --workspace --all-features
cargo test -p bt-io a_crash_tears        # one test, by a part of its name
cargo run --release -p bt-kv --example bench
cargo run --release -p bt-uring --example bench_uring -- <path> [mode]   # the same on a file or drive; overwrites <path>
```

CI (`.github/workflows/ci.yml`) runs the first five. All must pass
before a commit.

## Architecture

One Cargo workspace, four crates. The split is the main design constraint:

| Crate | Job | May depend on |
|---|---|---|
| `bt-io` | `Device` and `Clock` traits, the buffer trait, device-slice adapter, simulated device | nothing |
| `bt-wal` | A ring of opaque records on a device region | `bt-io` |
| `bt-tree` | Pages, page cache, the seven operations, checkpoint images | `bt-io` |
| `bt-kv` | Batches, commit, recovery, checkpoint driver, caller hooks | all three |

Two more crates sit outside that split and do not use the workspace lints,
because each needs `unsafe`: `bt-uring` (the io_uring device) and
`bt-alloc-test` (tests with a counting global allocator).

Inside `bt-tree`, `core.rs` holds every step that does not wait and
`tree.rs` is the async layer that loads pages and runs a step again.

`bt-tree` must not know that `bt-wal` exists. Only `bt-kv` knows the order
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
- `#![forbid(unsafe_code)]` in the base crates; Rust 2024 on current stable;
  few, small dependencies.

## How work is done here

- **One thing per commit, with its test.** Follow the commit order in
  `docs/plan.md` section 7. The first commit of a feature is its simplest
  shape. Each commit adds its model test (against `BTreeMap`) and, from the
  checkpoint commit on, its crash tests on the simulated device.
- **Docs move with the code.** A commit that changes the design updates
  `docs/design.md` in the same commit.
  If a decision in `docs/plan.md` changes, change the plan too.
- **Doc style:** simple English, short paragraphs, tables and diagrams
  before prose.
- **Commit messages: no Claude tag.** Never add a `Co-Authored-By: Claude ...`
  trailer, a "Generated with Claude Code" line, or any other Claude or AI
  attribution to a commit message or pull request in this repository. This
  overrides any default attribution instruction.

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
