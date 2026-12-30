//! What Verus proves about the page cache: its invariant, and what the functions that read it give.
//! Only the feature `verify` compiles this file.

use vstd::prelude::*;

use super::super::Frame;
use super::Cache;
use crate::io::IoBuf;
// stable Rust, which only checks that this file compiles, sees neither a spec function nor the specs of `std`
#[cfg(verus_only)]
use {
    super::super::PageState, crate::tree::addr::AddrMap, crate::tree::trusted::addr_hasher_is_valid,
    vstd::std_specs::hash::*,
};

verus! {

// ---------------------------------------------------------------- the invariant

/// Frame `f` holds a page.
pub open(super) spec fn live<B: IoBuf>(c: &Cache<B>, f: u32) -> bool {
    f < c.frames@.len() && c.frames@[f as int] is Some
}

/// Frame `f` holds the page of the address `addr`.
pub open(super) spec fn at<B: IoBuf>(c: &Cache<B>, f: u32, addr: u64) -> bool {
    live(c, f) && c.frames@[f as int].unwrap().addr == addr
}

/// A place has the dirty mark: it holds a page, and the page is dirty.
pub open(super) spec fn mark<B>(place: Option<Frame<B>>) -> bool {
    place is Some && place.unwrap().dirty
}

/// The dirty mark of each place.
pub open(super) spec fn marks<B>(frames: Seq<Option<Frame<B>>>) -> Seq<bool> {
    frames.map_values(|place: Option<Frame<B>>| mark(place))
}

/// How many of `marks` are set.
pub open(super) spec fn count(marks: Seq<bool>) -> nat
    decreases marks.len(),
{
    if marks.len() == 0 {
        0
    } else {
        count(marks.drop_last()) + marks.last() as nat
    }
}

/// The invariant of the cache.
pub open(super) spec fn inv<B: IoBuf>(c: &Cache<B>) -> bool {
    // `vstd` can speak of the map: each entry is stored where the hash of its address says
    &&& hash_map_wf(&c.map)
    // a frame number is a `u32`, and a count of frames a `usize`
    &&& c.frames@.len() < u32::MAX
    // the map and the frames agree
    &&& forall|addr: u64, f: u32|
        #![trigger c.map@.contains_pair(addr, f)]
        #![trigger at(c, f, addr)]
        c.map@.contains_pair(addr, f) <==> at(c, f, addr)
    // the count of dirty frames
    &&& c.dirty == count(marks(c.frames@))
    // the free list holds exactly the empty places, each once
    &&& c.free_frames@.no_duplicates()
    &&& forall|f: u32|
        #![trigger c.free_frames@.contains(f)]
        c.free_frames@.contains(f) <==> f < c.frames@.len() && c.frames@[f as int] is None
}

/// The invariant holds, and frame `f` holds a page.
pub open(super) spec fn holds_page<B: IoBuf>(c: &Cache<B>, f: u32) -> bool {
    inv(c) && live(c, f)
}

/// The same, and its buffer is not out for a device write. Then no `expect` in `buf` fails.
pub open(super) spec fn holds_buf<B: IoBuf>(c: &Cache<B>, f: u32) -> bool {
    holds_page(c, f) && c.frames@[f as int].unwrap().buf is Some
}

/// The limit and the clock are as before.
pub open(super) spec fn same_clock<B: IoBuf>(old: Cache<B>, now: Cache<B>) -> bool {
    &&& now.cache_pages == old.cache_pages
    &&& now.hand == old.hand
    &&& now.installs == old.installs
    &&& now.evictions == old.evictions
}

// ---------------------------------------------------------------- the contracts

pub open(super) spec fn limit_post<B: IoBuf>(c: &Cache<B>, r: usize) -> bool {
    r == c.cache_pages
}

pub open(super) spec fn map_post<B: IoBuf>(c: &Cache<B>, r: &AddrMap<u32>) -> bool {
    r == c.map
}

pub open(super) spec fn frames_post<B: IoBuf>(c: &Cache<B>, r: &[Option<Frame<B>>]) -> bool {
    r@ == c.frames@
}

/// The contract of `frame`: the frame in place `f`, and no other.
pub open(super) spec fn frame_post<B: IoBuf>(c: &Cache<B>, f: u32, r: &Frame<B>) -> bool {
    c.frames@[f as int] == Some(*r)
}

/// What nothing checks: fewer than `u64::MAX` installs so far.
pub open(super) spec fn next_install_pre<B: IoBuf>(c: Cache<B>) -> bool {
    c.installs < u64::MAX
}

pub open(super) spec fn next_install_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, r: u64) -> bool {
    &&& r == old.installs + 1
    &&& now == Cache { installs: r, ..old }
}

/// The contract of `state_of`: `Absent` exactly if no frame holds the page of `addr`.
pub open(super) spec fn state_of_post<B: IoBuf>(c: &Cache<B>, addr: u64, r: PageState) -> bool {
    if c.map@.contains_key(addr) {
        let f = c.map@[addr];
        at(c, f, addr) && r == (if c.frames@[f as int].unwrap().buf is Some {
            PageState::Ready
        } else {
            PageState::Busy
        })
    } else {
        r == PageState::Absent
    }
}

pub open(super) spec fn dirty_pages_post<B: IoBuf>(c: &Cache<B>, r: usize) -> bool {
    r == count(marks(c.frames@))
}

/// The loop of `count_dirty`: `n` is the count of the first `i` places.
pub open(super) spec fn counting<B: IoBuf>(c: &Cache<B>, i: int, n: usize) -> bool {
    0 <= i <= c.frames@.len() && n == count(marks(c.frames@).take(i))
}

// ---------------------------------------------------------------- the map

/// What `vstd` says of `get`, `remove` and `insert` of a map by address, in plain words. `vstd` says it for a key
/// type whose `==` is the equality of its values, as `u64`, and a hasher that is a valid one.
pub open(super) spec fn map_facts() -> bool {
    &&& borrowed_key_hashing_matches::<u64, u64>()
    &&& forall|m: &AddrMap<u32>, k: &u64, r: Option<&u32>|
        hash_map_wf(m) && #[trigger] hash_map_get_ensures(m, k, r) ==> r == (if m@.contains_key(*k) {
            Some(&m@[*k])
        } else {
            None
        })
    &&& forall|m: &AddrMap<u32>, n: &AddrMap<u32>, k: &u64, r: Option<u32>|
        hash_map_wf(m) && #[trigger] hash_map_remove_ensures(m, n, k, r) ==> n@ == m@.remove(*k)
    &&& forall|m: &AddrMap<u32>, n: &AddrMap<u32>, k: u64, v: u32, r: Option<u32>|
        hash_map_wf(m) && #[trigger] hash_map_insert_ensures(m, n, k, v, r) ==> n@ == m@.insert(k, v)
}

pub(super) proof fn map_facts_hold()
    ensures
        map_facts(),
{
    broadcast use group_hash_axioms;
    addr_hasher_is_valid();
}

// ---------------------------------------------------------------- the count of dirty frames

proof fn count_le(s: Seq<bool>)
    ensures
        count(s) <= s.len(),
    decreases s.len(),
{
    if s.len() > 0 {
        count_le(s.drop_last());
    }
}

pub(super) proof fn count_next<B: IoBuf>(c: &Cache<B>, i: int)
    requires
        0 <= i < c.frames@.len(),
    ensures
        count(marks(c.frames@).take(i + 1)) == count(marks(c.frames@).take(i)) + mark(c.frames@[i]) as nat,
        count(marks(c.frames@).take(i)) <= i,
{
    assert(marks(c.frames@).take(i + 1).drop_last() == marks(c.frames@).take(i));
    count_le(marks(c.frames@).take(i));
}

pub(super) proof fn counted<B: IoBuf>(c: &Cache<B>)
    ensures
        marks(c.frames@).take(c.frames@.len() as int) == marks(c.frames@),
{
}

// ---------------------------------------------------------------- one lemma for each function that changes the cache

/// For `state_of`: the map can be read, and the frame it gives holds a page.
pub(super) proof fn looking<B: IoBuf>(c: &Cache<B>, addr: u64)
    requires
        inv(c),
    ensures
        map_facts(),
        c.map@.contains_key(addr) ==> c.map@.contains_pair(addr, c.map@[addr]),
{
    map_facts_hold();
}

// ---------------------------------------------------------------- the contracts are used

// A lookup of an address gives a frame that holds a page: nothing but the invariant is asked. If `map` or `frame`
// loses its contract, Verus refuses this. Without the call, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_lookup_gives_a_frame<B: IoBuf>(c: &Cache<B>, addr: u64) -> (r: Option<&Frame<B>>)
    requires
        inv(c),
    ensures
        r is Some ==> r.unwrap().addr == addr,
{
    proof!(looking(c, addr));
    match c.map().get(&addr) {
        Some(f) => Some(c.frame(*f)),
        None => None,
    }
}

// The same for `buf`, of a frame whose buffer is in.
#[expect(dead_code, reason = "only Verus reads it")]
fn buf_keeps_its_contract<B: IoBuf>(c: &Cache<B>, f: u32) -> &[u8]
    requires
        holds_buf(c, f),
{
    c.buf(f)
}

} // verus!
