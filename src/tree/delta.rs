//! Leaf deltas, the formats: the changes of one leaf, and the page that holds the changes of many leaves.
//!
//! ```text
//! changes:      put: 1 | klen u16 | vlen u16 | key | value        delete: 2 | klen u16 | key
//!
//! delta page:   0 crc u32 (of bytes 4..) | 4 magic u32 | 8 self addr u64 | 16 entries u32 | 20 bytes u32 | 24 entries
//! entry:        base addr u64 | base crc u32 | base checkpoint u64 | len u32 | changes
//!               (the top bit of len: this entry restarts the chain; earlier entries of that base are void)
//! ```
//!
//! An entry belongs to exactly one version of a leaf, its *base*: the page at that address, with that checksum, written
//! by that checkpoint. A delta page is written once and never appended to.
//!

use crate::io::crc32c;
use crate::tree::meta::{put_u32, put_u64, u32_at, u64_at};
use crate::tree::page::{self, ChildRef};
#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
mod proof;

#[cfg_attr(feature = "verify", verus_verify)]
const MAGIC: u32 = 0x5044_5442; // "BTDP"
#[cfg_attr(feature = "verify", verus_verify)]
const HDR: usize = 24;
#[cfg_attr(feature = "verify", verus_verify)]
const ENTRY_HDR: usize = 24;
#[cfg_attr(feature = "verify", verus_verify)]
const RESTART: u32 = 1 << 31;
#[cfg_attr(feature = "verify", verus_verify)]
const PUT: u8 = 1;
#[cfg_attr(feature = "verify", verus_verify)]
const DEL: u8 = 2;

/// Add "set `key` to `val`" to a list of changes.
pub(crate) fn push_put(out: &mut Vec<u8>, key: &[u8], val: &[u8]) {
    out.push(PUT);
    out.extend_from_slice(&(key.len() as u16).to_le_bytes());
    out.extend_from_slice(&(val.len() as u16).to_le_bytes());
    out.extend_from_slice(key);
    out.extend_from_slice(val);
}

/// Add "remove `key`" to a list of changes.
pub(crate) fn push_del(out: &mut Vec<u8>, key: &[u8]) {
    out.push(DEL);
    out.extend_from_slice(&(key.len() as u16).to_le_bytes());
    out.extend_from_slice(key);
}

/// One change: the key, and the value of a put.
type Change<'a> = (&'a [u8], Option<&'a [u8]>);

#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::take_post(old(b)@, final(b)@, n, r)))]
fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = b.split_at_checked(n)?;
    *b = tail;
    Some(head)
}

#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::take_u16_post(old(b)@, final(b)@, r)))]
fn take_u16(b: &mut &[u8]) -> Option<usize> {
    let l = take(b, 2)?;
    Some(usize::from(u16::from_le_bytes([l[0], l[1]])))
}

#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::next_change_post(old(b)@, final(b)@, r)))]
fn next_change<'a>(b: &mut &'a [u8]) -> Option<Change<'a>> {
    match take(b, 1)?[0] {
        PUT => {
            let (klen, vlen) = (take_u16(b)?, take_u16(b)?);
            Some((take(b, klen)?, Some(take(b, vlen)?)))
        }
        DEL => {
            let klen = take_u16(b)?;
            Some((take(b, klen)?, None))
        }
        _ => None,
    }
}

/// Apply a list of changes to the leaf `p`. First every changed key is removed, then the puts are inserted: so the
/// page never holds more than it does at the end, and changes that fit at the end fit on the way. A put of a value as
/// long as the one that is there is written in place in the first pass, and needs no room at all: in a full leaf
/// the other way moves every entry of the page. An error means the changes are damaged or do not fit: the page is
/// then in an unknown state and must not be used.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::apply_pre(old(p)@) ensures proof::apply_post(old(p)@, final(p)@, changes@, r)))]
pub(crate) fn apply(p: &mut [u8], changes: &[u8]) -> Result<(), &'static str> {
    pass(p, changes, false)?;
    pass(p, changes, true)
}

/// One pass of [`apply`] over the changes: the removals, or with `insert` the inserts.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::apply_pre(old(p)@) ensures proof::pass_post(old(p)@, final(p)@, changes@, insert, r)))]
fn pass(p: &mut [u8], changes: &[u8], insert: bool) -> Result<(), &'static str> {
    let mut rest = changes;
    #[cfg_attr(verus_only, verus_spec(invariant proof::pass_inv(old(p)@, p@, changes@, rest@, insert), decreases rest.len()))]
    while !rest.is_empty() {
        #[cfg(feature = "verify")]
        proof!(proof::reads_one(old(p)@, p, changes@, rest@, insert));
        let (key, val) = next_change(&mut rest).ok_or("damaged changes")?;
        if key.len() > page::max_key(p.len()) {
            return Err("a key is too long");
        }
        if matches!(val, Some(val) if key.len() + val.len() > page::max_entry(p.len())) {
            return Err("an entry is too long");
        }
        match (insert, page::search(p, key), val) {
            (false, Ok(i), Some(val)) if page::set_value(p, i, val) => {}
            (false, Ok(i), _) => page::remove(p, i),
            (true, Err(i), Some(val)) => {
                if !page::insert_leaf(p, i, key, val) {
                    return Err("the changes do not fit the page");
                }
            }
            // written in place by the first pass
            (true, Ok(i), Some(val)) if page::value(p, i) == val => {}
            // a key that is put twice in one list: the entry is damaged
            (true, Ok(_), Some(_)) => return Err("a key is changed twice"),
            _ => {}
        }
    }
    Ok(())
}

/// The net effect of several lists of changes, applied in order, as one list: for each key, its last change.
pub(crate) fn merge<'a>(lists: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut last = std::collections::BTreeMap::new();
    for mut rest in lists {
        while let Some((key, val)) = next_change(&mut rest) {
            last.insert(key, val);
        }
    }
    let mut out = Vec::new();
    for (key, val) in last {
        match val {
            Some(val) => push_put(&mut out, key, val),
            None => push_del(&mut out, key),
        }
    }
    out
}

/// The changes of one leaf since its base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    /// The leaf version the changes apply to.
    pub base: ChildRef,
    /// The number of the checkpoint that wrote that version.
    pub checkpoint: u64,
    /// The entry holds everything since the base: earlier entries of this base are void. Set when a chain is
    /// written again by cleaning.
    pub restart: bool,
    pub changes: &'a [u8],
}

/// Start a delta page in `p`. Returns the number of bytes in use.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(old(p)) ensures proof::start_post(old(p), final(p), r)))]
pub(crate) fn start(p: &mut [u8]) -> usize {
    p.fill(0);
    put_u32(p, 16, 0); // no entries yet
    HDR
}

/// Bytes in use in a delta page of `psz` bytes after an entry with `len` bytes of changes is added to one with
/// `used` bytes in use. `None`: it does not fit. A checkpoint plans its delta pages with this before it fills them.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::room_post(used, len, psz, r)))]
pub(crate) fn room(used: usize, len: usize, psz: usize) -> Option<usize> {
    let end = used.checked_add(ENTRY_HDR)?.checked_add(len)?;
    if end <= psz { Some(end) } else { None }
}

/// Bytes in use in a delta page without entries.
pub(crate) const EMPTY: usize = HDR;

/// Add an entry to a delta page that has `used` bytes in use. `false`: it does not fit, and the page is unchanged.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::open_page(old(p), *old(used)) ensures proof::append_post(old(p), final(p), *old(used), *final(used), e, r)))]
pub(crate) fn append(p: &mut [u8], used: &mut usize, e: Entry<'_>) -> bool {
    let Some(end) = room(*used, e.changes.len(), p.len()) else {
        return false;
    };
    let at = *used;
    p[at + ENTRY_HDR..end].copy_from_slice(e.changes);
    put_u64(p, at, e.base.addr);
    put_u32(p, at + 8, e.base.crc);
    put_u64(p, at + 12, e.checkpoint);
    put_u32(p, at + 20, e.changes.len() as u32 | if e.restart { RESTART } else { 0 });
    put_u32(p, 16, u32_at(p, 16) + 1);
    *used = end;
    true
}

/// Finish a delta page for writing at `addr`. Returns its checksum.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(old(p)) ensures proof::seal_post(old(p), final(p), addr, used, r)))]
pub(crate) fn seal(p: &mut [u8], addr: u64, used: usize) -> u32 {
    put_u32(p, 4, MAGIC);
    put_u64(p, 8, addr);
    put_u32(p, 20, used as u32);
    let crc = crc32c(0, &p[4..]);
    put_u32(p, 0, crc);
    crc
}

/// The entries of the delta page that `named` names. `None`: the bytes are not that page, or it is damaged.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures proof::entries_post(p, named, r)))]
pub(crate) fn entries(p: &[u8], named: ChildRef) -> Option<Vec<Entry<'_>>> {
    let used = u32_at(p, 20) as usize;
    let ours = u32_at(p, 0) == crc32c(0, &p[4..]) && u32_at(p, 0) == named.crc && u32_at(p, 4) == MAGIC;
    if !ours || u64_at(p, 8) != named.addr || used < HDR || used > p.len() {
        return None;
    }
    let mut out = Vec::new();
    let mut at = HDR;
    #[cfg_attr(verus_only, verus_spec(it => invariant proof::entries_inv(p, used, at, out@, it.index@)))]
    for _ in 0..u32_at(p, 16) {
        if used - at < ENTRY_HDR {
            return None;
        }
        let len = u32_at(p, at + 20);
        let n = (len & !RESTART) as usize;
        if n > used - at - ENTRY_HDR {
            return None;
        }
        let end = at + ENTRY_HDR + n;
        let changes = &p[at + ENTRY_HDR..end];
        // every change must parse: applying an entry later must not meet damaged bytes
        let mut rest = changes;
        #[cfg_attr(verus_only, verus_spec(invariant proof::changes_inv(p, named, changes@, rest@), decreases rest.len()))]
        while !rest.is_empty() {
            next_change(&mut rest)?;
        }
        let base = ChildRef {
            addr: u64_at(p, at),
            crc: u32_at(p, at + 8),
        };
        out.push(Entry {
            base,
            checkpoint: u64_at(p, at + 12),
            restart: len & RESTART != 0,
            changes,
        });
        at = end;
    }
    if at == used { Some(out) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::sim::Rng;
    use std::collections::BTreeMap;

    const PSZ: usize = 4096;

    fn leaf(model: &BTreeMap<Vec<u8>, Vec<u8>>) -> Vec<u8> {
        let mut p = vec![0; PSZ];
        page::init(&mut p, page::LEAF, 0);
        for (i, (k, v)) in model.iter().enumerate() {
            assert!(page::insert_leaf(&mut p, i, k, v));
        }
        p
    }

    fn content(p: &[u8]) -> BTreeMap<Vec<u8>, Vec<u8>> {
        (0..page::nslots(p))
            .map(|i| (page::key(p, i).to_vec(), page::value(p, i).to_vec()))
            .collect()
    }

    #[test]
    fn applying_changes_gives_the_changed_leaf() {
        for seed in 0..50 {
            let mut rng = Rng::new(seed);
            let mut model = BTreeMap::new();
            for _ in 0..20 {
                model.insert(vec![rng.below(40) as u8; 3], rng.bytes_below(100));
            }
            let mut p = leaf(&model);
            let mut changes = Vec::new();
            // the net changes of a few puts and deletes, as a freeze would record them
            let mut touched = BTreeMap::new();
            for _ in 0..8 {
                let k = vec![rng.below(40) as u8; 3];
                if rng.below(3) == 0 {
                    model.remove(&k);
                    touched.insert(k, None);
                } else {
                    let v = rng.bytes_below(100);
                    model.insert(k.clone(), v.clone());
                    touched.insert(k, Some(v));
                }
            }
            for (k, v) in &touched {
                match v {
                    Some(v) => push_put(&mut changes, k, v),
                    None => push_del(&mut changes, k),
                }
            }
            assert_eq!(apply(&mut p, &changes), Ok(()));
            assert_eq!(content(&p), model);
        }
    }

    #[test]
    fn removals_come_first_so_a_full_page_can_swap_and_resize_its_entries() {
        let mut model = BTreeMap::new();
        for k in 0..4u8 {
            model.insert(vec![k], vec![k; 900]);
        }
        let mut p = leaf(&model);
        // the put is listed first, but there is room for it only after the delete
        let mut changes = Vec::new();
        push_put(&mut changes, &[9], &[9; 900]);
        push_del(&mut changes, &[0]);
        assert_eq!(apply(&mut p, &changes), Ok(()));
        assert_eq!(content(&p).keys().cloned().collect::<Vec<_>>(), [[1], [2], [3], [9]]);
        // one value grows and another shrinks: the growing one is listed first, and there is no room for it yet
        let mut model: BTreeMap<_, _> = (2..6u8).map(|k| (vec![k], vec![k; 900])).collect();
        model.insert(vec![1], vec![1; 100]);
        let mut p = leaf(&model);
        assert!(page::free_space(&p) < 800);
        let mut changes = Vec::new();
        push_put(&mut changes, &[1], &[1; 900]);
        push_put(&mut changes, &[2], &[2; 100]);
        assert_eq!(apply(&mut p, &changes), Ok(()));
        assert_eq!(content(&p)[&vec![1u8]].len(), 900);
    }

    #[test]
    fn a_value_of_the_same_length_is_applied_in_place() {
        // a full page: 4 entries of 905 bytes and their slots leave no room for a fifth
        let mut model = BTreeMap::new();
        for k in 0..4u8 {
            model.insert(vec![k], vec![k; 900]);
        }
        let mut p = leaf(&model);
        // a hole that is not at the free end: an insert would have to move the entries to use it
        let mut changes = Vec::new();
        push_del(&mut changes, &[3]);
        apply(&mut p, &changes).unwrap();
        model.remove(&vec![3]);
        let free = page::free_space(&p);
        let image = p.clone();
        let mut changes = Vec::new();
        push_put(&mut changes, &[0], &[7; 900]);
        push_put(&mut changes, &[2], &[8; 900]);
        apply(&mut p, &changes).unwrap();
        model.insert(vec![0], vec![7; 900]);
        model.insert(vec![2], vec![8; 900]);
        assert_eq!(content(&p), model);
        assert_eq!(page::free_space(&p), free);
        // nothing moved: only the bytes of the two values differ
        let differ = p.iter().zip(&image).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 1800);
        // the same key twice with different values is still found as damage
        let mut changes = Vec::new();
        push_put(&mut changes, &[1], &[5; 900]);
        push_put(&mut changes, &[1], &[6; 900]);
        assert_eq!(apply(&mut p, &changes), Err("a key is changed twice"));
    }

    #[test]
    fn changes_that_do_not_fit_or_are_damaged_are_an_error_not_a_panic() {
        let mut model = BTreeMap::new();
        for k in 0..4u8 {
            model.insert(vec![k], vec![k; 900]);
        }
        let mut changes = Vec::new();
        push_put(&mut changes, &[9], &[9; 900]);
        assert_eq!(
            apply(&mut leaf(&model), &changes),
            Err("the changes do not fit the page")
        );
        let mut rng = Rng::new(1);
        push_del(&mut changes, &[1]);
        push_put(&mut changes, &[2], b"new");
        for _ in 0..3000 {
            let mut bad = changes.clone();
            let at = rng.below(bad.len() as u64) as usize;
            bad[at] = rng.u64() as u8;
            let _ = apply(&mut leaf(&model), &bad[..rng.below(bad.len() as u64 + 1) as usize]);
        }
    }

    #[test]
    fn a_put_over_the_limit_of_an_entry_is_refused() {
        for (more, result) in [(0, Ok(())), (1, Err("an entry is too long"))] {
            let mut changes = Vec::new();
            push_put(&mut changes, b"key", &vec![0; page::max_entry(PSZ) - 3 + more]);
            assert_eq!(apply(&mut leaf(&BTreeMap::new()), &changes), result);
        }
    }

    #[test]
    fn room_is_the_sum_if_it_fits() {
        assert_eq!(room(EMPTY, PSZ - HDR - ENTRY_HDR, PSZ), Some(PSZ));
        assert_eq!(room(EMPTY, PSZ - HDR - ENTRY_HDR + 1, PSZ), None);
        assert_eq!(room(EMPTY, usize::MAX, usize::MAX), None, "the sum overflows");
    }

    #[test]
    fn a_delta_page_gives_back_its_entries_only_as_the_page_that_was_named() {
        let mut p = vec![0xff; PSZ];
        let mut used = start(&mut p);
        assert_eq!(p, [0; PSZ]);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        push_put(&mut a, b"k", b"v");
        push_del(&mut b, b"gone");
        let first = Entry {
            base: ChildRef { addr: 12, crc: 7 },
            checkpoint: 3,
            restart: false,
            changes: &a,
        };
        let second = Entry {
            base: ChildRef { addr: 31, crc: 8 },
            checkpoint: 5,
            restart: true,
            changes: &b,
        };
        assert!(append(&mut p, &mut used, first) && append(&mut p, &mut used, second));
        let huge = vec![0; PSZ];
        let too_big = Entry {
            changes: &huge,
            ..first
        };
        let before = p.clone();
        assert!(!append(&mut p, &mut used, too_big));
        assert_eq!(p, before);
        let crc = seal(&mut p, 40, used);
        let named = ChildRef { addr: 40, crc };
        assert_eq!(entries(&p, named), Some(vec![first, second]));
        assert_eq!(entries(&p, ChildRef { addr: 41, crc }), None, "another address");
        assert_eq!(
            entries(&p, ChildRef { addr: 40, crc: crc ^ 1 }),
            None,
            "another version"
        );
    }

    #[test]
    fn a_damaged_delta_page_is_refused_without_a_panic() {
        let mut p = vec![0; PSZ];
        let mut used = start(&mut p);
        let mut c = Vec::new();
        push_put(&mut c, b"key", &[1; 50]);
        for addr in 0..20 {
            let e = Entry {
                base: ChildRef { addr, crc: 1 },
                checkpoint: 1,
                restart: false,
                changes: &c,
            };
            assert!(append(&mut p, &mut used, e));
        }
        seal(&mut p, 40, used);
        let mut rng = Rng::new(2);
        for _ in 0..5000 {
            let mut q = p.clone();
            let at = 4 + rng.below(used as u64 - 4) as usize;
            q[at] = rng.u64() as u8;
            // fix the checksum so that the other checks are reached
            let crc = crc32c(0, &q[4..]);
            q[0..4].copy_from_slice(&crc.to_le_bytes());
            let addr = u64::from_le_bytes(q[8..16].try_into().unwrap());
            if let Some(found) = entries(&q, ChildRef { addr, crc }) {
                assert!(found.len() <= 20);
            }
        }
    }

    #[test]
    fn merged_lists_have_the_effect_of_the_lists_in_order() {
        for seed in 0..40 {
            let mut rng = Rng::new(seed);
            let mut model = BTreeMap::new();
            for k in 0..20u8 {
                model.insert(vec![k; 2], vec![k; 40]);
            }
            let (mut one_by_one, mut at_once) = (leaf(&model), leaf(&model));
            let mut lists = Vec::new();
            for _ in 0..4 {
                let mut touched = BTreeMap::new();
                for _ in 0..5 {
                    let k = vec![rng.below(25) as u8; 2];
                    touched.insert(k, (rng.below(3) > 0).then(|| rng.bytes_below(60)));
                }
                let mut list = Vec::new();
                for (k, v) in &touched {
                    match v {
                        Some(v) => push_put(&mut list, k, v),
                        None => push_del(&mut list, k),
                    }
                }
                assert_eq!(apply(&mut one_by_one, &list), Ok(()));
                lists.push(list);
            }
            let merged = merge(lists.iter().map(Vec::as_slice));
            assert_eq!(apply(&mut at_once, &merged), Ok(()));
            assert_eq!(content(&at_once), content(&one_by_one));
        }
    }
}
