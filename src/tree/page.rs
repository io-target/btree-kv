//! The page: one block-aligned image that is the same in memory and on the device.
//!
//! | Part | Where | Content |
//! |---|---|---|
//! | Header | the first [`HDR`] bytes | The fields of [`field`] |
//! | Prefix | after the header | The bytes every key of a leaf starts with, kept once |
//! | Slots | after the prefix | One `u16` for each entry, in key order: the offset of the entry |
//! | Gap | between the slots and the heap | Free |
//! | Heap | from `heap` to the end of the page | The entries. A new entry is put right below the lowest one |
//!
//! | Entry of | Bytes, in this order |
//! |---|---|
//! | A leaf | Key length `u16`, value length `u16`, the key without the prefix, the value |
//! | An interior page | Key length `u16`, the whole key, the child: its address `u64` and its checksum `u32` |
//!
//! A leaf stores the bytes that all its keys start with once, as its prefix (up to 255 bytes); an entry holds the
//! rest of its key. An interior page has no prefix. A page of version 1 is a page of version 2 without a prefix.
//!
//! Slots are sorted by key. An interior entry `i` leads to the child that holds every key from its own key up to the
//! key of entry `i + 1`; entry 0 also takes every smaller key.
//!
//! Every function takes a byte slice whose length is the page size. Accessors trust the page: a page read from a device
//! must pass [`validate`] first, and after that no accessor can panic on it.

use crate::io::crc32c;
use std::borrow::Cow;
use std::cmp::Ordering;
#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
pub(super) mod proof;

/// Bytes of the header.
#[cfg_attr(feature = "verify", verus_spec)]
pub const HDR: usize = 32;
/// The bytes `BT`. Every structure of this format starts its magic with them.
#[cfg_attr(feature = "verify", verus_spec)]
pub const MAGIC: u16 = 0x5442;
#[cfg_attr(feature = "verify", verus_spec)]
pub const VERSION: u8 = 2;
/// Longest prefix a leaf stores once.
#[cfg_attr(feature = "verify", verus_spec)]
pub const MAX_PREFIX: usize = 255;
#[cfg_attr(feature = "verify", verus_spec)]
pub const LEAF: u8 = 1;
#[cfg_attr(feature = "verify", verus_spec)]
pub const INTERIOR: u8 = 2;
/// Bytes of one slot.
#[cfg_attr(feature = "verify", verus_spec)]
const SLOT: usize = 2;

/// Where each field of the header is. Numbers are little-endian.
mod field {
    /// `u32`: CRC-32C of every byte after it.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const CRC: usize = 0;
    /// `u16`: [`MAGIC`](super::MAGIC).
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const MAGIC: usize = 4;
    /// `u8`: [`VERSION`](super::VERSION), or 1 for a page written without a prefix.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const VERSION: usize = 6;
    /// `u8`: leaf or interior.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const KIND: usize = 7;
    /// `u8`: 0 for a leaf; an interior page is one above its children.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const LEVEL: usize = 8;
    /// `u8`: bytes of the prefix.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const PREFIX_LEN: usize = 9;
    /// `u16`: number of entries.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const NSLOTS: usize = 10;
    /// `u16`: where the heap starts, which is the offset of the lowest entry.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const HEAP: usize = 12;
    /// `u16`: bytes of the heap that no entry uses.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const HOLES: usize = 14;
    /// `u64`: the number the page was sealed with.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const LSN: usize = 16;
    /// `u64`: the address the page was written to.
    #[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
    pub const ADDR: usize = 24;
}

#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]
pub const MIN_PAGE: usize = 4096;
#[cfg_attr(feature = "verify", verus_spec)]
pub const MAX_PAGE: usize = 32768;

/// The address of a child page and the checksum its image must have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChildRef {
    pub addr: u64,
    pub crc: u32,
}

#[cfg_attr(feature = "verify", verus_verify)]
impl ChildRef {
    /// Bytes of a reference inside an interior entry.
    #[cfg_attr(feature = "verify", verus_spec)]
    const LEN: usize = 12;

    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::holds(b, 0, 12) ensures r == proof::child_in(b@)))]
    fn read(b: &[u8]) -> ChildRef {
        ChildRef {
            addr: u64::from_le_bytes(bytes(b, 0)),
            crc: u32::from_le_bytes(bytes(b, 8)),
        }
    }

    #[cfg_attr(feature = "verify", verus_verify(external))]
    fn write(self, b: &mut [u8]) {
        b[..8].copy_from_slice(&self.addr.to_le_bytes());
        b[8..Self::LEN].copy_from_slice(&self.crc.to_le_bytes());
    }
}

/// Longest key a page of `psz` bytes takes.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::max_key_post(psz, r)))]
pub const fn max_key(psz: usize) -> usize {
    psz / 8
}

/// Longest key plus value a leaf of `psz` bytes takes.
///
/// It is a little under a quarter page so that an insert always fits after one split: the fuller half then holds at
/// most half a page plus one entry, which leaves room for another one.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::max_entry_pre(psz) ensures proof::max_entry_post(psz, r)))]
pub const fn max_entry(psz: usize) -> usize {
    psz / 4 - 32
}

/// `N` bytes of `p` from `at` on.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::holds(p, at, N) ensures proof::bytes_post(p, at, r@)))]
fn bytes<const N: usize>(p: &[u8], at: usize) -> [u8; N] {
    let mut b = [0; N];
    b.copy_from_slice(&p[at..at + N]);
    b
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::holds(p, at, 2) ensures proof::u16_post(p, at, r)))]
fn u16_at(p: &[u8], at: usize) -> usize {
    u16::from_le_bytes(bytes(p, at)) as usize
}

/// `v` as the two bytes a page stores it in.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::le16_post(v, r@)))]
fn le16(v: usize) -> [u8; 2] {
    (v as u16).to_le_bytes()
}

#[cfg_attr(feature = "verify", verus_spec(requires proof::holds(old(p), at, 2) ensures proof::put_u16_post(old(p)@, final(p)@, at, v)))]
fn put_u16(p: &mut [u8], at: usize, v: usize) {
    p[at..at + 2].copy_from_slice(&le16(v));
    #[cfg(feature = "verify")]
    proof!(proof::others_stay(old(p)@, p@, at));
}

/// Write `part` at `at` and return where it ends.
#[cfg_attr(feature = "verify", verus_spec(end => requires proof::holds(old(p), at, part.len()) ensures proof::put_post(old(p)@, final(p)@, at, part@, end)))]
fn put(p: &mut [u8], at: usize, part: &[u8]) -> usize {
    let end = at + part.len();
    p[at..end].copy_from_slice(part);
    #[cfg(feature = "verify")]
    proof!(proof::ranges_stay(old(p)@, p@, at, part@, end));
    end
}

/// The length of a key or of a value, as an entry stores it.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::le16_post(b.len(), r@)))]
fn len16(b: &[u8]) -> [u8; 2] {
    le16(b.len())
}

/// Make `p` an empty page.
pub fn init(p: &mut [u8], kind: u8, level: u8) {
    debug_assert!((MIN_PAGE..=MAX_PAGE).contains(&p.len()));
    p.fill(0);
    p[field::MAGIC..field::MAGIC + 2].copy_from_slice(&MAGIC.to_le_bytes());
    p[field::VERSION] = VERSION;
    p[field::KIND] = kind;
    p[field::LEVEL] = level;
    put_u16(p, field::HEAP, p.len());
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::kind_of(p@)))]
pub fn kind(p: &[u8]) -> u8 {
    p[field::KIND]
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::is_leaf_of(p@)))]
pub fn is_leaf(p: &[u8]) -> bool {
    kind(p) == LEAF
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::level_of(p@)))]
pub fn level(p: &[u8]) -> u8 {
    p[field::LEVEL]
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::nslots_of(p@)))]
pub fn nslots(p: &[u8]) -> usize {
    u16_at(p, field::NSLOTS)
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::lsn_of(p@)))]
pub fn lsn(p: &[u8]) -> u64 {
    u64::from_le_bytes(bytes(p, field::LSN))
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::crc_in(p@)))]
pub fn stored_crc(p: &[u8]) -> u32 {
    u32::from_le_bytes(bytes(p, field::CRC))
}

/// Where the heap starts.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::heap_of(p@)))]
fn heap(p: &[u8]) -> usize {
    u16_at(p, field::HEAP)
}

/// Bytes of the heap that no entry uses.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::holes_of(p@)))]
fn holes(p: &[u8]) -> usize {
    u16_at(p, field::HOLES)
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::prefix_len_of(p@)))]
fn prefix_len(p: &[u8]) -> usize {
    p[field::PREFIX_LEN] as usize
}

/// The bytes every key of the page starts with, stored once.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::prefix_pre(p) ensures r@ == proof::prefix_of(p@)))]
pub fn prefix(p: &[u8]) -> &[u8] {
    &p[HDR..slots_at(p)]
}

/// Where the slot array starts.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::has_header(p) ensures r == proof::slots_at_of(p@)))]
fn slots_at(p: &[u8]) -> usize {
    HDR + prefix_len(p)
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::slot_pre(p, i) ensures r == proof::slot_of(p@, i as int)))]
fn slot(p: &[u8], i: usize) -> usize {
    u16_at(p, slots_at(p) + SLOT * i)
}

/// Free bytes between the slots and the heap.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::gap_pre(p) ensures r == proof::gap_of(p@)))]
fn gap(p: &[u8]) -> usize {
    heap(p) - (slots_at(p) + SLOT * nslots(p))
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::entry_len_pre(p, off) ensures r == proof::entry_len_of(p@, off as int)))]
fn entry_len(p: &[u8], off: usize) -> usize {
    let klen = u16_at(p, off);
    if is_leaf(p) {
        4 + klen + u16_at(p, off + 2)
    } else {
        2 + klen + ChildRef::LEN
    }
}

/// The key of entry `i` without the prefix of the page.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::suffix_pre(p, i) ensures r@ == proof::suffix_of(p@, i as int)))]
pub fn suffix(p: &[u8], i: usize) -> &[u8] {
    let off = slot(p, i);
    let klen = u16_at(p, off);
    let at = off + if is_leaf(p) { 4 } else { 2 };
    &p[at..at + klen]
}

/// The key of entry `i`. It is a copy only if the page has a prefix.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::key_pre(p, i) ensures proof::key_post(p, i, r@)))]
pub fn key(p: &[u8], i: usize) -> Cow<'_, [u8]> {
    match prefix_len(p) {
        0 => Cow::Borrowed(suffix(p, i)),
        _ => Cow::Owned(joined(prefix(p), suffix(p, i))),
    }
}

/// `a` and then `b`, as one vector. Not inlined: with it inside `key`, a loop over `key` took five times as long.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::joined_pre(a, b) ensures r@ == a@ + b@))]
#[inline(never)]
fn joined(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(a.len() + b.len());
    v.extend_from_slice(a);
    v.extend_from_slice(b);
    v
}

/// The key of entry `i`, written to `out`.
#[cfg_attr(feature = "verify", verus_spec(requires proof::key_pre(p, i) ensures proof::key_post(p, i, final(out)@)))]
pub fn key_into(p: &[u8], i: usize, out: &mut Vec<u8>) {
    out.clear();
    out.extend_from_slice(prefix(p));
    out.extend_from_slice(suffix(p, i));
}

/// The value of entry `i` of a leaf.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::value_pre(p, i) ensures r@ == proof::value_of(p@, i as int)))]
pub fn value(p: &[u8], i: usize) -> &[u8] {
    let off = slot(p, i);
    let (klen, vlen) = (u16_at(p, off), u16_at(p, off + 2));
    &p[off + 4 + klen..off + 4 + klen + vlen]
}

#[cfg_attr(feature = "verify", verus_spec(r => requires proof::child_pre(p, i) ensures r == proof::child_at_of(p@, i as int)))]
fn child_at(p: &[u8], i: usize) -> usize {
    let off = slot(p, i);
    off + 2 + u16_at(p, off)
}

/// The child reference of entry `i` of an interior page.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::child_pre(p, i) ensures r == proof::child_of(p@, i as int)))]
pub fn child(p: &[u8], i: usize) -> ChildRef {
    ChildRef::read(&p[child_at(p, i)..])
}

pub fn set_child(p: &mut [u8], i: usize, c: ChildRef) {
    let at = child_at(p, i);
    c.write(&mut p[at..]);
}

/// The first eight bytes of a key as a number that sorts as the key does; a shorter key is filled with zeros.
///
/// Two keys whose numbers differ compare as their numbers do. Two keys with the same number must be compared in
/// full: they are the same in the first eight bytes, or differ only by zeros at the end.
#[cfg_attr(feature = "verify", verus_spec(r => ensures r == proof::head_of(k@)))]
fn head(k: &[u8]) -> u64 {
    #[cfg(feature = "verify")]
    proof!(reveal(crate::tree::trusted::be64));
    let mut word = [0; 8];
    let n = k.len().min(8);
    word[..n].copy_from_slice(&k[..n]);
    u64::from_be_bytes(word)
}

/// What the keys of an interior page start with in common, if `k` starts with it too: the index of the first key that
/// has it, and its length. `(0, 0)`: nothing can be left out of the search.
///
/// The keys are sorted, so what the second and the last share, every key between them shares. The first key is not
/// asked: it is often empty.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::sorted_page(p@) ensures proof::shared_start_post(p, k, r)))]
fn shared_start(p: &[u8], k: &[u8]) -> (usize, usize) {
    let n = nslots(p);
    if n < 3 {
        return (0, 0);
    }
    let second = suffix(p, 1);
    let cut = shared(second, suffix(p, n - 1));
    if cut == 0 || !k.starts_with(&second[..cut]) {
        return (0, 0);
    }
    (1, cut)
}

/// Where `k` is (`Ok`) or where it would be inserted (`Err`).
///
/// A binary search over the slots. Most steps are decided by one compare of two numbers ([`head`]); only keys that
/// are the same in those eight bytes are compared as bytes.
///
/// The numbers decide nothing where the keys start with the same bytes. A leaf stores such bytes once, as its
/// prefix. An interior page stores whole keys, so what its keys share is found here and left out of every step: see
/// [`shared_start`].
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::sorted_page(p@) ensures proof::search_post(p, k, r)))]
pub fn search(p: &[u8], k: &[u8]) -> Result<usize, usize> {
    #[cfg(feature = "verify")]
    proof!(crate::tree::trusted::std_orders_bytes());
    #[cfg(feature = "verify")]
    proof!(proof::search_begins(p@, k@));
    let pre = prefix(p);
    if !k.starts_with(pre) {
        // every key starts with the prefix and `k` does not: it is below all of them or above all of them
        return Err(if k < pre { 0 } else { nslots(p) });
    }
    let k = &k[pre.len()..];
    let leaf = is_leaf(p);
    let (first, cut) = if leaf { (0, 0) } else { shared_start(p, k) };
    let key_at = cut + if leaf { 4 } else { 2 };
    let (whole, k) = (k, &k[cut..]);
    let want = head(k);
    let slots = slots_at(p);
    let (mut lo, mut hi) = (first, nslots(p));
    #[cfg_attr(verus_only, verifier::loop_isolation(false), verus_spec(invariant proof::sorted_around(p@, whole@, first, lo, hi), decreases hi - lo))]
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        #[cfg(feature = "verify")]
        proof!(proof::search_steps(p@, whole@, first, cut, lo, hi, mid));
        let off = u16_at(p, slots + SLOT * mid);
        let (at, len) = (off + key_at, u16_at(p, off) - cut);
        // eight bytes from where the key starts, with what lies after a short key set to zero
        let have = match p.get(at..at + 8) {
            Some(word) if len >= 8 => u64::from_be_bytes(bytes(word, 0)),
            Some(word) => u64::from_be_bytes(bytes(word, 0)) & !(u64::MAX >> (8 * len)),
            None => head(&p[at..at + len]),
        };
        let order = match have.cmp(&want) {
            Ordering::Equal => p[at..at + len].cmp(k),
            decided => decided,
        };
        match order {
            Ordering::Equal => return Ok(mid),
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
        }
    }
    if first == 1 && lo == 1 {
        // below the second key: the first key was left out of the search
        return match whole.cmp(suffix(p, 0)) {
            Ordering::Equal => Ok(0),
            Ordering::Less => Err(0),
            Ordering::Greater => Err(1),
        };
    }
    Err(lo)
}

/// The entry of an interior page that leads to `k`.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::sorted_page(p@) ensures proof::route_post(p, k, r)))]
pub fn route(p: &[u8], k: &[u8]) -> usize {
    match search(p, k) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

/// Bytes a new entry may take, its slot included.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::gap_pre(p) ensures r == proof::free_space_of(p@)))]
pub fn free_space(p: &[u8]) -> usize {
    gap(p) + holes(p)
}

/// Bytes in use by the prefix, the entries and their slots.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::header_ok(p@) ensures r == proof::space_in_use_of(p@)))]
pub fn used(p: &[u8]) -> usize {
    p.len() - HDR - free_space(p)
}

/// Bytes the page would use without a prefix. Never less than [`used`] with any prefix, for a page with an entry.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::header_ok(p@) ensures r == proof::full_used_of(p@)))]
pub fn full_used(p: &[u8]) -> usize {
    #[cfg(feature = "verify")]
    proof!(proof::full_used_fits(p@));
    used(p) - prefix_len(p) + nslots(p) * prefix_len(p)
}

/// Bytes the page would use with a prefix of `q` bytes.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::may_be_prefix(p@, q) ensures proof::used_with_post(p@, q, r)))]
fn used_with(p: &[u8], q: usize) -> usize {
    #[cfg(feature = "verify")]
    proof!(proof::used_with_fits(p@, q));
    full_used(p) + q - nslots(p) * q
}

/// The number of bytes `a` and `b` start with in common.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::shared_post(a@, b@, r)))]
fn shared(a: &[u8], b: &[u8]) -> usize {
    let mut n = 0;
    #[cfg_attr(verus_only, verus_spec(invariant proof::shared_inv(a@, b@, n), decreases a.len() - n))]
    while n < a.len() && n < b.len() && a[n] == b[n] {
        n += 1;
    }
    n
}

/// The longest prefix a leaf can have: what all its keys share, and `extra` too. A page with one key has none.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::whole_page(p@) ensures proof::best_prefix_post(p@, extra, r)))]
fn best_prefix(p: &[u8], extra: Option<&[u8]>) -> usize {
    #[cfg(feature = "verify")]
    proof!(proof::prefix_found(p@));
    let (n, old) = (nslots(p), prefix_len(p));
    if !is_leaf(p) || n == 0 || n == 1 && extra.is_none() {
        return 0;
    }
    // the keys are sorted: what the first and the last share, all share
    let mut q = old + shared(suffix(p, 0), suffix(p, n - 1));
    if n == 1 {
        q = old + suffix(p, 0).len();
    }
    if let Some(k) = extra {
        q = q.min(if k.starts_with(prefix(p)) {
            old + shared(suffix(p, 0), &k[old..])
        } else {
            shared(prefix(p), k)
        });
    }
    q.min(MAX_PREFIX)
}

/// Bytes an entry with the new key `k` may take in a leaf, its slot included: what is free once the prefix is cut to
/// what `k` shares.
pub fn free_space_for(p: &[u8], k: &[u8]) -> usize {
    (p.len() - HDR).saturating_sub(used_with(p, best_prefix(p, Some(k))))
}

/// Write the page again with a prefix of `q` bytes, and with all free space in the gap. Every key must share `q`
/// bytes, and the result must fit: see [`used_with`].
#[cfg_attr(feature = "verify", verus_verify(rlimit(40)))]
#[cfg_attr(feature = "verify", verus_spec(requires proof::rebuild_pre(old(p)@, q) ensures proof::rebuild_post(old(p)@, final(p)@, q)))]
fn rebuild(p: &mut [u8], q: usize) {
    let (n, old) = (nslots(p), prefix_len(p));
    let hdr = if is_leaf(p) { 4 } else { 2 };
    let mut pre = prefix(p).to_vec();
    // bytes of the old prefix that go back into every entry, or bytes of every entry that go into the prefix
    let (back, cut) = (pre[q.min(old)..].to_vec(), q.saturating_sub(old));
    if q > old {
        pre.extend_from_slice(&suffix(p, 0)[..cut]);
    }
    pre.truncate(q);
    let mut heap = Vec::with_capacity(p.len());
    #[cfg_attr(verus_only, verus_spec(invariant proof::packing(p@, q, n, hdr, back@, cut, heap@, i)))]
    for i in 0..n {
        #[cfg(feature = "verify")]
        proof!(proof::packs(p@, q, n, hdr, back@, cut, heap@, i));
        let off = slot(p, i);
        let (len, klen) = (entry_len(p, off), u16_at(p, off));
        heap.extend_from_slice(&le16(klen + back.len() - cut));
        heap.extend_from_slice(&p[off + 2..off + hdr]);
        heap.extend_from_slice(&back);
        heap.extend_from_slice(&p[off + hdr + cut..off + len]);
    }
    p[field::PREFIX_LEN] = q as u8;
    p[HDR..HDR + q].copy_from_slice(&pre);
    let mut at = p.len() - heap.len();
    p[at..].copy_from_slice(&heap);
    put_u16(p, field::HEAP, at);
    put_u16(p, field::HOLES, 0);
    // the entries lie one after the other
    #[cfg_attr(verus_only, verus_spec(invariant proof::placing(vstd::prelude::old(p)@, p@, q, n, hdr, back@, cut, heap@, at, i)))]
    for i in 0..n {
        #[cfg(feature = "verify")]
        proof!(proof::places(vstd::prelude::old(p)@, p@, q, n, hdr, back@, cut, heap@, at, i));
        put_u16(p, HDR + q + SLOT * i, at);
        at += entry_len(p, at);
    }
    #[cfg(feature = "verify")]
    proof!(proof::rebuilt(vstd::prelude::old(p)@, p@, q, n, hdr, back@, cut, heap@, at));
}

/// Make the page empty again: no entry, no prefix, the whole body free.
#[cfg_attr(feature = "verify", verus_spec(requires proof::header_ok(old(p)@) ensures proof::clear_post(old(p)@, final(p)@)))]
fn clear(p: &mut [u8]) {
    p[field::PREFIX_LEN] = 0;
    put_u16(p, field::NSLOTS, 0);
    put_u16(p, field::HEAP, p.len());
    put_u16(p, field::HOLES, 0);
}

/// Make room for an entry of `len` bytes at index `i` and return where its bytes go. `None`: the page is full.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::open_entry_pre(old(p)@, i, len) ensures proof::open_entry_post(old(p)@, final(p)@, i, len, r)))]
fn open_entry(p: &mut [u8], i: usize, len: usize) -> Option<usize> {
    let need = len + SLOT;
    if free_space(p) < need {
        return None;
    }
    if gap(p) < need {
        // the room is there, but a part of it is holes: move the entries together
        #[cfg(feature = "verify")]
        proof!(proof::packed_as_is(p@, proof::nslots_of(p@)));
        rebuild(p, prefix_len(p));
    }
    #[cfg(feature = "verify")]
    proof!(proof::opens(old(p)@, p@, i, len));
    // the entry goes right below the heap; the slots from `i` on make way for its slot
    let off = heap(p) - len;
    let (n, at) = (nslots(p), slots_at(p));
    let (here, end) = (at + SLOT * i, at + SLOT * n);
    p.copy_within(here..end, here + SLOT);
    put_u16(p, here, off);
    put_u16(p, field::NSLOTS, n + 1);
    put_u16(p, field::HEAP, off);
    Some(off)
}

/// Write a leaf entry at `off`: the key `k`, which is without the prefix of the page, and the value `v`.
#[cfg_attr(feature = "verify", verus_spec(requires proof::put_leaf_pre(old(p), off, k, v) ensures proof::leaf_entry_at(old(p)@, final(p)@, off, k@, v@)))]
fn put_leaf(p: &mut [u8], off: usize, k: &[u8], v: &[u8]) {
    let at = put(p, off, &len16(k));
    let at = put(p, at, &len16(v));
    let at = put(p, at, k);
    put(p, at, v);
}

/// Write an interior entry at `off`: the key `k` and the child `c`.
#[cfg_attr(feature = "verify", verus_spec(requires proof::put_child_pre(old(p), off, k) ensures proof::child_entry_at(old(p)@, final(p)@, off, k@, c)))]
fn put_child(p: &mut [u8], off: usize, k: &[u8], c: ChildRef) {
    let (addr, crc) = (c.addr.to_le_bytes(), c.crc.to_le_bytes());
    let at = put(p, off, &len16(k));
    let at = put(p, at, k);
    let end = put(p, at, &addr);
    put(p, end, &crc);
    #[cfg(feature = "verify")]
    proof!(proof::child_put(p@, at as int, addr@, crc@));
}

/// Insert a leaf entry at index `i`. `false`: it does not fit and the page is unchanged.
///
/// "Fit" does not depend on the prefix the page has now: if the entry does not fit as the page is, the page is
/// written again with the longest prefix its keys and `k` share, which is the smallest form it has.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::insert_leaf_pre(old(p)@, i, k@, v@) ensures proof::insert_leaf_post(old(p)@, final(p)@, i, k@, v@, r)))]
pub fn insert_leaf(p: &mut [u8], i: usize, k: &[u8], v: &[u8]) -> bool {
    debug_assert!(is_leaf(p));
    #[cfg(feature = "verify")]
    proof!(proof::leaf_goes_in(vstd::prelude::old(p)@, p@, i, k@, v@));
    let old = prefix_len(p);
    let room = if k.starts_with(prefix(p)) {
        open_entry(p, i, 4 + k.len() - old + v.len())
    } else {
        None
    };
    if let Some(off) = room {
        put_leaf(p, off, &k[old..], v);
        return true;
    }
    let q = best_prefix(p, Some(k));
    if q == old || used_with(p, q) + SLOT + 4 + k.len() - q + v.len() > p.len() - HDR {
        return false;
    }
    rebuild(p, q);
    #[cfg(feature = "verify")]
    proof!(proof::leaf_goes_in(vstd::prelude::old(p)@, p@, i, k@, v@));
    let off = open_entry(p, i, 4 + k.len() - q + v.len()).expect("it was counted");
    put_leaf(p, off, &k[q..], v);
    true
}

/// Insert an interior entry at index `i`. `false`: it does not fit and the page is unchanged.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::insert_child_pre(old(p)@, i, k@) ensures proof::insert_child_post(old(p)@, final(p)@, i, k@, c, r)))]
pub fn insert_child(p: &mut [u8], i: usize, k: &[u8], c: ChildRef) -> bool {
    debug_assert!(!is_leaf(p));
    let Some(off) = open_entry(p, i, 2 + k.len() + ChildRef::LEN) else {
        return false;
    };
    #[cfg(feature = "verify")]
    proof!(proof::child_goes_in(old(p)@, p@, i, off, k@, c));
    put_child(p, off, k, c);
    true
}

/// Remove entry `i`.
///
/// The bytes of the lowest entry of the heap go back to the gap, where the next insert can use them at once. The
/// bytes of any other entry become a hole. An entry that is written again and again with values of other lengths is
/// the lowest each time but the first, so it leaves one hole and no more.
#[cfg_attr(feature = "verify", verus_spec(requires proof::remove_pre(old(p)@, i) ensures proof::remove_post(old(p)@, final(p)@, i)))]
pub fn remove(p: &mut [u8], i: usize) {
    #[cfg(feature = "verify")]
    proof!(proof::removing(p@, i));
    let n = nslots(p);
    if n == 1 {
        return clear(p);
    }
    let off = slot(p, i);
    let len = entry_len(p, off);
    let (here, end) = (slots_at(p) + SLOT * i, slots_at(p) + SLOT * n);
    p.copy_within(here + SLOT..end, here);
    #[cfg(feature = "verify")]
    proof!(proof::header_stays(old(p)@, p@));
    put_u16(p, field::NSLOTS, n - 1);
    if off == heap(p) {
        put_u16(p, field::HEAP, off + len);
    } else {
        put_u16(p, field::HOLES, holes(p) + len);
    }
    #[cfg(feature = "verify")]
    proof!(proof::removed(old(p)@, p@, i));
}

/// Write `v` over the value of leaf entry `i`, if it is as long as the value that is there. `false`: it is not, and
/// the page is unchanged.
///
/// Without this an overwrite is a removal and an insert. The removal leaves a hole, and in a full page the insert
/// must then move every entry to join the free space.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::set_value_pre(old(p)@, i) ensures proof::set_value_post(old(p)@, final(p)@, i, v@, r)))]
pub fn set_value(p: &mut [u8], i: usize, v: &[u8]) -> bool {
    debug_assert!(is_leaf(p));
    let off = slot(p, i);
    let (klen, vlen) = (u16_at(p, off), u16_at(p, off + 2));
    if vlen != v.len() {
        return false;
    }
    p[off + 4 + klen..off + 4 + klen + vlen].copy_from_slice(v);
    #[cfg(feature = "verify")]
    proof!(proof::value_set(old(p)@, p@, i, v@));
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
    let half = (used(p) - prefix_len(p)) / 2;
    let (mut sum, mut mid) = (0, n - 1);
    for i in 0..n - 1 {
        sum += entry_len(p, slot(p, i)) + SLOT;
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
        let k = &k[prefix_len(p)..];
        if at >= mid && at > 0 && shared(suffix(p, at - 1), k) >= shared(k, suffix(p, at)) + 2 {
            return at;
        }
    }
    mid
}

/// Move the entries of `left` from index `at` on into the empty page `right`. Then each page gets the longest prefix
/// its keys share.
#[cfg_attr(feature = "verify", verus_spec(requires proof::split_pre(old(left)@, old(right)@, at) ensures proof::split_post(old(left)@, old(right)@, final(left)@, final(right)@, at)))]
pub fn split(left: &mut [u8], right: &mut [u8], at: usize) {
    let (n, q) = (nslots(left), prefix_len(left));
    debug_assert!(nslots(right) == 0 && prefix_len(right) == 0 && kind(left) == kind(right));
    // with the same prefix the entries move as they are
    right[field::PREFIX_LEN] = q as u8;
    right[HDR..HDR + q].copy_from_slice(&left[HDR..HDR + q]);
    #[cfg(feature = "verify")]
    proof!(proof::split_begins(left@, old(right)@, right@, at));
    let mut moved = 0;
    #[cfg_attr(verus_only, verus_spec(invariant proof::moving(vstd::prelude::old(left)@, left@, vstd::prelude::old(right)@, right@, at, n, moved, i)))]
    for i in at..n {
        #[cfg(feature = "verify")]
        proof!(proof::moves_one(left@, vstd::prelude::old(right)@, right@, at, n, moved, i));
        let off = slot(left, i);
        let len = entry_len(left, off);
        let to = open_entry(right, i - at, len).expect("an empty page takes what a page held");
        right[to..to + len].copy_from_slice(&left[off..off + len]);
        moved += len;
    }
    put_u16(left, field::NSLOTS, at);
    put_u16(left, field::HOLES, holes(left) + moved);
    #[cfg(feature = "verify")]
    proof!(proof::halves(old(left)@, old(right)@, left@, right@, at, n, moved));
    tidy(left);
    tidy(right);
}

/// Give the page the longest prefix its keys share, and put all its free space into the gap.
#[cfg_attr(feature = "verify", verus_spec(requires proof::whole_page(old(p)@) ensures proof::tidy_post(old(p)@, final(p)@)))]
fn tidy(p: &mut [u8]) {
    #[cfg(feature = "verify")]
    proof!(proof::tidy_fits(p@));
    match nslots(p) {
        0 => clear(p),
        _ => rebuild(p, best_prefix(p, None)),
    }
}

/// Stamp the page with its address and LSN and set its checksum. Returns the checksum.
pub fn seal(p: &mut [u8], addr: u64, lsn: u64) -> u32 {
    p[field::VERSION] = VERSION;
    p[field::LSN..field::LSN + 8].copy_from_slice(&lsn.to_le_bytes());
    p[field::ADDR..field::ADDR + 8].copy_from_slice(&addr.to_le_bytes());
    let crc = crc32c(0, &p[field::MAGIC..]);
    p[field::CRC..field::CRC + 4].copy_from_slice(&crc.to_le_bytes());
    crc
}

/// Check a page that was read from address `addr`. After `Ok`, no accessor of this module can panic on `p`.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::validate_post(p, addr, r)))]
pub fn validate(p: &[u8], addr: u64) -> Result<(), &'static str> {
    if !(MIN_PAGE..=MAX_PAGE).contains(&p.len()) {
        return Err("bad page size");
    }
    if stored_crc(p) != crc32c(0, &p[field::MAGIC..]) {
        return Err("checksum mismatch");
    }
    if u16_at(p, field::MAGIC) != MAGIC as usize || !(1..=VERSION).contains(&p[field::VERSION]) {
        return Err("not a page of this format");
    }
    if u64::from_le_bytes(bytes(p, field::ADDR)) != addr {
        return Err("the page belongs to another address");
    }
    let leaf = match (kind(p), level(p)) {
        (LEAF, 0) => true,
        (INTERIOR, 1..) => false,
        _ => return Err("kind and level do not agree"),
    };
    if prefix_len(p) > 0 && (!leaf || p[field::VERSION] == 1) {
        return Err("a prefix where there is none");
    }
    let (n, lo) = (nslots(p), heap(p));
    if slots_at(p) + SLOT * n > lo || lo > p.len() || holes(p) > p.len() - lo {
        return Err("slot array and heap overlap");
    }
    if !leaf && n == 0 {
        return Err("an interior page is empty");
    }
    let min = if leaf { 4 } else { 2 + ChildRef::LEN };
    // one bit for each byte of the page: set where an entry lies
    let mut taken = [0u64; MAX_PAGE / 64];
    let mut entries = 0;
    #[cfg_attr(verus_only, verus_spec(invariant proof::validate_inv(p, n, lo, leaf, min, taken@, entries, i)))]
    for i in 0..n {
        let off = slot(p, i);
        if off < lo || off + min > p.len() {
            return Err("an entry lies outside the heap");
        }
        let len = entry_len(p, off);
        if prefix_len(p) + u16_at(p, off) > max_key(p.len()) || off + len > p.len() {
            return Err("an entry is too long");
        }
        // a put relies on this limit: with a longer entry, one split may not make enough room
        if leaf && prefix_len(p) + len > 4 + max_entry(p.len()) {
            return Err("an entry is too long");
        }
        #[cfg(feature = "verify")]
        proof!(proof::taking_an_entry(p@, taken@, i));
        if !take(&mut taken, off, off + len) {
            return Err("two entries share bytes");
        }
        entries += len;
        #[cfg(feature = "verify")]
        proof!(crate::tree::trusted::std_orders_bytes());
        if i > 0 && suffix(p, i - 1) >= suffix(p, i) {
            return Err("keys are not in order");
        }
    }
    // Free space is counted from this. If it said more than there is, an insert would move the entries together
    // and then find no room.
    if entries + holes(p) != p.len() - lo {
        return Err("the heap is not its entries and its holes");
    }
    Ok(())
}

/// Check a page that arrives from the device against what its parent says about it: `child` and `level`. `psz` is the
/// page size of the tree. Returns the checkpoint number of the page, or why it is refused.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::arrives_post(p, psz, child, level, r)))]
pub(super) fn arrives(p: &[u8], psz: usize, child: ChildRef, level: u8) -> Result<u64, &'static str> {
    if p.len() != psz {
        return Err("wrong buffer size");
    }
    validate(p, child.addr)?;
    if stored_crc(p) != child.crc {
        return Err("not the version its parent names");
    }
    if self::level(p) != level {
        return Err("not at the level its parent expects");
    }
    Ok(lsn(p))
}

/// Set the bits `from..to`. `false`: one of them was set before, and nothing more is said about `bits`.
#[cfg_attr(feature = "verify", verus_spec(r => requires proof::take_pre(old(bits)@, from, to) ensures proof::take_post(old(bits)@, final(bits)@, from, to, r)))]
fn take(bits: &mut [u64], from: usize, to: usize) -> bool {
    let mut at = from;
    #[cfg_attr(verus_only, verus_spec(invariant proof::take_inv(old(bits)@, bits@, from, to, at), decreases to - at))]
    while at < to {
        #[cfg(feature = "verify")]
        proof!(proof::taking_a_word(old(bits)@, bits@, from, to, at));
        let (word, bit) = (at / 64, at % 64);
        let n = (64 - bit).min(to - at);
        let mask = (u64::MAX >> (64 - n)) << bit;
        if bits[word] & mask != 0 {
            return false;
        }
        bits[word] |= mask;
        at += n;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::sim::Rng;

    /// `search` by going through the keys one by one.
    fn search_slowly(p: &[u8], k: &[u8]) -> Result<usize, usize> {
        for i in 0..nslots(p) {
            match key(p, i).as_ref().cmp(k) {
                Ordering::Less => {}
                Ordering::Equal => return Ok(i),
                Ordering::Greater => return Err(i),
            }
        }
        Err(nslots(p))
    }

    #[test]
    fn a_search_of_an_interior_page_leaves_out_what_its_keys_share() {
        // the first key empty, as in the leftmost page of a level, or a key like the others
        for first in [&b""[..], b"obj/0000", b"obj/00000000", b"a"] {
            for n in [1, 2, 3, 4, 50] {
                let mut p = vec![0u8; 8192];
                init(&mut p, INTERIOR, 1);
                assert!(insert_child(&mut p, 0, first, ChildRef::default()));
                for i in 1..n {
                    let k = format!("obj/0000{:04}", 7 * i);
                    assert!(insert_child(&mut p, i, k.as_bytes(), ChildRef::default()));
                }
                seal(&mut p, 5, 1);
                assert_eq!(validate(&p, 5), Ok(()));
                let mut probes: Vec<Vec<u8>> = (0..n).map(|i| key(&p, i).into_owned()).collect();
                probes.extend((0..8 * n).map(|i| format!("obj/0000{i:04}").into_bytes()));
                for k in [
                    "",
                    "a",
                    "b",
                    "obj",
                    "obj/",
                    "obj/0000",
                    "obj/00000",
                    "obj/0000000",
                    "obj/00009",
                    "obj/1",
                    "z",
                ] {
                    probes.push(k.as_bytes().to_vec());
                }
                for k in &probes {
                    assert_eq!(
                        search(&p, k),
                        search_slowly(&p, k),
                        "{:?} in a page of {n}",
                        String::from_utf8_lossy(k)
                    );
                }
            }
        }
    }

    #[test]
    fn validate_refuses_entries_that_share_bytes_and_free_space_that_is_not_there() {
        let mut p = vec![0u8; 4096];
        init(&mut p, LEAF, 0);
        // the value of `a` holds the bytes of an entry: the key `b` with a value of two bytes
        let inner = [1, 0, 2, 0, b'b', 9, 9];
        assert!(insert_leaf(&mut p, 0, b"a", &[&inner[..], &[0; 13]].concat()));
        assert!(insert_leaf(&mut p, 1, b"b", &[9, 9]));
        seal(&mut p, 3, 1);
        assert_eq!(validate(&p, 3), Ok(()));

        // The slot of `b` names the bytes inside `a`. Every entry is in the heap, the keys are in order, and the
        // lengths of the entries still add up to the heap: only the shared bytes tell.
        let mut shared = p.clone();
        let inside = slot(&shared, 0) + 4 + 1;
        let at = slots_at(&shared) + SLOT;
        put_u16(&mut shared, at, inside);
        seal(&mut shared, 3, 1);
        assert_eq!(validate(&shared, 3), Err("two entries share bytes"));

        // more holes than the heap has: an insert would count on room that is not there
        let mut holes = p.clone();
        put_u16(&mut holes, field::HOLES, 8);
        seal(&mut holes, 3, 1);
        assert_eq!(validate(&holes, 3), Err("the heap is not its entries and its holes"));

        // a hole that is not counted: bytes of the heap that are lost
        let mut lost = p.clone();
        let at = slot(&lost, 1) - 8;
        put_u16(&mut lost, field::HEAP, at);
        seal(&mut lost, 3, 1);
        assert_eq!(validate(&lost, 3), Err("the heap is not its entries and its holes"));
    }

    #[test]
    fn a_value_written_again_and_again_leaves_one_hole() {
        let mut p = vec![0u8; 8192];
        init(&mut p, LEAF, 0);
        for i in 0..20u8 {
            assert!(insert_leaf(&mut p, i as usize, &[b'k', i], &[i; 100]));
        }
        let (start, free) = (heap(&p), free_space(&p));
        for round in 0..1000usize {
            // another length each time, never more than at first
            let v = vec![1u8; 1 + round % 100];
            remove(&mut p, 7);
            assert!(insert_leaf(&mut p, 7, &[b'k', 7], &v));
            assert_eq!(value(&p, 7), &v[..]);
            // the first removal left a hole; every later one gave its bytes back, so nothing was ever moved together
            assert_eq!(holes(&p), 106, "round {round}");
            assert!(heap(&p) >= start - 106, "round {round}");
            assert_eq!(free_space(&p), free + 100 - v.len());
        }
        for i in 0..20u8 {
            assert_eq!(key(&p, i as usize).as_ref(), &[b'k', i]);
        }
    }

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
        assert_eq!(holes(&l), 0);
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

    #[test]
    fn validate_refuses_a_leaf_entry_over_the_limit_and_counts_the_prefix() {
        for (more, result) in [(0, Ok(())), (1, Err("an entry is too long"))] {
            let mut p = leaf();
            put(&mut p, b"prefix/a", b"");
            put(&mut p, b"prefix/b", &vec![0; max_entry(PSZ) - 8 + more]);
            let q = best_prefix(&p, None);
            rebuild(&mut p, q);
            assert_eq!(prefix_len(&p), 7);
            seal(&mut p, 1, 0);
            assert_eq!(validate(&p, 1), result);
        }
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
                assert!(nslots(&p) == 1 || prefix_len(&p) >= 7);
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
                with_prefix += usize::from(prefix_len(&p) > 0);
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
