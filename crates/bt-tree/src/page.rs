//! The page: one block-aligned image that is the same in memory and on the device.
//!
//! ```text
//! 0  crc u32 (of bytes 4..)   4 magic u16   6 version u8   7 kind u8   8 level u8   9 plen u8
//! 10 nslots u16   12 heap_lo u16   14 frag u16   16 lsn u64   24 self_addr u64
//! 32 prefix[plen] | slots[nslots] u16 ...gap... heap (entries, grows down from the page end)
//!
//! leaf entry:      klen u16 | vlen u16 | key suffix | value
//! interior entry:  klen u16 | key | child addr u64 | child crc u32
//! ```
//!
//! A leaf stores the bytes that all its keys start with once, as its prefix (up to 255 bytes); an entry holds the
//! rest of its key. An interior page has no prefix. A page of version 1 is a page of version 2 without a prefix.
//!
//! Slots are sorted by key. An interior entry `i` leads to the child that holds every key from its own key up to the
//! key of entry `i + 1`; entry 0 also takes every smaller key.
//!
//! Every function takes a byte slice whose length is the page size. Accessors trust the page: a page read from a device
//! must pass [`validate`] first, and after that no accessor can panic on it.

use bt_io::crc32c;
use std::borrow::Cow;
use std::cmp::Ordering;

pub const HDR: usize = 32;
pub const MAGIC: u16 = 0xb7ee;
pub const VERSION: u8 = 2;
/// Longest prefix a leaf stores once.
pub const MAX_PREFIX: usize = 255;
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

fn plen(p: &[u8]) -> usize {
    p[9] as usize
}

/// The bytes every key of the page starts with, stored once.
pub fn prefix(p: &[u8]) -> &[u8] {
    &p[HDR..HDR + plen(p)]
}

/// Where the slot array starts.
fn base(p: &[u8]) -> usize {
    HDR + plen(p)
}

fn slot(p: &[u8], i: usize) -> usize {
    u16_at(p, base(p) + 2 * i)
}

fn entry_len(p: &[u8], off: usize) -> usize {
    let klen = u16_at(p, off);
    if is_leaf(p) {
        4 + klen + u16_at(p, off + 2)
    } else {
        2 + klen + REF_LEN
    }
}

/// The key of entry `i` without the prefix of the page.
pub fn suffix(p: &[u8], i: usize) -> &[u8] {
    let off = slot(p, i);
    let klen = u16_at(p, off);
    let at = off + if is_leaf(p) { 4 } else { 2 };
    &p[at..at + klen]
}

/// The key of entry `i`. It is a copy only if the page has a prefix.
pub fn key(p: &[u8], i: usize) -> Cow<'_, [u8]> {
    match plen(p) {
        0 => Cow::Borrowed(suffix(p, i)),
        _ => Cow::Owned([prefix(p), suffix(p, i)].concat()),
    }
}

/// The key of entry `i`, written to `out`.
pub fn key_into(p: &[u8], i: usize, out: &mut Vec<u8>) {
    out.clear();
    out.extend_from_slice(prefix(p));
    out.extend_from_slice(suffix(p, i));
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

/// The first eight bytes of a key as a number that sorts as the key does; a shorter key is filled with zeros.
///
/// Two keys whose numbers differ compare as their numbers do. Two keys with the same number must be compared in
/// full: they are the same in the first eight bytes, or differ only by zeros at the end.
fn head(k: &[u8]) -> u64 {
    let mut word = [0u8; 8];
    let n = k.len().min(8);
    word[..n].copy_from_slice(&k[..n]);
    u64::from_be_bytes(word)
}

/// Where `k` is (`Ok`) or where it would be inserted (`Err`).
///
/// A binary search. Most steps are decided by one compare of two numbers ([`head`]); only keys that are the same
/// in their first eight bytes are compared as bytes.
pub fn search(p: &[u8], k: &[u8]) -> Result<usize, usize> {
    let pre = prefix(p);
    let Some(k) = k.strip_prefix(pre) else {
        // every key starts with the prefix and `k` does not: it is below all of them or above all of them
        return Err(if k < pre { 0 } else { nslots(p) });
    };
    let (slots, skip) = (base(p), if is_leaf(p) { 4 } else { 2 });
    let want = head(k);
    let (mut lo, mut hi) = (0, nslots(p));
    while lo < hi {
        let mid = (lo + hi) / 2;
        let off = u16_at(p, slots + 2 * mid);
        let (at, klen) = (off + skip, u16_at(p, off));
        // eight bytes from where the key starts, with what lies after a short key set to zero
        let have = match p.get(at..at + 8) {
            Some(bytes) if klen >= 8 => u64::from_be_bytes(bytes.try_into().unwrap()),
            Some(bytes) => u64::from_be_bytes(bytes.try_into().unwrap()) & !(u64::MAX >> (8 * klen)),
            None => head(&p[at..at + klen]),
        };
        let order = match have.cmp(&want) {
            Ordering::Equal => p[at..at + klen].cmp(k),
            order => order,
        };
        match order {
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
    heap_lo(p) - (base(p) + 2 * nslots(p)) + frag(p)
}

/// Bytes in use by the prefix, the entries and their slots.
pub fn used(p: &[u8]) -> usize {
    p.len() - HDR - free_space(p)
}

/// Bytes the page would use without a prefix. Never less than [`used`] with any prefix, for a page with an entry.
pub fn full_used(p: &[u8]) -> usize {
    used(p) - plen(p) + nslots(p) * plen(p)
}

/// Bytes the page would use with a prefix of `q` bytes.
fn used_with(p: &[u8], q: usize) -> usize {
    full_used(p) + q - nslots(p) * q
}

fn lcp(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

/// The longest prefix a leaf can have: what all its keys share, and `extra` too. A page with one key has none.
fn best_prefix(p: &[u8], extra: Option<&[u8]>) -> usize {
    let (n, old) = (nslots(p), plen(p));
    if !is_leaf(p) || n == 0 || n + usize::from(extra.is_some()) < 2 {
        return 0;
    }
    // the keys are sorted: what the first and the last share, all share
    let mut q = old + lcp(suffix(p, 0), suffix(p, n - 1));
    if n == 1 {
        q = old + suffix(p, 0).len();
    }
    if let Some(k) = extra {
        q = q.min(match k.strip_prefix(prefix(p)) {
            Some(rest) => old + lcp(suffix(p, 0), rest),
            None => lcp(prefix(p), k),
        });
    }
    q.min(MAX_PREFIX)
}

/// Write the page again with a prefix of `q` bytes, and with all free space in the gap. Every key must share `q`
/// bytes, and the result must fit: see [`used_with`].
fn rebuild(p: &mut [u8], q: usize) {
    let (n, old) = (nslots(p), plen(p));
    let hdr = if is_leaf(p) { 4 } else { 2 };
    let mut pre = prefix(p).to_vec();
    // bytes of the old prefix that go back into every entry, or bytes of every entry that go into the prefix
    let (back, cut) = (pre[q.min(old)..].to_vec(), q.saturating_sub(old));
    if q > old {
        pre.extend_from_slice(&suffix(p, 0)[..cut]);
    }
    pre.truncate(q);
    let mut heap = Vec::with_capacity(p.len());
    let mut lens = Vec::with_capacity(n);
    for i in 0..n {
        let off = slot(p, i);
        let (len, klen) = (entry_len(p, off), u16_at(p, off));
        let start = heap.len();
        heap.extend_from_slice(&((klen + back.len() - cut) as u16).to_le_bytes());
        heap.extend_from_slice(&p[off + 2..off + hdr]);
        heap.extend_from_slice(&back);
        heap.extend_from_slice(&p[off + hdr + cut..off + len]);
        lens.push(heap.len() - start);
    }
    p[9] = q as u8;
    p[HDR..HDR + q].copy_from_slice(&pre);
    let mut at = p.len();
    let mut from = heap.len();
    for i in (0..n).rev() {
        at -= lens[i];
        from -= lens[i];
        p[at..at + lens[i]].copy_from_slice(&heap[from..from + lens[i]]);
        put_u16(p, HDR + q + 2 * i, at);
    }
    put_u16(p, 12, at);
    put_u16(p, 14, 0);
}

/// Move the entries together so that all free space is in the gap.
fn compact(p: &mut [u8]) {
    rebuild(p, plen(p));
}

/// Make the page empty again.
fn reset(p: &mut [u8]) {
    let end = p.len();
    p[9] = 0;
    put_u16(p, 10, 0);
    put_u16(p, 12, end);
    put_u16(p, 14, 0);
}

/// Make room for an entry of `len` bytes at index `i` and return where its bytes go. `None`: the page is full.
fn open_entry(p: &mut [u8], i: usize, len: usize) -> Option<usize> {
    let n = nslots(p);
    if free_space(p) < len + 2 {
        return None;
    }
    let base = base(p);
    if heap_lo(p) - (base + 2 * n) < len + 2 {
        compact(p);
    }
    let off = heap_lo(p) - len;
    p.copy_within(base + 2 * i..base + 2 * n, base + 2 * i + 2);
    put_u16(p, base + 2 * i, off);
    put_u16(p, 10, n + 1);
    put_u16(p, 12, off);
    Some(off)
}

/// Insert a leaf entry at index `i`. `false`: it does not fit and the page is unchanged.
///
/// "Fit" does not depend on the prefix the page has now: if the entry does not fit as the page is, the page is
/// written again with the longest prefix its keys and `k` share, which is the smallest form it has.
pub fn insert_leaf(p: &mut [u8], i: usize, k: &[u8], v: &[u8]) -> bool {
    debug_assert!(is_leaf(p));
    let old = plen(p);
    let put = |p: &mut [u8], off: usize, k: &[u8]| {
        put_u16(p, off, k.len());
        put_u16(p, off + 2, v.len());
        p[off + 4..off + 4 + k.len()].copy_from_slice(k);
        p[off + 4 + k.len()..off + 4 + k.len() + v.len()].copy_from_slice(v);
    };
    if k.starts_with(prefix(p))
        && let Some(off) = open_entry(p, i, 4 + k.len() - old + v.len())
    {
        put(p, off, &k[old..]);
        return true;
    }
    let q = best_prefix(p, Some(k));
    if q == old || used_with(p, q) + 2 + 4 + k.len() - q + v.len() > p.len() - HDR {
        return false;
    }
    rebuild(p, q);
    let off = open_entry(p, i, 4 + k.len() - q + v.len()).expect("it was counted");
    put(p, off, &k[q..]);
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
    let base = base(p);
    p.copy_within(base + 2 * (i + 1)..base + 2 * n, base + 2 * i);
    put_u16(p, 10, n - 1);
    let f = frag(p);
    put_u16(p, 14, f + len);
    if n == 1 {
        // empty again: take the whole heap back, and forget the prefix
        reset(p);
    }
}

/// Write `v` over the value of leaf entry `i`, if it is as long as the value that is there. `false`: it is not, and
/// the page is unchanged.
///
/// Without this an overwrite is a removal and an insert. The removal leaves a hole, and in a full page the insert
/// must then move every entry to join the free space.
pub fn set_value(p: &mut [u8], i: usize, v: &[u8]) -> bool {
    debug_assert!(is_leaf(p));
    let off = slot(p, i);
    let (klen, vlen) = (u16_at(p, off), u16_at(p, off + 2));
    if vlen != v.len() {
        return false;
    }
    p[off + 4 + klen..off + 4 + klen + vlen].copy_from_slice(v);
    true
}

/// Where to split `p` to make room for the key `k`: the entries from the returned index on move away.
///
/// By bytes in the middle, as a rule. These cases split elsewhere, and one side has much room for the key:
///
/// * A key outside the prefix of the page lies below all its keys or above all of them: the split is at that end.
/// * A key above every key of a leaf: at the end. Keys that come in rising order always meet this case, and with a
///   split in the middle each of their leaves would stay half full for ever.
/// * A key that goes on a run of keys which other keys follow in the same leaf: at its place, if that is in the
///   second half. This is the same rising order, where the run is not the last thing in the leaf. The key goes on a
///   run when it shares at least two bytes more with the key before it than with the key after it. Keys in random
///   order seldom do.
pub fn split_point(p: &[u8], k: &[u8]) -> usize {
    let n = nslots(p);
    if !k.starts_with(prefix(p)) {
        return if k < prefix(p) { 0 } else { n };
    }
    let half = (used(p) - plen(p)) / 2;
    let (mut sum, mut mid) = (0, n - 1);
    for i in 0..n - 1 {
        sum += entry_len(p, slot(p, i)) + 2;
        if sum >= half {
            mid = i + 1;
            break;
        }
    }
    if kind(p) == LEAF {
        let at = search(p, k).unwrap_or_else(|i| i);
        if at == n {
            return n;
        }
        let shared = |a: &[u8], b: &[u8]| a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let k = &k[plen(p)..];
        if at >= mid && at > 0 && shared(suffix(p, at - 1), k) >= shared(k, suffix(p, at)) + 2 {
            return at;
        }
    }
    mid
}

/// Move the entries of `left` from index `at` on into the empty page `right`. Then each page gets the longest prefix
/// its keys share.
pub fn split(left: &mut [u8], right: &mut [u8], at: usize) {
    let (n, q) = (nslots(left), plen(left));
    debug_assert!(nslots(right) == 0 && plen(right) == 0 && kind(left) == kind(right));
    // with the same prefix the entries move as they are
    right[9] = q as u8;
    right[HDR..HDR + q].copy_from_slice(&left[HDR..HDR + q]);
    for i in at..n {
        let off = slot(left, i);
        let len = entry_len(left, off);
        let to = open_entry(right, i - at, len).expect("an empty page takes what a page held");
        right[to..to + len].copy_from_slice(&left[off..off + len]);
    }
    let moved: usize = (at..n).map(|i| entry_len(left, slot(left, i))).sum();
    put_u16(left, 10, at);
    let f = frag(left);
    put_u16(left, 14, f + moved);
    for p in [left, right] {
        match nslots(p) {
            0 => reset(p),
            _ => rebuild(p, best_prefix(p, None)),
        }
    }
}

/// Stamp the page with its address and LSN and set its checksum. Returns the checksum.
pub fn seal(p: &mut [u8], addr: u64, lsn: u64) -> u32 {
    p[6] = VERSION;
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
    if u16_at(p, 4) != MAGIC as usize || !(1..=VERSION).contains(&p[6]) {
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
    if plen(p) > 0 && (!leaf || p[6] == 1) {
        return Err("a prefix where there is none");
    }
    let (n, lo) = (nslots(p), heap_lo(p));
    if base(p) + 2 * n > lo || lo > p.len() || frag(p) > p.len() - lo {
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
        if plen(p) + u16_at(p, off) > max_key(p.len()) || off + entry_len(p, off) > p.len() {
            return Err("an entry is too long");
        }
        let k = suffix(p, i);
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
        assert_eq!(&*key(&p, 1), b"g");
    }

    #[test]
    fn split_moves_the_upper_half() {
        let mut l = leaf();
        for k in 0..40u8 {
            assert!(put(&mut l, &[k], &[k; 80]));
        }
        let all = entries(&l);
        let mut r = leaf();
        let at = split_point(&l, b"");
        split(&mut l, &mut r, at);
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
        let at = split_point(&l, b"");
        split(&mut l, &mut r, at);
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
                if round % 4 == 0 {
                    insert_leaf(&mut p, i, &[b"shared/", &k[..]].concat(), &rng.bytes_below(50));
                } else if is_leaf(&p) {
                    insert_leaf(&mut p, i, &k, &rng.bytes_below(50));
                } else {
                    insert_child(&mut p, i, &k, ChildRef::default());
                }
            }
            if round % 4 == 0 {
                let q = best_prefix(&p, None);
                rebuild(&mut p, q);
                assert!(nslots(&p) == 1 || plen(&p) >= 7);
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
                let mut out = Vec::new();
                for k in [&b"\x05\x05\x05"[..], b"shared/\x05\x05\x05", b"shared", b"zzz"] {
                    let _ = search(&p, k);
                    let _ = split_point(&p, k);
                }
                if nslots(&p) > 0 {
                    key_into(&p, 0, &mut out);
                }
                let _ = (free_space(&p), used(&p), full_used(&p));
            }
        }
    }

    // ---------------------------------------------------------------- the prefix

    /// Keys of a few families with long shared beginnings, and now and then a key of its own.
    fn family_key(rng: &mut Rng) -> Vec<u8> {
        let n = rng.below(40);
        match rng.below(200) {
            0 => format!("{n}").into_bytes(),
            1..=30 => format!("pool/0007/object-{n:04}").into_bytes(),
            _ => format!("pool/0007/object-00{n:02}/attr").into_bytes(),
        }
    }

    #[test]
    fn random_operations_on_keys_with_shared_beginnings_match_a_model() {
        let mut with_prefix = 0;
        for seed in 0..40 {
            let mut rng = Rng::new(seed);
            let mut p = leaf();
            let mut model = std::collections::BTreeMap::new();
            for _ in 0..1500 {
                let k = family_key(&mut rng);
                if rng.below(3) == 0 {
                    if let Ok(i) = search(&p, &k) {
                        remove(&mut p, i);
                    }
                    model.remove(&k);
                } else {
                    let v = rng.bytes_below(150);
                    let old = search(&p, &k).ok().map(|i| value(&p, i).to_vec());
                    if put(&mut p, &k, &v) {
                        model.insert(k, v);
                    } else if let Some(old) = old {
                        assert!(put(&mut p, &k, &old));
                    }
                }
                let want: Vec<_> = model.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                assert_eq!(entries(&p), want);
                // every key shares the prefix, and a search finds each key and no other
                assert!(model.keys().all(|k| k.starts_with(prefix(&p))));
                assert!(model.keys().enumerate().all(|(i, k)| search(&p, k) == Ok(i)));
                for probe in [&b""[..], b"0", b"pool", b"pool/0007/object-0017", b"pool/1", b"zz"] {
                    let at = model.keys().filter(|k| k.as_slice() < probe).count();
                    let found = if model.contains_key(probe) { Ok(at) } else { Err(at) };
                    assert_eq!(search(&p, probe), found);
                }
                assert!(nslots(&p) == 0 || used(&p) <= full_used(&p));
                with_prefix += usize::from(plen(&p) > 0);
            }
            seal(&mut p, 3, 0);
            assert_eq!(validate(&p, 3), Ok(()));
        }
        assert!(with_prefix > 1000, "pages got a prefix: {with_prefix}");
    }

    #[test]
    fn a_leaf_takes_what_fits_with_the_longest_prefix_and_no_more() {
        // 100-byte keys that differ in the last four bytes, with 20-byte values: 126 bytes each without a prefix
        let key = |n: usize| [&[b'k'; 96][..], format!("{n:04}").as_bytes()].concat();
        let mut p = leaf();
        let mut n = 0;
        while insert_leaf(&mut p, n, &key(n), &[7; 20]) {
            n += 1;
        }
        // the keys share 97 bytes ("kkk...0"): an entry takes 4 + 3 + 20 bytes and a slot
        assert_eq!(n, (PSZ - HDR - 97) / 29, "{n} entries");
        assert!(n > 4 * (PSZ / 126));
        assert_eq!(prefix(&p), [&[b'k'; 96][..], b"0"].concat());
        // a key from elsewhere needs the prefix gone: it does not fit, and the page is as it was
        let before = p.clone();
        assert!(!insert_leaf(&mut p, 0, b"a", b""));
        assert_eq!(p, before);
        // after some removes it fits, and every key is still there
        for _ in 0..n * 4 / 5 {
            remove(&mut p, 1);
        }
        assert!(insert_leaf(&mut p, 0, b"a", b""));
        assert_eq!(prefix(&p), b"");
        assert_eq!(&*key(0), &*super::key(&p, 1));
        assert_eq!(nslots(&p), n - n * 4 / 5 + 1);
    }

    #[test]
    fn a_key_outside_the_prefix_splits_at_an_end() {
        let key = |n: usize| [&[b'k'; 96][..], format!("{n:04}").as_bytes()].concat();
        let full = || {
            let mut p = leaf();
            let mut n = 0;
            while insert_leaf(&mut p, n, &key(n), &[7; 20]) {
                n += 1;
            }
            (p, n)
        };
        // a key inside the prefix: the middle
        let (mut l, n) = full();
        let at = split_point(&l, &[&key(50)[..], b"x"].concat());
        assert!(at > n / 3 && at < 2 * n / 3);
        let all = entries(&l);
        let mut r = leaf();
        split(&mut l, &mut r, at);
        assert_eq!([entries(&l), entries(&r)].concat(), all);
        assert!(
            prefix(&l).len() >= 97 && prefix(&r).len() >= 97,
            "each half has the prefix of its keys"
        );
        // a key above every key: the right page is empty for it
        let (mut l, n) = full();
        assert_eq!(split_point(&l, b"z"), n);
        let mut r = leaf();
        split(&mut l, &mut r, n);
        assert_eq!((nslots(&l), nslots(&r)), (n, 0));
        assert!(insert_leaf(&mut r, 0, b"z", &[1; 900]));
        // a key below every key: all entries move, the left page is empty for it
        let (mut l, n) = full();
        assert_eq!(split_point(&l, b"a"), 0);
        let mut r = leaf();
        split(&mut l, &mut r, 0);
        assert_eq!((nslots(&l), nslots(&r)), (0, n));
        assert_eq!(entries(&r), all);
        assert!(insert_leaf(&mut l, 0, b"a", &[1; 900]));
        for p in [&mut l, &mut r] {
            seal(p, 9, 0);
            assert_eq!(validate(p, 9), Ok(()));
        }
    }

    #[test]
    fn a_version_1_page_is_read_and_a_prefix_in_it_is_refused() {
        let mut p = leaf();
        put(&mut p, b"a", b"1");
        seal(&mut p, 5, 0);
        let stamp = |p: &mut [u8]| {
            let crc = crc32c(0, &p[4..]);
            p[0..4].copy_from_slice(&crc.to_le_bytes());
        };
        p[6] = 1;
        stamp(&mut p);
        assert_eq!(validate(&p, 5), Ok(()));
        assert_eq!(entries(&p), vec![(b"a".to_vec(), b"1".to_vec())]);
        p[9] = 1;
        stamp(&mut p);
        assert!(validate(&p, 5).is_err());
        p[6] = 3;
        stamp(&mut p);
        assert!(validate(&p, 5).is_err(), "a later version");
    }

    #[test]
    fn a_value_is_written_over_one_of_the_same_length_only() {
        let mut p = vec![0u8; 4096];
        init(&mut p, LEAF, 0);
        assert!(insert_leaf(&mut p, 0, b"key-a", b"one"));
        assert!(insert_leaf(&mut p, 1, b"key-b", b"two"));
        let free = free_space(&p);
        assert!(set_value(&mut p, 0, b"ONE"));
        assert_eq!((value(&p, 0), value(&p, 1)), (&b"ONE"[..], &b"two"[..]));
        assert_eq!(free_space(&p), free);
        assert!(!set_value(&mut p, 0, b"longer"));
        assert!(!set_value(&mut p, 0, b""));
        assert_eq!(value(&p, 0), b"ONE");
    }

    #[test]
    fn a_key_that_goes_on_a_run_splits_the_leaf_at_its_place() {
        // a run of keys "a...", then other keys "e..." in the same leaf
        let mut p = vec![0u8; 4096];
        init(&mut p, LEAF, 0);
        let key = |kind: u8, n: usize| [&[kind][..], &(n as u64).to_be_bytes()].concat();
        let mut n = 0;
        while n < 24 && insert_leaf(&mut p, n, &key(b'a', n), &[7; 100]) {
            n += 1;
        }
        let mut m = 0;
        while insert_leaf(&mut p, n + m, &key(b'e', 2 * m), &[7; 100]) {
            m += 1;
        }
        assert!(n == 24 && m > 4 && m < n);
        // the next key of the run: it opens the right page, and the run stays in the left one
        assert_eq!(split_point(&p, &key(b'a', n)), n);
        // a key among the other keys shares as much with both its neighbours: by bytes in the middle
        let mid = split_point(&p, &key(b'e', 3));
        assert!(mid > (n + m) / 3 && mid < 2 * (n + m) / 3, "{mid} of {}", n + m);
        // a key above every key: the leaf stays as it is
        assert_eq!(split_point(&p, &key(b'e', 2 * m)), n + m);
        // a run in the first half is not reason enough: the right page would be more than half full
        let mut p = vec![0u8; 4096];
        init(&mut p, LEAF, 0);
        for i in 0..4 {
            assert!(insert_leaf(&mut p, i, &key(b'a', i), &[7; 100]));
        }
        let mut m = 0;
        while insert_leaf(&mut p, 4 + m, &key(b'e', m), &[7; 100]) {
            m += 1;
        }
        let at = split_point(&p, &key(b'a', 4));
        assert!(at > (4 + m) / 3 && at < 2 * (4 + m) / 3);
    }

    #[test]
    fn search_agrees_with_a_plain_compare_of_the_keys() {
        // short keys, keys that are the same in eight bytes, zeros at the end, and bytes above 0x7f
        let mut rng = Rng::new(77);
        for round in 0..300 {
            let mut keys = std::collections::BTreeSet::new();
            let alphabet: &[u8] = if round % 2 == 0 {
                &[0, 1, 0xff]
            } else {
                &[0, 0x7f, 0x80, b'a']
            };
            for _ in 0..40 {
                let len = rng.below(13) as usize;
                let key: Vec<u8> = (0..len)
                    .map(|_| alphabet[rng.below(alphabet.len() as u64) as usize])
                    .collect();
                keys.insert(key);
            }
            for is_leaf in [true, false] {
                let mut p = vec![0u8; 4096];
                init(&mut p, if is_leaf { LEAF } else { INTERIOR }, u8::from(!is_leaf));
                for (i, key) in keys.iter().enumerate() {
                    if is_leaf {
                        // the last entry ends at the end of the page: fewer than eight bytes may follow its key
                        assert!(insert_leaf(&mut p, i, key, &[9; 3][..i % 4]));
                    } else {
                        assert!(insert_child(&mut p, i, key, ChildRef { addr: 1, crc: 2 }));
                    }
                }
                let sorted: Vec<&Vec<u8>> = keys.iter().collect();
                for _ in 0..200 {
                    let len = rng.below(13) as usize;
                    let probe: Vec<u8> = (0..len)
                        .map(|_| alphabet[rng.below(alphabet.len() as u64) as usize])
                        .collect();
                    assert_eq!(search(&p, &probe), sorted.binary_search(&&probe), "{probe:?}");
                }
                for (i, key) in sorted.iter().enumerate() {
                    assert_eq!(search(&p, key), Ok(i));
                }
            }
        }
    }
}
