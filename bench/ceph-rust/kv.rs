// The benchmark of btree-kv's workload on the key-value interface of one ceph-rust shard (design.md 31.4).
//
// This is not part of the btree-kv package. To use it, in a ceph-rust tree:
//   1. append this file to tools/croit-flashstore-tool/src/bench.rs
//   2. in `bench()` of that file, before `if flag(a, "--cold")`, add:
//          if flag(a, "--kv") {
//              return bench_kv(a);
//          }
//   3. cargo build --release -p croit-flashstore-tool
//   4. croit-flashstore-tool bench --kv [--kv-osd] --dev kernel:/dev/<4K-sector device> --wal-mib 64
// It makes a new store on the device: everything on it is lost.

// ------------------------------------------------------------------ kv: the shard's key-value interface alone

type KvShard = store::shard::Shard<CountDev>;

/// Poll the shard once; count the acks.
fn kv_poll(sh: &mut KvShard, clk: &mut MonoClock, acked: &mut u64) -> Result<(), String> {
    use store::dev::Clock;
    let mut ev = Vec::new();
    sh.poll(clk.now(), &mut ev);
    for e in ev {
        match e {
            store::shard::Event::Acked(_) => *acked += 1,
            store::shard::Event::Failed(f) => return Err(format!("shard failed: {f:?}")),
            _ => {}
        }
    }
    Ok(())
}

fn kv_get(sh: &mut KvShard, clk: &mut MonoClock, acked: &mut u64, k: &[u8], out: &mut Vec<u8>) -> Result<bool, String> {
    loop {
        out.clear();
        match sh.get(k, out) {
            Ok(found) => return Ok(found),
            Err(store::StoreError::Miss) => kv_poll(sh, clk, acked)?,
            Err(e) => return Err(format!("get: {e:?}")),
        }
    }
}

fn kv_key<const N: usize>(kind: u8, id: u64) -> [u8; N] {
    let mut k = [kind; N];
    k[1..9].copy_from_slice(&id.to_be_bytes());
    k
}

fn kv_log_key(group: u64, seq: u64) -> [u8; 34] {
    let mut k = [b'0'; 34];
    k[0] = b'l';
    k[1] = group as u8;
    k[2..10].copy_from_slice(&seq.to_be_bytes());
    k
}

const KV_GROUPS: u64 = 32;

/// One phase: `n` txns, `qd` in flight, then a checkpoint (inside the measured time, as in the btree-kv benchmark).
#[expect(clippy::too_many_arguments)]
fn kv_phase(
    sh: &mut KvShard,
    clk: &mut MonoClock,
    cn: &Counters,
    lba: u64,
    name: &str,
    n: u64,
    qd: u64,
    osd: bool,
    create: bool,
    seqs: &mut [u64],
    pick: &mut dyn FnMut() -> u64,
) -> Result<(), String> {
    use store::state::Op;
    let (l0, loads0) = (cn.wr_lbas.get(), sh.tree_stats().loads);
    let t0 = Instant::now();
    let (mut issued, mut acked, mut payload) = (0u64, 0u64, 0u64);
    let mut pending = None;
    let mut out = Vec::new();
    while acked < n {
        while issued < n && issued - acked < qd {
            let t = match pending.take() {
                Some(t) => t,
                None => {
                    let id = pick();
                    let mut t = store::shard::Txn::new(issued + 1);
                    if osd {
                        let group = id % KV_GROUPS;
                        let h = id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                        let name = kv_key::<88>(b'n', h ^ (h >> 29));
                        let (node, ext, stat) = (kv_key::<11>(b'o', id), kv_key::<17>(b'x', id), kv_key::<10>(b'p', group));
                        let found = kv_get(sh, clk, &mut acked, &name, &mut out)?;
                        assert_eq!(found, !create);
                        kv_get(sh, clk, &mut acked, &stat, &mut out)?;
                        for _ in 0..2 {
                            kv_get(sh, clk, &mut acked, &node, &mut out)?;
                            kv_get(sh, clk, &mut acked, &ext, &mut out)?;
                        }
                        t.ops.push(Op::Put(node.to_vec(), vec![b'o'; 251]));
                        t.ops.push(Op::Put(ext.to_vec(), vec![b'x'; 33]));
                        if create {
                            t.ops.push(Op::Put(name.to_vec(), id.to_be_bytes().to_vec()));
                            t.ops.push(Op::Put(kv_key::<15>(b'q', group).to_vec(), vec![b'q'; 29]));
                            t.ops.push(Op::Put(stat.to_vec(), vec![b'p'; 13]));
                        } else {
                            let seq = seqs[group as usize];
                            seqs[group as usize] += 1;
                            t.ops.push(Op::Put(kv_log_key(group, seq).to_vec(), vec![b'l'; 181]));
                            if seq >= 300 {
                                t.ops.push(Op::Del(kv_log_key(group, seq - 300).to_vec()));
                            }
                        }
                    } else {
                        for kind in *b"aeo" {
                            t.ops.push(Op::Put(kv_key::<9>(kind, id).to_vec(), vec![kind; 200]));
                        }
                    }
                    for op in &t.ops {
                        payload += match op {
                            Op::Put(k, v) => (k.len() + v.len()) as u64,
                            Op::Del(k) => k.len() as u64,
                            _ => 0,
                        };
                    }
                    t
                }
            };
            match sh.submit(t) {
                Ok(_) => issued += 1,
                Err((store::StoreError::Busy | store::StoreError::Miss | store::StoreError::WalFull, back)) => {
                    pending = Some(back);
                    break;
                }
                Err((e, _)) => return Err(format!("submit: {e:?}")),
            }
        }
        kv_poll(sh, clk, &mut acked)?;
    }
    let commits = t0.elapsed().as_secs_f64();
    let want = sh.next_lsn() - 1;
    while sh.ckpt_lsn() < want || sh.ckpt_active() || sh.ckpt_starting() {
        sh.request_checkpoint();
        kv_poll(sh, clk, &mut acked)?;
    }
    let secs = t0.elapsed().as_secs_f64();
    println!(
        "kv {name:<10} txns={n} txns/s={:.0} (commits alone {:.0}) keys+values B/txn={} device B/txn={} page loads/txn={:.2} checkpoints={}",
        n as f64 / secs,
        n as f64 / commits,
        payload / n,
        (cn.wr_lbas.get() - l0) * lba / n,
        (sh.tree_stats().loads - loads0) as f64 / n as f64,
        sh.stats.checkpoints,
    );
    Ok(())
}

/// `bench --kv`: the workload of the btree-kv benchmark on ONE shard's key-value interface (`Shard::submit` of `Op::Put` /
/// `Op::Del`, `Shard::get`, `Shard::poll`): tree, WAL and checkpoints, no object layer. `--nobj` (200000) objects are
/// created (3 puts of 200 B values per txn), then `--updates` (200000) txns hit uniform objects, then as many skewed
/// ones; `--qd` (64) in flight; then the same with a cache of a quarter of the tree. `--kv-osd`: a txn shaped like a
/// metadata-only OSD txn instead (6 gets, 3 puts, 1 delete; sizes as traced from `--cold --no-data`).
fn bench_kv(a: &[String]) -> Result<(), String> {
    let nobj = num(a, "--nobj", 200_000)?;
    let updates = num(a, "--updates", 200_000)?;
    let qd = num(a, "--qd", 64)?;
    let osd = flag(a, "--kv-osd");
    let big = num(a, "--cache-pages", 65536)? as usize;
    let mut ctrl = open_ctrl(a, true)?;
    let mut quarter = 0usize;
    for round in 0..2 {
        let cn = Rc::new(Counters::default());
        let (c, st) = make_store(a, ctrl, &cn)?;
        ctrl = c;
        drop(st);
        let lba = ctrl.geometry().lba_size as u64;
        let mut clk = MonoClock::default();
        let mount = |cache: usize, clk: &mut MonoClock| -> Result<KvShard, String> {
            let mut d0 = ctrl.open_queue()?;
            let (sb, dirs) = store::layout::read_super(&mut d0, clk).map_err(|e| format!("superblock: {e:?}"))?;
            let mut cfg = bench_cfg().shard;
            cfg.cache_pages = cache;
            let dev = CountDev { d: d0, c: cn.clone() };
            store::shard::Shard::mount(dev, clk, &sb, &dirs[0], cfg, false)
                .map(|x| x.0)
                .map_err(|e| format!("mount: {e:?}"))
        };
        let mut seqs = vec![0u64; KV_GROUPS as usize];
        let mut rng = Rng::new(7);
        let mut sh = mount(big, &mut clk)?;
        let mut next = 0u64;
        kv_phase(&mut sh, &mut clk, &cn, lba, "create", nobj, qd, osd, true, &mut seqs, &mut || {
            next += 1;
            next - 1
        })?;
        let pages = sh.mem().tree.pages as usize;
        if round == 0 {
            quarter = (pages / 4).max(64);
        }
        drop(sh);
        let cache = if round == 0 { big } else { quarter };
        println!("kv cache {cache} pages (tree in memory after create: {pages} pages)");
        let mut sh = mount(cache, &mut clk)?;
        kv_phase(&mut sh, &mut clk, &cn, lba, "uniform", updates, qd, osd, false, &mut seqs, &mut || rng.below(nobj))?;
        kv_phase(&mut sh, &mut clk, &cn, lba, "skewed", updates, qd, osd, false, &mut seqs, &mut || {
            ((rng.below(1 << 20) as f64 / (1u64 << 20) as f64).powi(8) * nobj as f64) as u64 % nobj
        })?;
    }
    Ok(())
}
