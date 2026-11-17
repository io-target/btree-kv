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

## 2. `bt-tree`: the page

A page is one block-aligned image. The bytes in memory are the bytes on
the device. The default size is 8 KiB; 4 to 32 KiB is allowed.

```
 0        4       6     7      8       10      12       14     16      24          32
 +--------+-------+-----+------+-------+-------+--------+------+-------+-----------+
 | crc    | magic | ver | kind | level | nslots| heap_lo| frag | lsn   | self_addr |
 +--------+-------+-----+------+-------+-------+--------+------+-------+-----------+
 32
 +---------------------+ ... free gap ... +------------------------------------+
 | slots[nslots] u16 ->|                  |<- heap: entries, grows down         |
 +---------------------+                  +------------------------------------+

 leaf entry:      klen u16 | vlen u16 | key | value
 interior entry:  klen u16 | key | child addr u64 | child crc u32
```

| Point | Rule |
|---|---|
| Order | Slots are sorted by key. Search is a binary search over the slots |
| Interior entry `i` | Leads to the child that holds every key from its own key up to the key of entry `i + 1`. Entry 0 also takes every smaller key |
| Child reference | The child's address and the checksum its image must have |
| Limits | Key up to 1/8 of a page. Key plus value up to a quarter page minus 8 bytes, so four entries always fit and a split never fails |
| Free space | A removed entry leaves a hole (`frag`). An insert that needs the hole first moves the entries together |
| Split | The upper half, by bytes, moves to an empty page. Both sides keep at least one entry |
| Seal | Before a page is written: stamp its address and LSN, then set the checksum over bytes 4 to the end |

**Checks on load.** `page::validate` runs on every page read from a
device. It checks the checksum, magic, version, own address, that kind
and level agree, that slots and entries lie inside the page, that keys
are in strict order, and that an interior page is not empty. After it
returns `Ok`, no accessor can panic on that page. A fuzz test damages
pages at random, fixes the checksum, and reads every page that still
passes.

The checksum is CRC-32C, implemented in `bt-io` with a table (no
dependency). It is the simple byte-at-a-time form; a faster one can
replace it without a format change.
