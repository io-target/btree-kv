//! What Verus proves about the page cache: its invariant, and the functions that read it or lend a frame of it.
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

/// Nothing but the list of frames may differ.
pub open(super) spec fn lent<B: IoBuf>(old: Cache<B>, now: Cache<B>) -> bool {
    &&& now.map == old.map
    &&& now.free_frames == old.free_frames
    &&& now.dirty == old.dirty
    &&& same_clock(old, now)
}

/// Only the frame in place `f` may differ, and it is `left` now.
pub open(super) spec fn lent_frame<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32, left: Frame<B>) -> bool {
    now.frames@ == old.frames@.update(f as int, Some(left)) && lent(old, now)
}

/// Only the frames in the places `a` and `b` may differ, and they are `la` and `lb` now.
pub open(super) spec fn lent_two<B: IoBuf>(old: Cache<B>, now: Cache<B>, a: u32, la: Frame<B>, b: u32, lb: Frame<B>) -> bool {
    &&& now.frames@.len() == old.frames@.len()
    &&& now.frames@[a as int] == Some(la)
    &&& now.frames@[b as int] == Some(lb)
    &&& forall|g: int| 0 <= g < old.frames@.len() && g != a && g != b ==> now.frames@[g] == old.frames@[g]
    &&& lent(old, now)
}

/// The caller of `frame_mut` left the address and the dirty mark of the frame as they were.
pub open(super) spec fn kept<B>(was: Frame<B>, left: Frame<B>) -> bool {
    left.addr == was.addr && left.dirty == was.dirty
}

/// The contract of `frame_mut`: the caller gets the frame in place `f`, and what it leaves there is the frame from
/// then on. Nothing else changes. The invariant holds again if it left the address and the dirty mark alone:
/// they are `readdress`'s and `set_dirty`'s to change.
pub open(super) spec fn frame_mut_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32, r: Frame<B>, left: Frame<B>) -> bool {
    &&& old.frames@[f as int] == Some(r)
    &&& lent_frame(old, now, f, left)
}

pub open(super) spec fn frame_mut_keeps<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32, r: Frame<B>, left: Frame<B>) -> bool {
    frame_mut_post(old, now, f, r, left) && kept(r, left) ==> inv(&now)
}

/// The contract of `pair_mut`: as `frame_mut`, for two frames.
pub open(super) spec fn pair_mut_pre<B: IoBuf>(c: Cache<B>, a: u32, b: u32) -> bool {
    holds_page(&c, a) && holds_page(&c, b) && a != b
}

pub open(super) spec fn pair_mut_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, a: u32, b: u32, ra: Frame<B>, la: Frame<B>, rb: Frame<B>, lb: Frame<B>) -> bool {
    &&& old.frames@[a as int] == Some(ra)
    &&& old.frames@[b as int] == Some(rb)
    &&& lent_two(old, now, a, la, b, lb)
}

pub open(super) spec fn pair_mut_keeps<B: IoBuf>(old: Cache<B>, now: Cache<B>, a: u32, b: u32, ra: Frame<B>, la: Frame<B>, rb: Frame<B>, lb: Frame<B>) -> bool {
    pair_mut_post(old, now, a, b, ra, la, rb, lb) && kept(ra, la) && kept(rb, lb) ==> inv(&now)
}

/// The contract of `buf_mut`: only the buffer of frame `f` may differ, so the invariant holds.
pub open(super) spec fn buf_mut_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32) -> bool {
    let was = old.frames@[f as int].unwrap();
    let left = now.frames@[f as int].unwrap();
    &&& lent_frame(old, now, f, left)
    &&& left == Frame { buf: left.buf, ..was }
    &&& inv(&now)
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

/// For `frame_mut`: whatever the caller leaves in the frame, the invariant holds again if the address and the dirty
/// mark are as before.
pub(super) proof fn lending<B: IoBuf>(old: Cache<B>, f: u32)
    requires
        holds_page(&old, f),
    ensures
        forall|now: Cache<B>, left: Frame<B>| #[trigger]
            lent_frame(old, now, f, left) && kept(old.frames@[f as int].unwrap(), left) ==> inv(&now),
{
    assert forall|now: Cache<B>, left: Frame<B>| #[trigger]
        lent_frame(old, now, f, left) && kept(old.frames@[f as int].unwrap(), left) implies inv(&now) by {
        assert(marks(now.frames@) =~= marks(old.frames@));
    }
}

/// The same for `pair_mut`.
pub(super) proof fn lending_two<B: IoBuf>(old: Cache<B>, a: u32, b: u32)
    requires
        pair_mut_pre(old, a, b),
    ensures
        forall|now: Cache<B>, la: Frame<B>, lb: Frame<B>| #[trigger]
            lent_two(old, now, a, la, b, lb) && kept(old.frames@[a as int].unwrap(), la) && kept(
                old.frames@[b as int].unwrap(),
                lb,
            ) ==> inv(&now),
{
    assert forall|now: Cache<B>, la: Frame<B>, lb: Frame<B>| #[trigger]
        lent_two(old, now, a, la, b, lb) && kept(old.frames@[a as int].unwrap(), la) && kept(
            old.frames@[b as int].unwrap(),
            lb,
        ) implies inv(&now) by {
        assert(marks(now.frames@) =~= marks(old.frames@));
        assert forall|addr: u64, g: u32| #![auto] now.map@.contains_pair(addr, g) <==> at(&now, g, addr) by {
            assert(old.map@.contains_pair(addr, g) <==> at(&old, g, addr));
        }
        assert forall|g: u32| #![auto] now.free_frames@.contains(g) <==> g < now.frames@.len() && now.frames@[g as int] is None by {
            assert(old.free_frames@.contains(g) <==> g < old.frames@.len() && old.frames@[g as int] is None);
        }
    }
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

// A caller of `frame_mut` that leaves the address and the dirty mark alone has the invariant again.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_change_of_a_frame_keeps_the_invariant<B: IoBuf>(c: &mut Cache<B>, f: u32)
    requires
        holds_page(old(c), f),
    ensures
        inv(final(c)),
{
    c.frame_mut(f).whole = true;
}

} // verus!
