# btree-kv

An embedded, async key-value store: a copy-on-write B+tree with a
write-ahead log. It is generic over the device and the clock, never
spawns a task or a thread, and leaves the runtime to the caller.

| Area | What is there |
|---|---|
| Writes | Atomic batches of puts, deletes and range deletes. A commit returns when its log record is durable |
| Reads | `get`, `get_with` (zero copy), `get_le_with` (predecessor), `scan` with a cursor that can stop and go on |
| Memory | A bounded page cache; a read of a page in memory allocates nothing |
| Recovery | The last checkpoint, then the log. A crash at any write leaves the old state or the new one |
| Devices | Your own (the trait `io::Device`), a plain file, a simulated device for tests, io_uring on Linux |

```toml
[dependencies]
btree-kv = "0.1"
```

## A first program

On the simulated device, which is memory: no runtime and no file.

```rust
use btree_kv::sim::{SimDevice, block_on};
use btree_kv::{Config, Store};
use std::rc::Rc;

fn main() -> btree_kv::Result<()> {
    // 64 MiB of 4 KiB blocks. Any `Device + Clone` works here.
    let dev = Rc::new(SimDevice::new(4096, 16384, 0));
    let cfg = Config::default();

    block_on(async {
        let store = Store::create(dev.clone(), cfg).await?;
        let mut b = store.batch(b"");
        b.put(b"fruit/apple", b"red");
        b.put(b"fruit/cherry", b"dark red");
        store.commit(b).await?; // returns when durable

        // zero copy: the closure sees the value where it lies in the page
        assert_eq!(store.get_with(b"fruit/apple", |v| v.len()).await?, Some(3));
        Ok::<_, btree_kv::Error>(())
    })?;

    // a restart: open the device again, and the log is replayed
    block_on(async {
        let store = Store::open(dev, cfg, |_lsn, _payload| {}).await?;
        assert_eq!(store.get(b"fruit/cherry").await?.as_deref(), Some(&b"dark red"[..]));
        Ok(())
    })
}
```

## Features

| Feature | What it adds |
|---|---|
| `uring` | `uring::UringDevice`: files and drives through io_uring, with direct I/O, FUA and registered buffers (Linux) |
| `bytes` | Device buffers to and from `bytes::Bytes` without a copy |

Without `uring` the crate forbids `unsafe` code. With it, `unsafe` is
in the one module that hands buffers to the kernel.

## Versions

| Rule | |
|---|---|
| On-disk format | Has its own version. Each release names it in the [changelog]: 0.1 writes and reads format 3 |
| A new format | Is a breaking release (0.x to 0.(x+1) before 1.0). `Store::open` refuses a store of another format |
| Rust | 1.88 or newer. A minor release may raise it |

## Documentation

| Read | For |
|---|---|
| [Getting started] | Build, a longer first program, the API in one table, configuration, a real drive |
| [Architecture] | The layers and how a write and a read go through them |
| [Design] | Every decision, with the reason and its test |
| [Disk format] | The bytes of every page and log record |

## License

MIT or Apache-2.0, at your option.

[changelog]: https://github.com/io-target/btree/blob/main/CHANGELOG.md
[Getting started]: https://github.com/io-target/btree/blob/main/docs/getting-started.md
[Architecture]: https://github.com/io-target/btree/blob/main/docs/architecture.md
[Design]: https://github.com/io-target/btree/blob/main/docs/design.md
[Disk format]: https://github.com/io-target/btree/blob/main/docs/disk-format.md
