# Design

This file describes what is built. It grows with each commit.
[`plan.md`](plan.md) describes what is planned and why.

## 1. `bt-io`: the device and the clock

The engine never opens a file or a drive. It is given a `Device` and a
`Clock`, and the caller decides what stands behind them.

```
 engine code                bt-io                       behind the trait
 -----------                -----                       ----------------
 read_at / write_at  --->   trait Device   <--- impl    SimDevice (tests)
 sync                                                   plain file      (later)
                                                        io_uring        (later)
 now / sleep         --->   trait Clock    <--- impl    SimClock (tests)
```

### 1.1 The traits

| Item | Meaning |
|---|---|
| `Device::Buf` | The device's own buffer type. A backend that must use its own memory can |
| `geometry()` | Block size, number of blocks, largest transfer in blocks |
| `alloc(len)` | A zeroed buffer of `len` bytes |
| `read_at(block, buf)`, `write_at(block, buf)` | The buffer goes in by value and comes back with the result |
| `sync()` | Returns when every completed write is on stable media |
| `Clock::now()` | Time since a fixed origin, as a `Duration`. It never goes back |
| `Clock::sleep(d)` | Returns once `d` has passed |

Rules:

- Offsets and lengths are whole blocks. `Geometry::check` is the one
  place that decides whether a transfer is allowed.
- Every method takes `&self`, so many calls can be in flight.
- The futures need not be `Send`. Nothing in `bt-io` spawns a task.
- `&D` and `Rc<D>` are devices too, so a device can be shared.

### 1.2 `Slice`: one device, several regions

```
 device blocks:   0 ........ 7 | 8 ............................ 63
                  Slice(0, 8)    Slice(8, 56)
                  log            pages
                  sees 0..8      sees 0..56
```

A `Slice` is a range of a device that looks like a device of its own. It
starts at block 0 and refuses any transfer that would leave its range.

### 1.3 The simulated device

`sim::SimDevice` keeps its blocks in memory. It models a write-through
drive: a write that returned `Ok` is durable, and `sync` has nothing to
do.

| Feature | What it does | Used to test |
|---|---|---|
| Every call is pending once | Other tasks get a turn before a call completes | Operations in flight |
| `crash_at_write(n)` | The n-th write is torn and fails; the device is dead from then on | Crash safety |
| `lose_write(n)` | The n-th write reports success and stores nothing | Lost-write detection |
| `flip_byte(block, offset)` | Changes one byte on the media | Checksum checks |
| `restart()` | A working device with the bytes the old one holds | Recovery |
| `stats()` | Counts of reads, writes, syncs and bytes | Write-cost tests |

**How a write is torn.** A block is written whole or not at all. The
blocks of one write may land in any order, so any subset of them can
survive a crash. Each block lands with probability one half, decided by
the device's seed. The same seed tears the same way.

`sim::SimClock` moves only when a test calls `advance`. With auto-advance
on, a sleep jumps time to its own end.

`sim::block_on` runs one future on the calling thread and panics if it
never completes. A real multi-task executor for tests comes with the
commit that puts many operations in flight.
