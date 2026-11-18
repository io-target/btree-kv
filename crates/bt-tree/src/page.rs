//! The page: one block-aligned image that is the same in memory and on the device.
//!
//! ```text
//! 0  crc u32 (of bytes 4..)   4 magic u16   6 version u8   7 kind u8   8 level u8   9 reserved
//! 10 nslots u16   12 heap_lo u16   14 frag u16   16 lsn u64   24 self_addr u64
//! 32 slots[nslots] u16 ...gap... heap (entries, grows down from the page end)
//!
//! leaf entry:      klen u16 | vlen u16 | key | value
//! interior entry:  klen u16 | key | child addr u64 | child crc u32
//! ```
//!
//! Slots are sorted by key. An interior entry `i` leads to the child that holds every key from its own key up to the
//! key of entry `i + 1`; entry 0 also takes every smaller key.
//!
//! Every function takes a byte slice whose length is the page size. Accessors trust the page: a page read from a device
//! must pass [`validate`] first, and after that no accessor can panic on it.

use bt_io::crc32c;
use std::cmp::Ordering;

pub const HDR: usize = 32;
pub const MAGIC: u16 = 0xb7ee;
pub const VERSION: u8 = 1;
pub const LEAF: u8 = 1;
pub const INTERIOR: u8 = 2;
/// Bytes of a child reference inside an interior entry.
const REF_LEN: usize = 12;

pub const MIN_PAGE: usize = 4096;
pub const MAX_PAGE: usize = 32768;

/// The address of a child page and the checksum its image must have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChildRef {
    pub addr: u64,
    pub crc: u32,
}

/// Longest key a page of `psz` bytes takes.
pub const fn max_key(psz: usize) -> usize {
    psz / 8
}

/// Longest key plus value a leaf of `psz` bytes takes.
///
/// It is a little under a quarter page so that an insert always fits after one split: the fuller half then holds at
/// most half a page plus one entry, which leaves room for another one.
pub const fn max_entry(psz: usize) -> usize {
    psz / 4 - 32
}

fn u16_at(p: &[u8], at: usize) -> usize {
    u16::from_le_bytes([p[at], p[at + 1]]) as usize
}

fn put_u16(p: &mut [u8], at: usize, v: usize) {
    p[at..at + 2].copy_from_slice(&(v as u16).to_le_bytes());
}

/// Make `p` an empty page.
pub fn init(p: &mut [u8], kind: u8, level: u8) {
    debug_assert!((MIN_PAGE..=MAX_PAGE).contains(&p.len()));
    p.fill(0);
    p[4..6].copy_from_slice(&MAGIC.to_le_bytes());
    p[6] = VERSION;
    p[7] = kind;
    p[8] = level;
    let end = p.len();
    put_u16(p, 12, end);
}

pub fn kind(p: &[u8]) -> u8 {
    p[7]
}

pub fn is_leaf(p: &[u8]) -> bool {
    p[7] == LEAF
}

pub fn level(p: &[u8]) -> u8 {
    p[8]
}

pub fn nslots(p: &[u8]) -> usize {
    u16_at(p, 10)
}

pub fn lsn(p: &[u8]) -> u64 {
    u64::from_le_bytes(p[16..24].try_into().unwrap())
}

pub fn stored_crc(p: &[u8]) -> u32 {
    u32::from_le_bytes(p[0..4].try_into().unwrap())
}

fn heap_lo(p: &[u8]) -> usize {
    u16_at(p, 12)
}

fn frag(p: &[u8]) -> usize {
    u16_at(p, 14)
}

fn slot(p: &[u8], i: usize) -> usize {
    u16_at(p, HDR + 2 * i)
}

fn entry_len(p: &[u8], off: usize) -> usize {
    let klen = u16_at(p, off);
    if is_leaf(p) {
        4 + klen + u16_at(p, off + 2)
    } else {
        2 + klen + REF_LEN
    }
}

/// The key of entry `i`.
pub fn key(p: &[u8], i: usize) -> &[u8] {
    let off = slot(p, i);
    let klen = u16_at(p, off);
    let at = off + if is_leaf(p) { 4 } else { 2 };
    &p[at..at + klen]
}

/// The value of entry `i` of a leaf.
pub fn value(p: &[u8], i: usize) -> &[u8] {
    let off = slot(p, i);
    let (klen, vlen) = (u16_at(p, off), u16_at(p, off + 2));
    &p[off + 4 + klen..off + 4 + klen + vlen]
}

fn child_at(p: &[u8], i: usize) -> usize {
    let off = slot(p, i);
    off + 2 + u16_at(p, off)
}

/// The child reference of entry `i` of an interior page.
pub fn child(p: &[u8], i: usize) -> ChildRef {
    let at = child_at(p, i);
    ChildRef {
        addr: u64::from_le_bytes(p[at..at + 8].try_into().unwrap()),
        crc: u32::from_le_bytes(p[at + 8..at + 12].try_into().unwrap()),
    }
}

pub fn set_child(p: &mut [u8], i: usize, c: ChildRef) {
    let at = child_at(p, i);
    p[at..at + 8].copy_from_slice(&c.addr.to_le_bytes());
    p[at + 8..at + 12].copy_from_slice(&c.crc.to_le_bytes());
}

/// Where `k` is (`Ok`) or where it would be inserted (`Err`).
pub fn search(p: &[u8], k: &[u8]) -> Result<usize, usize> {
    let (mut lo, mut hi) = (0, nslots(p));
    while lo < hi {
        let mid = (lo + hi) / 2;
        match key(p, mid).cmp(k) {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => return Ok(mid),
        }
    }
    Err(lo)
}

/// The entry of an interior page that leads to `k`.
pub fn route(p: &[u8], k: &[u8]) -> usize {
    match search(p, k) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

/// Bytes a new entry may take, its slot included.
pub fn free_space(p: &[u8]) -> usize {
    heap_lo(p) - (HDR + 2 * nslots(p)) + frag(p)
}

/// Bytes in use by entries and their slots.
pub fn used(p: &[u8]) -> usize {
    p.len() - HDR - free_space(p)
}

/// Move the entries together so that all free space is in the gap.
fn compact(p: &mut [u8]) {
    let n = nslots(p);
    let mut heap = Vec::with_capacity(p.len() - heap_lo(p));
    let mut lens = Vec::with_capacity(n);
    for i in 0..n {
        let off = slot(p, i);
        let len = entry_len(p, off);
        heap.extend_from_slice(&p[off..off + len]);
        lens.push(len);
    }
    let mut at = p.len();
    let mut from = heap.len();
    for i in (0..n).rev() {
        at -= lens[i];
        from -= lens[i];
        p[at..at + lens[i]].copy_from_slice(&heap[from..from + lens[i]]);
        put_u16(p, HDR + 2 * i, at);
    }
    put_u16(p, 12, at);
    put_u16(p, 14, 0);
}

/// Make room for an entry of `len` bytes at index `i` and return where its bytes go. `None`: the page is full.
fn open_entry(p: &mut [u8], i: usize, len: usize) -> Option<usize> {
    let n = nslots(p);
    if free_space(p) < len + 2 {
        return None;
    }
    if heap_lo(p) - (HDR + 2 * n) < len + 2 {
        compact(p);
    }
    let off = heap_lo(p) - len;
    p.copy_within(HDR + 2 * i..HDR + 2 * n, HDR + 2 * i + 2);
    put_u16(p, HDR + 2 * i, off);
    put_u16(p, 10, n + 1);
    put_u16(p, 12, off);
    Some(off)
}

/// Insert a leaf entry at index `i`. `false`: it does not fit and the page is unchanged.
pub fn insert_leaf(p: &mut [u8], i: usize, k: &[u8], v: &[u8]) -> bool {
    debug_assert!(is_leaf(p));
    let Some(off) = open_entry(p, i, 4 + k.len() + v.len()) else {
        return false;
    };
    put_u16(p, off, k.len());
    put_u16(p, off + 2, v.len());
    p[off + 4..off + 4 + k.len()].copy_from_slice(k);
    p[off + 4 + k.len()..off + 4 + k.len() + v.len()].copy_from_slice(v);
    true
}

/// Insert an interior entry at index `i`. `false`: it does not fit and the page is unchanged.
pub fn insert_child(p: &mut [u8], i: usize, k: &[u8], c: ChildRef) -> bool {
    debug_assert!(!is_leaf(p));
    let Some(off) = open_entry(p, i, 2 + k.len() + REF_LEN) else {
        return false;
    };
    put_u16(p, off, k.len());
    p[off + 2..off + 2 + k.len()].copy_from_slice(k);
    set_child(p, i, c);
    true
}

/// Remove entry `i`.
pub fn remove(p: &mut [u8], i: usize) {
    let n = nslots(p);
    let len = entry_len(p, slot(p, i));
    p.copy_within(HDR + 2 * (i + 1)..HDR + 2 * n, HDR + 2 * i);
    put_u16(p, 10, n - 1);
    let f = frag(p);
    put_u16(p, 14, f + len);
    if n == 1 {
        // empty again: take the whole heap back
        let end = p.len();
        put_u16(p, 12, end);
        put_u16(p, 14, 0);
    }
}

/// Move the upper half of `left` (by bytes) into the empty page `right`. Both keep at least one entry.
pub fn split(left: &mut [u8], right: &mut [u8]) {
    let n = nslots(left);
    debug_assert!(n >= 2 && nslots(right) == 0 && kind(left) == kind(right));
    let half = used(left) / 2;
    let (mut sum, mut at) = (0, n - 1);
    for i in 0..n - 1 {
        sum += entry_len(left, slot(left, i)) + 2;
        if sum >= half {
            at = i + 1;
            break;
        }
    }
    for i in at..n {
        let off = slot(left, i);
        let len = entry_len(left, off);
        let to = open_entry(right, i - at, len).expect("an empty page takes half a page");
        right[to..to + len].copy_from_slice(&left[off..off + len]);
    }
    let moved: usize = (at..n).map(|i| entry_len(left, slot(left, i))).sum();
    put_u16(left, 10, at);
    let f = frag(left);
    put_u16(left, 14, f + moved);
    compact(left);
}

/// Stamp the page with its address and LSN and set its checksum. Returns the checksum.
pub fn seal(p: &mut [u8], addr: u64, lsn: u64) -> u32 {
    p[16..24].copy_from_slice(&lsn.to_le_bytes());
    p[24..32].copy_from_slice(&addr.to_le_bytes());
    let crc = crc32c(0, &p[4..]);
    p[0..4].copy_from_slice(&crc.to_le_bytes());
    crc
}

/// Check a page that was read from address `addr`. After `Ok`, no accessor of this module can panic on `p`.
pub fn validate(p: &[u8], addr: u64) -> Result<(), &'static str> {
    if !(MIN_PAGE..=MAX_PAGE).contains(&p.len()) {
        return Err("bad page size");
    }
    if stored_crc(p) != crc32c(0, &p[4..]) {
        return Err("checksum mismatch");
    }
    if u16_at(p, 4) != MAGIC as usize || p[6] != VERSION {
        return Err("not a page of this format");
    }
    if u64::from_le_bytes(p[24..32].try_into().unwrap()) != addr {
        return Err("the page belongs to another address");
    }
    let leaf = match (p[7], p[8]) {
        (LEAF, 0) => true,
        (INTERIOR, 1..) => false,
        _ => return Err("kind and level do not agree"),
    };
    let (n, lo) = (nslots(p), heap_lo(p));
    if HDR + 2 * n > lo || lo > p.len() || frag(p) > p.len() {
        return Err("slot array and heap overlap");
    }
    if !leaf && n == 0 {
        return Err("an interior page is empty");
    }
    let min = if leaf { 4 } else { 2 + REF_LEN };
    let mut prev: Option<&[u8]> = None;
    for i in 0..n {
        let off = slot(p, i);
        if off < lo || off + min > p.len() {
            return Err("an entry lies outside the heap");
        }
        if u16_at(p, off) > max_key(p.len()) || off + entry_len(p, off) > p.len() {
            return Err("an entry is too long");
        }
        let k = key(p, i);
        if prev.is_some_and(|prev| prev >= k) {
            return Err("keys are not in order");
        }
        prev = Some(k);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_io::sim::Rng;

    const PSZ: usize = 4096;

    fn leaf() -> Vec<u8> {
        let mut p = vec![0; PSZ];
        init(&mut p, LEAF, 0);
        p
    }

    fn interior() -> Vec<u8> {
        let mut p = vec![0; PSZ];
        init(&mut p, INTERIOR, 1);
        p
    }

    fn put(p: &mut [u8], k: &[u8], v: &[u8]) -> bool {
        match search(p, k) {
            Ok(i) => {
                remove(p, i);
                insert_leaf(p, i, k, v)
            }
            Err(i) => insert_leaf(p, i, k, v),
        }
    }

    fn entries(p: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
        (0..nslots(p))
            .map(|i| (key(p, i).to_vec(), value(p, i).to_vec()))
            .collect()
    }

    #[test]
    fn an_empty_page_has_no_entries_and_all_its_space() {
        let p = leaf();
        assert_eq!(nslots(&p), 0);
        assert_eq!(free_space(&p), PSZ - HDR);
        assert_eq!(search(&p, b"a"), Err(0));
    }

    #[test]
    fn entries_stay_sorted_and_are_found() {
        let mut p = leaf();
        for k in [b"m", b"c", b"x", b"a"] {
            assert!(put(&mut p, k, k));
        }
        let keys: Vec<_> = (0..4).map(|i| key(&p, i).to_vec()).collect();
        assert_eq!(keys, [b"a", b"c", b"m", b"x"]);
        assert_eq!(search(&p, b"m"), Ok(2));
        assert_eq!(search(&p, b"d"), Err(2));
        assert_eq!(value(&p, 2), b"m");
    }

    #[test]
    fn a_full_page_refuses_and_stays_unchanged() {
        let mut p = leaf();
        let v = [7u8; 1000];
        let mut n = 0u8;
        while put(&mut p, &[n], &v) {
            n += 1;
        }
        assert_eq!(n, 4, "four entries of a quarter page fit");
        let before = p.clone();
        assert!(!insert_leaf(&mut p, 0, b"", &v));
        assert_eq!(p, before);
    }

    #[test]
    fn space_freed_by_remove_is_used_again() {
        let mut p = leaf();
        let v = [1u8; 900];
        for k in 0..4u8 {
            assert!(put(&mut p, &[k], &v));
        }
        assert!(!put(&mut p, &[9], &v));
        remove(&mut p, 1);
        assert!(put(&mut p, &[9], &v), "compaction makes the hole usable");
        assert_eq!(nslots(&p), 4);
        for i in 0..4 {
            assert_eq!(value(&p, i), v);
        }
    }

    #[test]
    fn removing_the_last_entry_gives_all_space_back() {
        let mut p = leaf();
        put(&mut p, b"k", &[0; 500]);
        remove(&mut p, 0);
        assert_eq!(free_space(&p), PSZ - HDR);
    }

    #[test]
    fn route_picks_the_child_that_covers_the_key() {
        let mut p = interior();
        for (i, k) in [&b""[..], b"g", b"p"].into_iter().enumerate() {
            let c = ChildRef {
                addr: 10 + i as u64,
                crc: i as u32,
            };
            assert!(insert_child(&mut p, i, k, c));
        }
        assert_eq!(route(&p, b"a"), 0);
        assert_eq!(route(&p, b"g"), 1);
        assert_eq!(route(&p, b"h"), 1);
        assert_eq!(route(&p, b"zz"), 2);
        assert_eq!(child(&p, 1), ChildRef { addr: 11, crc: 1 });
        set_child(&mut p, 1, ChildRef { addr: 99, crc: 5 });
        assert_eq!(child(&p, 1), ChildRef { addr: 99, crc: 5 });
        assert_eq!(key(&p, 1), b"g");
    }

    #[test]
    fn split_moves_the_upper_half() {
        let mut l = leaf();
        for k in 0..40u8 {
            assert!(put(&mut l, &[k], &[k; 80]));
        }
        let all = entries(&l);
        let mut r = leaf();
        split(&mut l, &mut r);
        assert!(nslots(&l) >= 15 && nslots(&r) >= 15, "about half each");
        let mut joined = entries(&l);
        joined.extend(entries(&r));
        assert_eq!(joined, all);
        assert_eq!(frag(&l), 0);
    }

    #[test]
    fn split_of_two_big_entries_leaves_one_on_each_side() {
        let mut l = leaf();
        put(&mut l, b"a", &[0; 1000]);
        put(&mut l, b"b", &[0; 1000]);
        let mut r = leaf();
        split(&mut l, &mut r);
        assert_eq!((nslots(&l), nslots(&r)), (1, 1));
    }

    #[test]
    fn a_sealed_page_validates_at_its_address_only() {
        let mut p = leaf();
        put(&mut p, b"k", b"v");
        let crc = seal(&mut p, 77, 5);
        assert_eq!(stored_crc(&p), crc);
        assert_eq!(lsn(&p), 5);
        assert_eq!(validate(&p, 77), Ok(()));
        assert_eq!(validate(&p, 78), Err("the page belongs to another address"));
        p[100] ^= 1;
        assert_eq!(validate(&p, 77), Err("checksum mismatch"));
    }

    #[test]
    fn validate_refuses_an_empty_interior_page_and_unordered_keys() {
        let mut p = interior();
        seal(&mut p, 1, 0);
        assert_eq!(validate(&p, 1), Err("an interior page is empty"));

        let mut p = leaf();
        put(&mut p, b"a", b"");
        put(&mut p, b"b", b"");
        let (s0, s1) = (slot(&p, 0), slot(&p, 1));
        put_u16(&mut p, HDR, s1);
        put_u16(&mut p, HDR + 2, s0);
        seal(&mut p, 1, 0);
        assert_eq!(validate(&p, 1), Err("keys are not in order"));
    }

    /// Random puts and removes give the same content as a sorted map.
    #[test]
    fn random_operations_match_a_model() {
        for seed in 0..20 {
            let mut rng = Rng::new(seed);
            let mut p = leaf();
            let mut model = std::collections::BTreeMap::new();
            for _ in 0..2000 {
                let (b, len) = (rng.below(60) as u8, 1 + rng.below(3) as usize);
                let k = vec![b; len];
                if rng.below(3) == 0 {
                    if let Ok(i) = search(&p, &k) {
                        remove(&mut p, i);
                    }
                    model.remove(&k);
                } else {
                    let v = rng.bytes_below(120);
                    let old = search(&p, &k).ok().map(|i| value(&p, i).to_vec());
                    if put(&mut p, &k, &v) {
                        model.insert(k, v);
                    } else if let Some(old) = old {
                        // the put removed the old entry and the new one did not fit
                        assert!(put(&mut p, &k, &old));
                    }
                }
                let want: Vec<_> = model.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                assert_eq!(entries(&p), want);
            }
            seal(&mut p, 3, 0);
            assert_eq!(validate(&p, 3), Ok(()));
        }
    }

    /// A page with any bytes changed either fails validation or is safe to read.
    #[test]
    fn a_damaged_page_never_causes_a_panic() {
        let mut rng = Rng::new(7);
        for round in 0..4000 {
            let mut p = if round % 2 == 0 { leaf() } else { interior() };
            for i in 0..1 + rng.below(30) as usize {
                let k = [i as u8; 3];
                if is_leaf(&p) {
                    insert_leaf(&mut p, i, &k, &rng.bytes_below(50));
                } else {
                    insert_child(&mut p, i, &k, ChildRef::default());
                }
            }
            for _ in 0..1 + rng.below(4) {
                // mostly the header and the slot array, where damage matters
                let at = if rng.below(4) == 0 {
                    rng.below(PSZ as u64)
                } else {
                    4 + rng.below(100)
                };
                p[at as usize] = rng.u64() as u8;
            }
            let crc = crc32c(0, &p[4..]);
            p[0..4].copy_from_slice(&crc.to_le_bytes());
            let addr = u64::from_le_bytes(p[24..32].try_into().unwrap());
            if validate(&p, addr).is_ok() {
                for i in 0..nslots(&p) {
                    let _ = key(&p, i);
                    if is_leaf(&p) {
                        let _ = value(&p, i);
                    } else {
                        let _ = child(&p, i);
                    }
                }
                let _ = search(&p, b"\x05\x05\x05");
                let _ = free_space(&p);
            }
        }
    }
}
