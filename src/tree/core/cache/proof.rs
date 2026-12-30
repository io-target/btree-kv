//! What Verus proves about the page cache: its invariant, and that every function that changes the cache keeps it.
//! `frame_mut` and `pair_mut` keep it if the caller leaves the address, the dirty mark and the install number of a
//! frame alone. Only the feature `verify` compiles this file.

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
    // a frame number is a `u32`, and the clock counts to twice the number of places in a `usize`
    &&& c.frames@.len() < i32::MAX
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
    // the clock: the hand is at a place, and no page came in after the last install
    &&& c.hand < c.frames@.len() || c.hand == 0
    &&& forall|i: int| 0 <= i < c.frames@.len() ==> came(#[trigger] c.frames@[i], c.installs)
}

/// If a place holds a page with the number of an install, it is one of the first `installs`.
pub open(super) spec fn came<B>(place: Option<Frame<B>>, installs: u64) -> bool {
    place is Some && place.unwrap().installed is Some ==> place.unwrap().installed.unwrap() <= installs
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

pub open(super) spec fn new_post<B: IoBuf>(cache_pages: usize, r: Cache<B>) -> bool {
    &&& inv(&r)
    &&& r.frames@.len() == 0
    &&& r.cache_pages == cache_pages
    &&& r.hand == 0 && r.installs == 0 && r.evictions == 0
}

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

/// The caller of `frame_mut` left the address, the dirty mark and the install number of the frame as they were.
pub open(super) spec fn kept<B>(was: Frame<B>, left: Frame<B>) -> bool {
    left.addr == was.addr && left.dirty == was.dirty && left.installed == was.installed
}

/// The contract of `frame_mut`: the caller gets the frame in place `f`, and what it leaves there is the frame from
/// then on. Nothing else changes. The invariant holds again if it left the address, the dirty mark and the install
/// number alone: the first two are `readdress`'s and `set_dirty`'s to change, and nothing changes the third.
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

/// The place `f` is empty now, and the map no longer has the address of its page.
pub open(super) spec fn gone<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32) -> bool {
    &&& inv(&now)
    &&& now.frames@ == old.frames@.update(f as int, None)
    &&& now.map@ == old.map@.remove(old.frames@[f as int].unwrap().addr)
    &&& same_clock(old, now)
}

pub open(super) spec fn take_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32, r: Frame<B>) -> bool {
    old.frames@[f as int] == Some(r) && gone(old, now, f)
}

/// What nothing checks: a clean page. The count of dirty pages would be wrong otherwise.
pub open(super) spec fn evict_pre<B: IoBuf>(c: Cache<B>, f: u32) -> bool {
    holds_page(&c, f) && !c.frames@[f as int].unwrap().dirty
}

/// The length is for `make_room`, which ends because the map gets shorter.
pub open(super) spec fn evict_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32) -> bool {
    gone(old, now, f) && now.map@.len() == old.map@.len() - 1
}

/// What nothing checks: no frame holds a page of this address yet, and with one more place there are still fewer
/// than `i32::MAX`. And the install number of the frame, if it has one, is one that `admit` gave.
pub open(super) spec fn add_frame_pre<B: IoBuf>(c: Cache<B>, frame: Frame<B>) -> bool {
    &&& inv(&c)
    &&& !c.map@.contains_key(frame.addr)
    &&& c.free_frames@.len() > 0 || c.frames@.len() + 1 < i32::MAX
    &&& came(Some(frame), c.installs)
}

pub open(super) spec fn add_frame_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, frame: Frame<B>, f: u32) -> bool {
    &&& inv(&now)
    &&& !live(&old, f)
    &&& now.frames@.len() == old.frames@.len() + (if old.free_frames@.len() > 0 { 0int } else { 1 })
    &&& now.frames@[f as int] == Some(frame)
    &&& forall|g: int| 0 <= g < old.frames@.len() && g != f ==> now.frames@[g] == old.frames@[g]
    &&& now.map@ == old.map@.insert(frame.addr, f)
    &&& same_clock(old, now)
}

pub open(super) spec fn set_dirty_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32, dirty: bool) -> bool {
    &&& inv(&now)
    &&& now.frames@ == old.frames@.update(f as int, Some(Frame { dirty, ..old.frames@[f as int].unwrap() }))
    &&& now.map == old.map
    &&& same_clock(old, now)
}

/// What nothing checks: no other frame holds a page of the address `new`.
pub open(super) spec fn readdress_pre<B: IoBuf>(c: Cache<B>, f: u32, new: u64) -> bool {
    holds_page(&c, f) && (at(&c, f, new) || !c.map@.contains_key(new))
}

pub open(super) spec fn readdress_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32, new: u64) -> bool {
    &&& inv(&now)
    &&& now.frames@ == old.frames@.update(f as int, Some(Frame { addr: new, ..old.frames@[f as int].unwrap() }))
    &&& now.map@ == old.map@.remove(old.frames@[f as int].unwrap().addr).insert(new, f)
    &&& same_clock(old, now)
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

/// What nothing checks: fewer than `u64::MAX` evictions so far.
pub open(super) spec fn evict_one_pre<B: IoBuf>(c: Cache<B>) -> bool {
    inv(&c) && c.evictions < u64::MAX
}

/// The page in frame `f` left. It was clean, and its buffer was not out.
pub open(super) spec fn left<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32) -> bool {
    &&& holds_buf(&old, f)
    &&& !old.frames@[f as int].unwrap().dirty
    &&& now.frames@ == old.frames@.update(f as int, None)
    &&& now.map@ == old.map@.remove(old.frames@[f as int].unwrap().addr)
    &&& now.map@.len() == old.map@.len() - 1
}

/// The contract of `evict_one`: `true` if one page left, `false` if none did. Which one is not said: that depends on
/// the "used lately" bit, of which the proofs know nothing.
pub open(super) spec fn evict_one_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, r: bool) -> bool {
    &&& inv(&now)
    &&& now.cache_pages == old.cache_pages && now.installs == old.installs
    &&& if r {
        now.evictions == old.evictions + 1 && exists|f: u32| #![trigger old.frames@[f as int]] left(old, now, f)
    } else {
        now == Cache { hand: now.hand, ..old }
    }
}

/// The loop of `evict_one`: until a page leaves, only the hand moves.
pub open(super) spec fn turning<B: IoBuf>(old: Cache<B>, now: Cache<B>, n: usize) -> bool {
    &&& evict_one_pre(old) && inv(&now)
    &&& n == now.frames@.len()
    &&& now == Cache { hand: now.hand, ..old }
}

/// What nothing checks: the count of evictions has room for every page in memory.
pub open(super) spec fn make_room_pre<B: IoBuf>(c: Cache<B>) -> bool {
    inv(&c) && c.evictions + c.map@.len() < u64::MAX
}

/// The contract of `make_room`: a page that left was clean, and its buffer was not out. Every other frame is as before.
pub open(super) spec fn make_room_post<B: IoBuf>(old: Cache<B>, now: Cache<B>) -> bool {
    &&& inv(&now)
    &&& now.cache_pages == old.cache_pages && now.installs == old.installs
    &&& now.frames@.len() == old.frames@.len()
    &&& forall|i: int| 0 <= i < old.frames@.len() ==> #[trigger] now.frames@[i] == old.frames@[i] || {
        &&& now.frames@[i] is None
        &&& !old.frames@[i].unwrap().dirty && old.frames@[i].unwrap().buf is Some
    }
}

/// The loop of `make_room`.
pub open(super) spec fn making_room<B: IoBuf>(old: Cache<B>, now: Cache<B>) -> bool {
    make_room_pre(now) && make_room_post(old, now)
}

/// The loop of `count_dirty`: `n` is the count of the first `i` places.
pub open(super) spec fn counting<B: IoBuf>(c: &Cache<B>, i: int, n: usize) -> bool {
    0 <= i <= c.frames@.len() && n == count(marks(c.frames@).take(i))
}

// ---------------------------------------------------------------- what `core.rs` sees

// `core.rs` cannot read the fields of the cache, so the names above are closed there. A contract that it must be able
// to read is open to it, and speaks of the cache through `inv`, `cached`, `page_of` and `room` only.

/// The page at `addr` is in memory.
pub open(super) spec fn cached<B: IoBuf>(c: &Cache<B>, addr: u64) -> bool {
    c.map@.contains_key(addr)
}

/// The frame of the page at `addr`, if it is in memory.
pub open(super) spec fn page_of<B: IoBuf>(c: &Cache<B>, addr: u64) -> Frame<B> {
    c.frames@[c.map@[addr] as int].unwrap()
}

/// What nothing checks: room in the two counters and in the list of frames for one more page.
pub open(super) spec fn room<B: IoBuf>(c: Cache<B>) -> bool {
    &&& c.installs < u64::MAX
    &&& c.evictions + c.map@.len() < u64::MAX
    &&& c.frames@.len() + 1 < i32::MAX
}

/// What `map` gives a caller that looks up an address: `vstd` lets it ask, and the answer is `cached`.
pub open(in crate::tree::core) spec fn map_shows<B: IoBuf>(c: &Cache<B>, r: &AddrMap<u32>) -> bool {
    &&& borrowed_key_hashing_matches::<u64, u64>()
    &&& inv(c) ==> forall|k: &u64, found: bool| #[trigger] hash_map_contains_key_ensures(r, k, found) ==> found == cached(c, *k)
}

pub open(in crate::tree::core) spec fn admit_pre<B: IoBuf>(c: Cache<B>, frame: Frame<B>) -> bool {
    inv(&c) && room(c) && !cached(&c, frame.addr)
}

/// The contract of `admit`: the page of the frame is in memory, in this frame with the number of its install. Every
/// other page in memory was there before, in the same frame.
pub open(in crate::tree::core) spec fn admit_post<B: IoBuf>(old: Cache<B>, now: Cache<B>, frame: Frame<B>) -> bool {
    &&& inv(&now)
    &&& cached(&now, frame.addr)
    &&& page_of(&now, frame.addr) == Frame { installed: page_of(&now, frame.addr).installed, ..frame }
    &&& forall|a: u64| a != frame.addr && #[trigger] cached(&now, a) ==> cached(&old, a) && page_of(&now, a) == page_of(&old, a)
}

pub(super) proof fn shown<B: IoBuf>(c: &Cache<B>)
    ensures
        map_shows(c, &c.map),
{
    broadcast use group_hash_axioms;
    addr_hasher_is_valid();
    if inv(c) {
        assert forall|k: &u64, found: bool| #[trigger] hash_map_contains_key_ensures(&c.map, k, found) implies found == cached(c, *k) by {
            lemma_hash_map_contains_key_ensures_if_obeys_concrete_eq(&c.map, k, found);
        }
    }
}

/// `make_room` brings no page in: a page that is in memory after it was there before, in the same frame. In `admit`
/// an install was counted before, and nothing else differs from the cache `old`.
pub(super) proof fn none_came<B: IoBuf>(old: Cache<B>, now: Cache<B>)
    requires
        make_room_pre(Cache { installs: now.installs, ..old }),
        make_room_post(Cache { installs: now.installs, ..old }, now),
    ensures
        forall|a: u64| #[trigger] now.map@.contains_key(a) ==> old.map@.contains_key(a) && now.map@[a] == old.map@[a] && live(&now, now.map@[a]) && page_of(&now, a) == page_of(&old, a),
{
    assert forall|a: u64| #[trigger] now.map@.contains_key(a) implies old.map@.contains_key(a) && now.map@[a] == old.map@[a] && live(&now, now.map@[a]) && page_of(&now, a) == page_of(&old, a) by {
        let f = now.map@[a];
        assert(now.map@.contains_pair(a, f));
        assert(at(&now, f, a));
        assert(now.frames@[f as int] == old.frames@[f as int]);
        assert(at(&old, f, a));
        assert(old.map@.contains_pair(a, f));
    }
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

proof fn count_update(s: Seq<bool>, i: int, v: bool)
    requires
        0 <= i < s.len(),
    ensures
        count(s.update(i, v)) == count(s) - s[i] as nat + v as nat,
        s[i] as nat <= count(s) <= s.len(),
    decreases s.len(),
{
    count_le(s);
    if i == s.len() - 1 {
        assert(s.update(i, v).drop_last() == s.drop_last());
    } else {
        assert(s.update(i, v).drop_last() == s.drop_last().update(i, v));
        count_update(s.drop_last(), i, v);
    }
}

/// A frame changes: the count changes by its mark.
proof fn frame_update<B: IoBuf>(s: Seq<Option<Frame<B>>>, i: int, v: Option<Frame<B>>)
    requires
        0 <= i < s.len(),
    ensures
        count(marks(s.update(i, v))) == count(marks(s)) - mark(s[i]) as nat + mark(v) as nat,
        mark(s[i]) as nat <= count(marks(s)) <= s.len(),
{
    assert(marks(s.update(i, v)) == marks(s).update(i, mark(v)));
    count_update(marks(s), i, mark(v));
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

/// For `evict`, before it empties the place: the map has the address of the frame.
pub(super) proof fn evicting<B: IoBuf>(c: Cache<B>, f: u32)
    requires
        holds_page(&c, f),
    ensures
        map_facts(),
        c.map@.contains_pair(c.frames@[f as int].unwrap().addr, f),
{
    map_facts_hold();
    assert(at(&c, f, c.frames@[f as int].unwrap().addr));
}

/// For `take` and `evict`, when the place is empty, the map has lost the address and the free list has the place:
/// the count is right once the mark of the frame is taken off.
pub(super) proof fn emptied<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32)
    requires
        holds_page(&old, f),
        now.frames@ == old.frames@.update(f as int, None),
        hash_map_wf(&now.map),
        now.map@ == old.map@.remove(old.frames@[f as int].unwrap().addr),
        now.free_frames@ == old.free_frames@.push(f),
        now.dirty == old.dirty,
        same_clock(old, now),
    ensures
        mark(old.frames@[f as int]) as nat <= now.dirty,
        inv(&Cache { dirty: (now.dirty - mark(old.frames@[f as int]) as nat) as usize, ..now }),
{
    frame_update(old.frames@, f as int, None);
    let end = Cache { dirty: (now.dirty - mark(old.frames@[f as int]) as nat) as usize, ..now };
    assert(at(&old, f, old.frames@[f as int].unwrap().addr));
    assert forall|a: u64, g: u32| #![auto] end.map@.contains_pair(a, g) <==> at(&end, g, a) by {
        assert(old.map@.contains_pair(a, g) <==> at(&old, g, a));
    }
    assert(!old.free_frames@.contains(f));
    assert forall|g: u32| #![auto] end.free_frames@.contains(g) <==> g < end.frames@.len() && end.frames@[g as int] is None by {
        assert(old.free_frames@.contains(g) <==> g < old.frames@.len() && old.frames@[g as int] is None);
        if g == f {
            assert(end.free_frames@[old.free_frames@.len() as int] == f);
        } else if end.free_frames@.contains(g) {
            let i = choose|i: int| 0 <= i < end.free_frames@.len() && end.free_frames@[i] == g;
            assert(old.free_frames@[i] == g);
        } else if old.free_frames@.contains(g) {
            let i = choose|i: int| 0 <= i < old.free_frames@.len() && old.free_frames@[i] == g;
            assert(end.free_frames@[i] == g);
        }
    }
}

/// For `add_frame`, before it looks for a place: the last of the free list is an empty place.
pub(super) proof fn adding<B: IoBuf>(c: Cache<B>)
    requires
        inv(&c),
    ensures
        map_facts(),
        c.free_frames@.len() > 0 ==> c.free_frames@.last() < c.frames@.len() && c.frames@[c.free_frames@.last() as int] is None,
{
    map_facts_hold();
    if c.free_frames@.len() > 0 {
        assert(c.free_frames@.contains(c.free_frames@[c.free_frames@.len() - 1]));
    }
}

/// For `add_frame`, when the frame is in its place and the map has its address: the count is right once the mark of
/// the frame is added.
pub(super) proof fn added<B: IoBuf>(old: Cache<B>, now: Cache<B>, frame: Frame<B>, f: u32)
    requires
        add_frame_pre(old, frame),
        if old.free_frames@.len() > 0 {
            &&& f == old.free_frames@.last()
            &&& now.free_frames@ == old.free_frames@.drop_last()
            &&& now.frames@ == old.frames@.update(f as int, Some(frame))
        } else {
            &&& f == old.frames@.len()
            &&& now.free_frames@ == old.free_frames@
            &&& now.frames@ == old.frames@.push(Some(frame))
        },
        hash_map_wf(&now.map),
        now.map@ == old.map@.insert(frame.addr, f),
        now.dirty == old.dirty,
        same_clock(old, now),
    ensures
        now.dirty + frame.dirty as nat <= usize::MAX,
        inv(&Cache { dirty: (now.dirty + frame.dirty as nat) as usize, ..now }),
        !live(&old, f),
        now.frames@[f as int] == Some(frame),
        forall|g: int| 0 <= g < old.frames@.len() && g != f ==> now.frames@[g] == old.frames@[g],
{
    let end = Cache { dirty: (now.dirty + frame.dirty as nat) as usize, ..now };
    if old.free_frames@.len() > 0 {
        assert(old.free_frames@.contains(old.free_frames@[old.free_frames@.len() - 1]));
        frame_update(old.frames@, f as int, Some(frame));
    } else {
        assert(marks(now.frames@).drop_last() == marks(old.frames@));
        count_le(marks(old.frames@));
        assert forall|g: u32| old.free_frames@.contains(g) implies false by {
            let i = choose|i: int| 0 <= i < old.free_frames@.len() && old.free_frames@[i] == g;
        }
    }
    assert forall|a: u64, g: u32| #![auto] end.map@.contains_pair(a, g) <==> at(&end, g, a) by {
        assert(old.map@.contains_pair(a, g) <==> at(&old, g, a));
        assert(old.map@.contains_pair(frame.addr, g) <==> at(&old, g, frame.addr));
    }
    assert forall|g: u32| #![auto] end.free_frames@.contains(g) <==> g < end.frames@.len() && end.frames@[g as int] is None by {
        assert(old.free_frames@.contains(g) <==> g < old.frames@.len() && old.frames@[g as int] is None);
        if old.free_frames@.len() > 0 {
            if end.free_frames@.contains(g) {
                let i = choose|i: int| 0 <= i < end.free_frames@.len() && end.free_frames@[i] == g;
                assert(old.free_frames@[i] == g);
            } else if old.free_frames@.contains(g) && g != f {
                let i = choose|i: int| 0 <= i < old.free_frames@.len() && old.free_frames@[i] == g;
                assert(end.free_frames@[i] == g);
            }
        }
    }
}

/// For `set_dirty`, when the frame has its new mark: the count is right once the old mark is taken off and the new
/// one added.
pub(super) proof fn marked<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32, dirty: bool)
    requires
        holds_page(&old, f),
        now.frames@ == old.frames@.update(f as int, Some(Frame { dirty, ..old.frames@[f as int].unwrap() })),
        lent(old, now),
    ensures
        now.dirty + dirty as nat <= usize::MAX,
        mark(old.frames@[f as int]) as nat <= now.dirty + dirty as nat,
        inv(&Cache { dirty: (now.dirty + dirty as nat - mark(old.frames@[f as int]) as nat) as usize, ..now }),
{
    frame_update(old.frames@, f as int, Some(Frame { dirty, ..old.frames@[f as int].unwrap() }));
    let end = Cache { dirty: (now.dirty + dirty as nat - mark(old.frames@[f as int]) as nat) as usize, ..now };
    assert forall|a: u64, g: u32| #![auto] end.map@.contains_pair(a, g) <==> at(&end, g, a) by {
        assert(old.map@.contains_pair(a, g) <==> at(&old, g, a));
    }
    assert forall|g: u32| #![auto] end.free_frames@.contains(g) <==> g < end.frames@.len() && end.frames@[g as int] is None by {
        assert(old.free_frames@.contains(g) <==> g < old.frames@.len() && old.frames@[g as int] is None);
    }
}

/// For `readdress`, when the frame has its new address and the map too.
pub(super) proof fn moved<B: IoBuf>(old: Cache<B>, now: Cache<B>, f: u32, new: u64)
    requires
        readdress_pre(old, f, new),
        now.frames@ == old.frames@.update(f as int, Some(Frame { addr: new, ..old.frames@[f as int].unwrap() })),
        hash_map_wf(&now.map),
        now.map@ == old.map@.remove(old.frames@[f as int].unwrap().addr).insert(new, f),
        now.free_frames == old.free_frames,
        now.dirty == old.dirty,
        same_clock(old, now),
    ensures
        inv(&now),
{
    frame_update(old.frames@, f as int, Some(Frame { addr: new, ..old.frames@[f as int].unwrap() }));
    assert(at(&old, f, old.frames@[f as int].unwrap().addr));
    assert forall|a: u64, g: u32| #![auto] now.map@.contains_pair(a, g) <==> at(&now, g, a) by {
        assert(old.map@.contains_pair(a, g) <==> at(&old, g, a));
        assert(old.map@.contains_pair(new, g) <==> at(&old, g, new));
    }
    assert forall|g: u32| #![auto] now.free_frames@.contains(g) <==> g < now.frames@.len() && now.frames@[g as int] is None by {
        assert(old.free_frames@.contains(g) <==> g < old.frames@.len() && old.frames@[g as int] is None);
    }
}

/// For `frame_mut`: whatever the caller leaves in the frame, the invariant holds again if the address, the dirty
/// mark and the install number are as before.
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

// A caller of `frame_mut` that leaves the address, the dirty mark and the install number alone has the invariant again.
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
