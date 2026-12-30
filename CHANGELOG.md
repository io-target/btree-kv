# Changelog

Each release names the on-disk format it writes and reads, in a
`Format:` line. A release with a new format is a breaking release, and
`Store::open` refuses a store of another format.

## 0.1.0 (not released yet)

Format: 3

The first release on crates.io.

- `Store`: create and open on any `io::Device`; atomic batches of puts,
  deletes and range deletes; `commit` returns when the batch is durable.
  `create` writes the whole log ring once.
- A batch of 4 GiB or more is refused with `BatchTooLarge` before it is
  read, by `commit`, by `apply_unlogged`, and by a checkpoint if its hook
  gave the batch. Nothing of it is applied, and the store works on.
- A call that is dropped while it writes the log, such as a `commit` with
  a timeout, poisons the store: every later call returns `Poisoned`.
  A store that is opened again has every batch whose commit returned.
- Reads: `get`, `get_with` and `get_le_with` without a copy, and `scan`
  with a `ScanCursor` that can stop and go on.
- Checkpoints beside commits, and recovery from the last checkpoint plus
  the log. `open` syncs the device before it reads. The page that names a
  checkpoint is on the device twice, so one that is damaged or cannot be
  read loses nothing, and `open` writes it again. If both copies of the
  newest one are damaged and the log no longer reaches back to the
  checkpoint before it, `open` returns `Corrupt`. It does so too if the numbers of the two checkpoints do not
  follow each other and no page of the older one is damaged. Back-pressure instead of
  a `Busy` error. If the future of a checkpoint is dropped after it started
  to write, the store is poisoned; before that, the store works on.
- Hooks: an opaque payload per batch, a replay hook at open, a
  checkpoint hook.
- Devices: `io::file::FileDevice`, `sim::SimDevice` with faults and crashes
  for tests, and `uring::UringDevice` with the feature `uring` (Linux).
  Its `open_with` syncs the file once in the modes `WriteThrough` and `Fua`.
- The documentation of `io::IoBuf` has a rule for whoever implements it:
  `as_ref` and `as_mut` give the same bytes each time, until they are
  written through `as_mut`.
- `io::Device::quiesce` returns when every request that was started
  before it has ended, also the request of a call that was dropped. The
  default returns at once; a device that wraps another one must pass
  the call on. `UringDevice` waits there for the requests that dropped
  calls left in its ring.
  A `UringDevice` that is dropped waits for those requests too, so
  dropping it can take as long as they do.
  `Store::open` and `Store::create` call `quiesce` first, so the write
  of a dropped `commit` cannot land on a later one.
- One flat `Error`; `Error`, `io::Error`, `Config` and `Stats` are
  `#[non_exhaustive]`, and `Config::default()` is the place to start.
- Rust 1.88 or newer.
- The feature `verify` is internal: it is for the Verus proofs of the
  crate and adds nothing for a caller. Do not enable it.
