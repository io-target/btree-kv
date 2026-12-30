//! What Verus proves about the leaf deltas. The decoders of a delta page, [`entries`](super::entries) and the
//! functions it calls: no content of a page makes them panic, and what they return lies inside the input.
//! [`apply`](super::apply): it returns for any list of changes, and on `Ok` the leaf is valid and its map is the old
//! one with the changes applied. The writers of a delta page, [`start`](super::start), [`append`](super::append) and
//! [`seal`](super::seal): the page they make is accepted by `entries` under the name `seal` gave it, with the same
//! entries in the same order. Only the feature `verify` compiles this file.

use vstd::prelude::*;

use super::Entry;
use crate::tree::page::ChildRef;
// stable Rust, which only checks that this file compiles, does not see the spec functions of another file
#[cfg(verus_only)]
use crate::tree::meta::proof::{sealed, u32_in, u64_in};
#[cfg(verus_only)]
use crate::tree::page::proof::{
    insert_leaf_post, insert_leaf_pre, is_leaf_of, leaf_changes, leaf_still, max_entry_pre, max_key_of, place,
    remove_post, remove_pre, set_value_post, set_value_pre, valid_page, value_of, value_pre, view_of,
};

verus! {

// Verus must be told of each type it meets that is declared outside `verus!`. Their fields stay visible.
#[verifier::external_type_specification]
#[expect(dead_code, reason = "only Verus reads it")]
pub struct ExEntry<'a>(Entry<'a>);

/// The length stored in the 2 bytes at `at`.
pub open(super) spec fn len_at(s: Seq<u8>, at: int) -> int {
    vstd::bytes::spec_u16_from_le_bytes(seq![s[at], s[at + 1]]) as int
}

/// `n`, if `s` has so many bytes.
pub open(super) spec fn fits(s: Seq<u8>, n: int) -> Option<int> {
    if n <= s.len() { Some(n) } else { None }
}

/// The size of the change `s` begins with, or `None` if it does not begin with a whole one.
pub open(super) spec fn change_size(s: Seq<u8>) -> Option<int> {
    if s.len() >= 3 && s[0] == 2 {
        fits(s, 3 + len_at(s, 1))
    } else if s.len() >= 5 && s[0] == 1 {
        fits(s, 5 + len_at(s, 1) + len_at(s, 3))
    } else {
        None
    }
}

/// The key of the change `s` begins with.
pub open(super) spec fn key_in(s: Seq<u8>) -> Seq<u8> {
    let at = if s[0] == 1 { 5int } else { 3int };
    s.subrange(at, at + len_at(s, 1))
}

/// The value of the put `s` begins with. `None`: it begins with a delete.
pub open(super) spec fn value_in(s: Seq<u8>) -> Option<Seq<u8>> {
    let at = 5 + len_at(s, 1);
    if s[0] == 1 { Some(s.subrange(at, at + len_at(s, 3))) } else { None }
}

/// `c` is the change `s` begins with: its slices are the bytes of `s` right after the lengths.
pub open(super) spec fn change_reads(c: (&[u8], Option<&[u8]>), s: Seq<u8>) -> bool {
    c.0@ =~= key_in(s) && match c.1 {
        Some(val) => value_in(s) matches Some(v) && val@ =~= v,
        None => s[0] == 2,
    }
}

/// `s` is whole changes from its first byte to its last.
pub open(super) spec fn whole_changes(s: Seq<u8>) -> bool
    decreases s.len(),
{
    s.len() == 0 || (change_size(s) matches Some(n) && whole_changes(s.skip(n)))
}

/// The contract of `take`: `Some` exactly when there are `n` bytes. `before` and `after` are what `b` holds.
pub open(super) spec fn take_post(before: Seq<u8>, after: Seq<u8>, n: usize, r: Option<&[u8]>) -> bool {
    match r {
        Some(head) => n <= before.len() && head@ == before.take(n as int) && after == before.skip(n as int),
        None => n > before.len() && after == before,
    }
}

/// The contract of `take_u16`: `Some` exactly when there are 2 bytes.
pub open(super) spec fn take_u16_post(before: Seq<u8>, after: Seq<u8>, r: Option<usize>) -> bool {
    match r {
        Some(n) => before.len() >= 2 && n == len_at(before, 0) && after == before.skip(2),
        None => before.len() < 2,
    }
}

/// The contract of `next_change`: `Some` exactly when `before` begins with a whole change, and then with that one.
pub open(super) spec fn next_change_post(before: Seq<u8>, after: Seq<u8>, r: Option<(&[u8], Option<&[u8]>)>) -> bool {
    match r {
        Some(c) => change_size(before) matches Some(n) && change_reads(c, before) && after =~= before.skip(n),
        None => change_size(before) is None,
    }
}

/// `p` has room for the header of a delta page. The callers read whole pages.
pub open(super) spec fn has_header(p: &[u8]) -> bool {
    p.len() >= super::HDR
}

/// `part` is a piece of `bytes`.
pub open(super) spec fn inside(part: Seq<u8>, bytes: Seq<u8>) -> bool {
    exists|at: int|
        0 <= at <= bytes.len() - part.len() && part == #[trigger] bytes.subrange(at, at + part.len())
}

/// The changes of every entry are a piece of `p`, and whole changes from the first byte to the last.
pub open(super) spec fn entries_ok(p: Seq<u8>, out: Seq<Entry>) -> bool {
    forall|i: int| 0 <= i < out.len() ==> inside(#[trigger] out[i].changes@, p) && whole_changes(out[i].changes@)
}

/// The entry `e` is stored in `p` from `a` to `b`, as `entries` reads it, below the `used` bytes of the page.
pub open(super) spec fn stored(p: &[u8], used: usize, a: int, b: int, e: Entry) -> bool {
    &&& super::HDR <= a && b == a + super::ENTRY_HDR + e.changes.len() && b <= used
    &&& e.base == ChildRef { addr: u64_in(p, a), crc: u32_in(p, a + 8) }
    &&& e.checkpoint == u64_in(p, a + 12)
    &&& (u32_in(p, a + 20) & !super::RESTART) as int == e.changes.len()
    &&& e.restart == (u32_in(p, a + 20) & super::RESTART != 0)
    &&& e.changes@ =~= p@.subrange(a + super::ENTRY_HDR, b)
}

/// The invariant of a delta page that is being written: `p`, with `used` bytes in use, holds the entries `es` in
/// this order, and entry `i` lies from `ats[i]` to `ats[i + 1]`. The page is at most 2^31 bytes long, so no length
/// in it reaches the restart bit.
pub open(super) spec fn holds(p: &[u8], used: usize, es: Seq<Entry>, ats: Seq<int>) -> bool {
    &&& open_page(p, used)
    &&& u32_in(p, 16) == es.len()
    &&& ats.len() == es.len() + 1 && ats[0] == super::HDR && ats[es.len() as int] == used
    &&& forall|i: int| 0 <= i < es.len() ==> stored(p, used, ats[i], ats[i + 1], #[trigger] es[i])
}

/// What `append` needs, and what `start` and `append` leave: `used` lies in the page, and every entry that the page
/// counts took at least its header.
pub open(super) spec fn open_page(p: &[u8], used: usize) -> bool {
    super::HDR <= used <= p.len() <= super::RESTART && super::HDR + super::ENTRY_HDR * u32_in(p, 16) <= used
}

/// The contract of `start`: the page counts no entry, and the header is in use.
pub open(super) spec fn start_post(before: &[u8], after: &[u8], r: usize) -> bool {
    r == super::HDR && after.len() == before.len() && u32_in(after, 16) == 0
}

/// The contract of `room`: the sum exactly, if it is at most `psz`.
pub open(super) spec fn room_post(used: usize, len: usize, psz: usize, r: Option<usize>) -> bool {
    r == if used + super::ENTRY_HDR + len <= psz {
        Some((used + super::ENTRY_HDR + len) as usize)
    } else {
        None::<usize>
    }
}

/// The length of an entry as `append` writes it, with the restart bit.
pub open(super) spec fn len_word(e: Entry) -> u32 {
    e.changes.len() as u32 | if e.restart { super::RESTART } else { 0u32 }
}

/// `after` is `before` with the entry `e` written at `at` and counted. No other byte changed.
pub open(super) spec fn added(before: &[u8], after: &[u8], at: int, e: Entry) -> bool {
    let end = at + super::ENTRY_HDR + e.changes.len();
    &&& after.len() == before.len()
    &&& forall|i: int| 0 <= i < 16 || 20 <= i < at || end <= i < before.len() ==> after[i] == before[i]
    &&& u32_in(after, 16) == u32_in(before, 16) + 1
    &&& u64_in(after, at) == e.base.addr && u32_in(after, at + 8) == e.base.crc
    &&& u64_in(after, at + 12) == e.checkpoint && u32_in(after, at + 20) == len_word(e)
    &&& after@.subrange(at + super::ENTRY_HDR, end) =~= e.changes@
}

/// The contract of `append`. `true` exactly when the entry fits: then it is written at `used`, and `now` is its
/// end. `false`: the page and `used` are as they were.
pub open(super) spec fn append_post(before: &[u8], after: &[u8], used: usize, now: usize, e: Entry, r: bool) -> bool {
    let end = used + super::ENTRY_HDR + e.changes.len();
    &&& r == (end <= before.len())
    &&& !r ==> after@ == before@ && now == used
    &&& r ==> now == end && open_page(after, now) && added(before, after, used as int, e)
}

/// The contract of `seal`: the header names the page, its address and `used`, and the page is sealed with the
/// checksum that is returned. The count of entries and the entries are as they were.
pub open(super) spec fn seal_post(before: &[u8], after: &[u8], addr: u64, used: usize, r: u32) -> bool {
    &&& after.len() == before.len()
    &&& forall|i: int| 16 <= i < 20 || super::HDR <= i < before.len() ==> after[i] == before[i]
    &&& u32_in(after, 4) == super::MAGIC && u64_in(after, 8) == addr && u32_in(after, 20) == used as u32
    &&& sealed(after) && r == u32_in(after, 0)
}

/// `p` is the sealed delta page that `named` names, and it holds the entries `es`.
pub open(super) spec fn named_page(p: &[u8], named: ChildRef, es: Seq<Entry>, ats: Seq<int>) -> bool {
    &&& holds(p, u32_in(p, 20) as usize, es, ats)
    &&& sealed(p) && u32_in(p, 0) == named.crc && u32_in(p, 4) == super::MAGIC && u64_in(p, 8) == named.addr
}

/// The changes of every entry are whole changes.
pub open(super) spec fn all_whole(es: Seq<Entry>) -> bool {
    forall|i: int| 0 <= i < es.len() ==> whole_changes((#[trigger] es[i]).changes@)
}

/// The two entries say the same.
pub open(super) spec fn same_entry(a: Entry, b: Entry) -> bool {
    a.base == b.base && a.checkpoint == b.checkpoint && a.restart == b.restart && a.changes@ == b.changes@
}

/// The first `n` entries of `out` are those of `es`.
pub open(super) spec fn agree(out: Seq<Entry>, es: Seq<Entry>, n: int) -> bool {
    forall|i: int| 0 <= i < n ==> same_entry(#[trigger] out[i], es[i])
}

/// `out` is the entries `es`, in the same order.
pub open(super) spec fn same(out: Seq<Entry>, es: Seq<Entry>) -> bool {
    out.len() == es.len() && agree(out, es, es.len() as int)
}

/// The contract of `entries`. What it returns lies in the page and is whole changes. And the page that the writers
/// made is accepted under the name `seal` gave it, with its entries in their order, if their changes are whole.
pub open(super) spec fn entries_post(p: &[u8], named: ChildRef, r: Option<Vec<Entry>>) -> bool {
    &&& r matches Some(out) ==> entries_ok(p@, out@)
    &&& forall|es: Seq<Entry>, ats: Seq<int>| #[trigger]
        named_page(p, named, es, ats) && all_whole(es) ==> (r matches Some(out) && same(out@, es))
}

/// What holds between two entries in `entries`: `at` is where the next one begins, and `n` are read. If the page
/// holds the entries `es`, the ones read are its first `n`, and the next one begins at `at`.
pub open(super) spec fn entries_inv(p: &[u8], used: usize, at: usize, out: Seq<Entry>, n: int) -> bool {
    &&& super::HDR <= at <= used <= p.len() && used == u32_in(p, 20) as usize
    &&& entries_ok(p@, out) && out.len() == n
    &&& forall|es: Seq<Entry>, ats: Seq<int>| #[trigger]
        holds(p, used, es, ats) && all_whole(es) ==> {
            &&& n <= es.len() && at == ats[n] && agree(out, es, n)
            &&& n < es.len() ==> stored(p, used, ats[n], ats[n + 1], es[n])
        }
}

/// What holds in the inner loop of `entries`: `changes` is whole changes exactly when `rest`, not yet read, is. And
/// if they are not, `entries` may refuse the page.
pub open(super) spec fn changes_inv(p: &[u8], named: ChildRef, changes: Seq<u8>, rest: Seq<u8>) -> bool {
    whole_changes(changes) == whole_changes(rest) && (!whole_changes(changes) ==> entries_post(p, named, None))
}

/// A change of `s` names the key `k`: a put or a delete.
pub open(super) spec fn names(s: Seq<u8>, k: Seq<u8>) -> bool
    decreases s.len(),
{
    change_size(s) matches Some(n) && (key_in(s) == k || names(s.skip(n), k))
}

/// A change of `s` puts the value `v` at the key `k`.
pub open(super) spec fn puts(s: Seq<u8>, k: Seq<u8>, v: Seq<u8>) -> bool
    decreases s.len(),
{
    change_size(s) matches Some(n) && (key_in(s) == k && value_in(s) == Some(v) || puts(s.skip(n), k, v))
}

/// The two maps have the same at `k`: the same value, or both nothing.
pub open(super) spec fn same_at(a: Map<Seq<u8>, Seq<u8>>, b: Map<Seq<u8>, Seq<u8>>, k: Seq<u8>) -> bool {
    a.contains_key(k) == b.contains_key(k) && (a.contains_key(k) ==> a[k] == b[k])
}

/// The map `new` is the map `old` with the changes `s` applied. A key that no change names is as it was. A key that
/// a change puts has the value of that put: so all puts of one key have the same value, and a put wins over a delete
/// of its key, whichever comes first. Any other key that a change names is not there: the list only deletes it.
pub open(super) spec fn applied(old: Map<Seq<u8>, Seq<u8>>, new: Map<Seq<u8>, Seq<u8>>, s: Seq<u8>) -> bool {
    &&& forall|k: Seq<u8>| !#[trigger] names(s, k) ==> same_at(old, new, k)
    &&& forall|k: Seq<u8>, v: Seq<u8>| #[trigger] puts(s, k, v) ==> new.contains_pair(k, v)
    &&& forall|k: Seq<u8>| #[trigger] names(s, k) && new.contains_key(k) ==> puts(s, k, new[k])
}

/// What `apply` needs: a valid leaf.
pub open(in crate::tree) spec fn apply_pre(p: Seq<u8>) -> bool {
    valid_page(p) && is_leaf_of(p)
}

/// The contract of `apply`. `Ok`: the leaf is valid, the changes are whole, and the map of the leaf is the old one
/// with the changes applied. `Err`: nothing is said of the page.
pub open(in crate::tree) spec fn apply_post(old: Seq<u8>, new: Seq<u8>, s: Seq<u8>, r: Result<(), &'static str>) -> bool {
    r is Ok ==> leaf_still(old, new) && whole_changes(s) && applied(view_of(old), view_of(new), s)
}

/// What holds in a pass of `apply` over the changes `s`, of which `rest` is not yet read. `old` is the map before the
/// pass and `now` the map so far. The first pass leaves of a named key nothing, or the value of one of its puts. The
/// second pass only adds puts, and the map has every put that it read.
pub open(super) spec fn passing(
    old: Map<Seq<u8>, Seq<u8>>,
    now: Map<Seq<u8>, Seq<u8>>,
    s: Seq<u8>,
    rest: Seq<u8>,
    insert: bool,
) -> bool {
    &&& whole_changes(s) == whole_changes(rest)
    &&& forall|k: Seq<u8>| #[trigger] names(rest, k) ==> names(s, k)
    &&& forall|k: Seq<u8>, v: Seq<u8>| #[trigger] puts(rest, k, v) ==> puts(s, k, v)
    &&& forall|k: Seq<u8>| !#[trigger] names(s, k) ==> same_at(old, now, k)
    &&& if insert {
        &&& forall|k: Seq<u8>| #[trigger] old.contains_key(k) ==> now.contains_pair(k, old[k])
        &&& forall|k: Seq<u8>| #[trigger] now.contains_key(k) && !old.contains_key(k) ==> puts(s, k, now[k])
        &&& forall|k: Seq<u8>, v: Seq<u8>| #[trigger] puts(s, k, v) ==> puts(rest, k, v) || now.contains_pair(k, v)
    } else {
        forall|k: Seq<u8>| #[trigger] names(s, k) && now.contains_key(k) ==> names(rest, k) || puts(s, k, now[k])
    }
}

/// The invariant of the loop of `pass`: `p0` is the leaf before the pass, `p` the leaf now.
pub open(super) spec fn pass_inv(p0: Seq<u8>, p: Seq<u8>, s: Seq<u8>, rest: Seq<u8>, insert: bool) -> bool {
    leaf_still(p0, p) && passing(view_of(p0), view_of(p), s, rest, insert)
}

/// The contract of `pass`. `Ok`: the invariant holds with all changes read.
pub open(super) spec fn pass_post(
    old: Seq<u8>,
    new: Seq<u8>,
    s: Seq<u8>,
    insert: bool,
    r: Result<(), &'static str>,
) -> bool {
    r is Ok ==> pass_inv(old, new, s, Seq::empty(), insert)
}

/// The map `next` is the map `now` after a pass read the change that `rest` begins with: the same but at the key of
/// the change. The first pass leaves there nothing, or the value of the put. The second pass does nothing for a
/// delete; for a put it adds the value, or finds it there.
pub open(super) spec fn stepped(
    now: Map<Seq<u8>, Seq<u8>>,
    next: Map<Seq<u8>, Seq<u8>>,
    rest: Seq<u8>,
    insert: bool,
) -> bool {
    let k = key_in(rest);
    &&& forall|j: Seq<u8>|
        #![trigger now.contains_key(j)]
        #![trigger next.contains_key(j)]
        j != k ==> same_at(now, next, j)
    &&& match value_in(rest) {
        Some(v) => if insert {
            next.contains_pair(k, v) && (now.contains_key(k) ==> now[k] == v)
        } else {
            !next.contains_key(k) || next[k] == v
        },
        None => if insert {
            same_at(now, next, k)
        } else {
            !next.contains_key(k)
        },
    }
}

/// Such a step keeps what holds in the pass.
proof fn step_keeps(
    old: Map<Seq<u8>, Seq<u8>>,
    now: Map<Seq<u8>, Seq<u8>>,
    next: Map<Seq<u8>, Seq<u8>>,
    s: Seq<u8>,
    rest: Seq<u8>,
    insert: bool,
)
    requires
        passing(old, now, s, rest, insert),
        change_size(rest) is Some,
    ensures
        stepped(now, next, rest, insert) ==> passing(old, next, s, rest.skip(change_size(rest).unwrap()), insert),
{
    let (k, after) = (key_in(rest), rest.skip(change_size(rest).unwrap()));
    assert(names(rest, k) && (value_in(rest) matches Some(v) ==> puts(rest, k, v)));
    assert forall|j: Seq<u8>| #[trigger] names(after, j) implies names(rest, j) by {}
    assert forall|j: Seq<u8>, v: Seq<u8>| #[trigger] puts(after, j, v) implies puts(rest, j, v) by {}
}

/// The invariant of `pass` holds for the page `new` and what follows the change that `rest` begins with.
pub open(super) spec fn goes_on(p0: Seq<u8>, new: Seq<u8>, s: Seq<u8>, rest: Seq<u8>, insert: bool) -> bool {
    pass_inv(p0, new, s, rest.skip(change_size(rest).unwrap()), insert)
}

/// What holds when a writer of the page was called at the place `i` of the key of the put that `rest` begins with,
/// with its value `v`, and left the page `new`. `set_value` that gives `false` changed nothing. After `set_value`
/// in the first pass and after `insert_leaf` in the second, the pass goes on.
pub open(super) spec fn wrote(
    p0: Seq<u8>,
    p: Seq<u8>,
    new: Seq<u8>,
    s: Seq<u8>,
    rest: Seq<u8>,
    insert: bool,
    i: usize,
    v: Seq<u8>,
) -> bool {
    let k = key_in(rest);
    let on = goes_on(p0, new, s, rest, insert);
    &&& place(p, k, i as int, true) && set_value_post(p, new, i, v, false) ==> new == p
    &&& place(p, k, i as int, true) && set_value_post(p, new, i, v, true) && !insert ==> on
    &&& place(p, k, i as int, false) && insert_leaf_post(p, new, i, k, v, true) && insert ==> on
}

/// The hint in `pass`, before a change is read. `k` is the key of the change that `rest` begins with and `x` its
/// value. Whatever `search` finds, the writers of the page may be called as `pass` calls them, and the pass goes on:
/// with the page as it is where `pass` does nothing, and with the page `new` that a writer leaves.
pub proof fn reads_one(p0: Seq<u8>, p: &[u8], s: Seq<u8>, rest: Seq<u8>, insert: bool)
    requires
        pass_inv(p0, p@, s, rest, insert),
    ensures
        max_entry_pre(p.len()),
        change_size(rest) is Some ==> {
            // not as one tuple: a trigger would then hold the tuple, and never match
            let k = key_in(rest);
            let x = value_in(rest);
            let stays = goes_on(p0, p@, s, rest, insert);
            &&& forall|i: usize| #[trigger]
                place(p@, k, i as int, true) ==> {
                    &&& value_pre(p, i) && set_value_pre(p@, i) && remove_pre(p@, i)
                    &&& insert && (x matches Some(v) ==> v =~= value_of(p@, i as int)) ==> stays
                }
            &&& forall|i: usize| #[trigger]
                place(p@, k, i as int, false) ==> {
                    &&& x is Some && k.len() <= max_key_of(p.len() as int) ==> insert_leaf_pre(p@, i, k, x.unwrap())
                    &&& !insert || x is None ==> stays
                }
            &&& forall|i: usize, new: Seq<u8>, v: Seq<u8>|
                #![trigger set_value_post(p@, new, i, v, false)]
                #![trigger set_value_post(p@, new, i, v, true)]
                #![trigger insert_leaf_post(p@, new, i, k, v, true)]
                x == Some(v) ==> wrote(p0, p@, new, s, rest, insert, i, v)
            &&& forall|i: usize, new: Seq<u8>| #[trigger]
                remove_post(p@, new, i) && place(p@, k, i as int, true) && !insert
                    ==> goes_on(p0, new, s, rest, insert)
        },
{
    let none = Seq::<u8>::empty();
    leaf_changes(p, none, none, 0, none);
    if change_size(rest) is Some {
        let (k, x) = (key_in(rest), value_in(rest));
        let (old, now) = (view_of(p0), view_of(p@));
        let stays = goes_on(p0, p@, s, rest, insert);
        step_keeps(old, now, now, s, rest, insert);
        assert forall|i: usize| #[trigger] place(p@, k, i as int, true) implies {
            &&& value_pre(p, i) && set_value_pre(p@, i) && remove_pre(p@, i)
            &&& insert && (x matches Some(v) ==> v =~= value_of(p@, i as int)) ==> stays
        } by {
            leaf_changes(p, none, k, i, none);
        }
        assert forall|i: usize| #[trigger] place(p@, k, i as int, false) implies {
            &&& x is Some && k.len() <= max_key_of(p.len() as int) ==> insert_leaf_pre(p@, i, k, x.unwrap())
            &&& !insert || x is None ==> stays
        } by {
            leaf_changes(p, none, k, i, if x is Some { x.unwrap() } else { none });
        }
        assert forall|i: usize, new: Seq<u8>, v: Seq<u8>|
            #![trigger set_value_post(p@, new, i, v, false)]
            #![trigger set_value_post(p@, new, i, v, true)]
            #![trigger insert_leaf_post(p@, new, i, k, v, true)]
            x == Some(v) implies wrote(p0, p@, new, s, rest, insert, i, v) by {
            leaf_changes(p, new, k, i, v);
            step_keeps(old, now, view_of(new), s, rest, insert);
        }
        assert forall|i: usize, new: Seq<u8>| #[trigger]
            remove_post(p@, new, i) && place(p@, k, i as int, true) && !insert implies goes_on(p0, new, s, rest, insert)
        by {
            leaf_changes(p, new, k, i, none);
            step_keeps(old, now, view_of(new), s, rest, insert);
        }
    }
}

// `apply` as `Core::install` uses it, for one entry of a chain after the other: a leaf with changes applied is a leaf
// that takes the next changes. If the contract loses that, Verus refuses this. `applied_examples` checks what it says of
// the map.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn apply_keeps_its_contract(p: &mut [u8], first: &[u8], second: &[u8], k: &[u8])
    requires
        apply_pre(old(p)@),
{
    if super::apply(p, first).is_ok() {
        assert(whole_changes(first@) && applied(view_of(old(p)@), view_of(p@), first@));
        assert(!names(first@, k@) ==> same_at(view_of(old(p)@), view_of(p@), k@));
        let _ = super::apply(p, second);
    }
}

/// The contract on single changes, where it leaves one map only; and on a put with a delete of its key after it,
/// where the put wins.
proof fn applied_examples(old: Map<Seq<u8>, Seq<u8>>, new: Map<Seq<u8>, Seq<u8>>, s: Seq<u8>)
    requires
        applied(old, new, s),
        change_size(s) is Some,
    ensures
        change_size(s) == Some(s.len() as int) ==> new == match value_in(s) {
            Some(v) => old.insert(key_in(s), v),
            None => old.remove(key_in(s)),
        },
        ({
            let t = s.skip(change_size(s).unwrap());
            value_in(s) is Some && change_size(t) is Some && key_in(t) == key_in(s) && value_in(t) is None
                ==> new.contains_pair(key_in(s), value_in(s).unwrap())
        }),
{
    let (k, t) = (key_in(s), s.skip(change_size(s).unwrap()));
    assert(names(s, k) && (value_in(s) matches Some(v) ==> puts(s, k, v)));
    if change_size(s) == Some(s.len() as int) {
        assert(t.len() == 0);
        let one = match value_in(s) {
            Some(v) => old.insert(k, v),
            None => old.remove(k),
        };
        assert forall|j: Seq<u8>| #[trigger]
            new.contains_key(j) == one.contains_key(j) && (new.contains_key(j) ==> new[j] == one[j]) by {
            assert(!names(t, j) && !puts(t, k, new[k]));
            assert(if j != k { !names(s, j) } else { new.contains_key(k) ==> puts(s, k, new[k]) });
        }
        assert(new =~= one);
    }
}

/// The contracts on plain numbers, so that a slip in the format shows here.
proof fn examples(s: Seq<u8>) {
    assert(whole_changes(seq![]));
    assert(!whole_changes(seq![3u8, 0, 0, 0, 0]));  // no change is a 3
    if len_at(s, 1) == 1 && len_at(s, 3) == 2 {
        assert(s.len() == 4 && s[0] == 2 ==> change_size(s) == Some(4int));
        assert(s.len() == 3 && s[0] == 2 ==> change_size(s) is None);  // the key is cut off
        assert(s.len() == 20 && s[0] == 1 ==> change_size(s) == Some(8int));  // more follows
        assert(s.len() == 7 && s[0] == 1 ==> change_size(s) is None);  // one byte short
    }
}

// If `entries` loses its contract, Verus refuses this call. Without it, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn entries_keeps_its_contract(p: &[u8], named: crate::tree::page::ChildRef) -> (r: Option<Vec<Entry<'_>>>)
    requires
        has_header(p),
    ensures
        entries_post(p, named, r),
{
    super::entries(p, named)
}

/// What `append` writes as the length is what `entries` reads.
proof fn len_word_reads(n: u32, restart: bool)
    requires
        n < super::RESTART,
    ensures
        ({
            let w = n | if restart { super::RESTART } else { 0u32 };
            w & !super::RESTART == n && (w & super::RESTART != 0) == restart
        }),
{
    assert(1u32 << 31 == 0x8000_0000u32) by (bit_vector);
    let flag = if restart { 0x8000_0000u32 } else { 0u32 };
    assert((n | flag) & !0x8000_0000u32 == n && ((n | flag) & 0x8000_0000u32 != 0) == restart) by (bit_vector)
        requires
            n < 0x8000_0000u32,
            flag == if restart { 0x8000_0000u32 } else { 0u32 },
    ;
}

/// An `append` that returned `true` keeps the invariant, with the entry at the end.
proof fn appended(before: &[u8], p: &[u8], used: usize, now: usize, e: Entry, es: Seq<Entry>, ats: Seq<int>)
    requires
        holds(before, used, es, ats),
        append_post(before, p, used, now, e, true),
    ensures
        holds(p, now, es.push(e), ats.push(now as int)),
{
    let (es2, ats2) = (es.push(e), ats.push(now as int));
    len_word_reads(e.changes.len() as u32, e.restart);
    assert forall|i: int| 0 <= i < es2.len() implies stored(p, now, ats2[i], ats2[i + 1], #[trigger] es2[i]) by {
        if i < es.len() {
            assert(stored(before, used, ats[i], ats[i + 1], es[i]));
            assert(p@.subrange(ats[i] + super::ENTRY_HDR, ats[i + 1]) =~= before@.subrange(
                ats[i] + super::ENTRY_HDR,
                ats[i + 1],
            ));
        }
    }
}

/// A `seal` of a page with the invariant gives the page that `entries` takes under the name of `seal`.
proof fn sealed_page(before: &[u8], p: &[u8], addr: u64, used: usize, crc: u32, es: Seq<Entry>, ats: Seq<int>)
    requires
        holds(before, used, es, ats),
        seal_post(before, p, addr, used, crc),
    ensures
        named_page(p, ChildRef { addr, crc }, es, ats),
{
    assert forall|i: int| 0 <= i < es.len() implies stored(p, used, ats[i], ats[i + 1], #[trigger] es[i]) by {
        assert(stored(before, used, ats[i], ats[i + 1], es[i]));
        assert(p@.subrange(ats[i] + super::ENTRY_HDR, ats[i + 1]) =~= before@.subrange(
            ats[i] + super::ENTRY_HDR,
            ats[i + 1],
        ));
    }
}

/// The round trip. A page made by `start`, the appends of `list` up to the first that does not fit, and `seal` at
/// `addr` is accepted by `entries` under the address and the checksum of `seal`, and `entries` gives the same
/// entries in the same order. The first number returned is how many were appended: all, or the next one does not fit.
#[expect(dead_code, reason = "only Verus reads it")]
fn a_delta_page_round_trips<'a>(p: &'a mut [u8], addr: u64, list: &[Entry<'_>]) -> (r: (usize, Option<Vec<Entry<'a>>>))
    requires
        super::HDR <= old(p).len() <= super::RESTART,
        all_whole(list@),
    ensures
        r.0 <= list.len(),
        r.0 < list.len() ==> u32_in(final(p), 20) + super::ENTRY_HDR + list[r.0 as int].changes.len() > old(p).len(),
        (r.1 matches Some(out) && same(out@, list@.take(r.0 as int))),
{
    let mut used = super::start(p);
    let ghost ats = seq![super::HDR as int];
    let mut taken = 0;
    while taken < list.len()
        invariant
            taken <= list.len(),
            p.len() == old(p).len(),
            holds(p, used, list@.take(taken as int), ats),
        ensures
            taken < list.len() ==> used + super::ENTRY_HDR + list[taken as int].changes.len() > p.len(),
        decreases list.len() - taken,
    {
        let ghost (p1, used1): (&[u8], usize) = (&*p, used);
        if !super::append(p, &mut used, list[taken]) {
            break ;
        }
        proof {
            appended(p1, p, used1, used, list[taken as int], list@.take(taken as int), ats);
            assert(list@.take(taken as int).push(list[taken as int]) =~= list@.take(taken + 1));
            ats = ats.push(used as int);
        }
        taken += 1;
    }
    let ghost p2: &[u8] = &*p;
    let crc = super::seal(p, addr, used);
    proof {
        sealed_page(p2, p, addr, used, crc, list@.take(taken as int), ats);
    }
    (taken, super::entries(p, ChildRef { addr, crc }))
}

} // verus!
