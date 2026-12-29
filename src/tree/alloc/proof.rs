//! What Verus proves about [`Bitmap`]: it never hands out a page that is in use, and it knows how many are free. Only
//! the feature `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts.
//!
//! The model of a map is the set of the pages in use, `in_use`. `inv` ties the fields to it. Each function has
//! its contract here, as `<function>_pre` and `<function>_post`; the lemmas they need are at the end.
//!
//! [`Changes`] has the same model, through its base: `pages_of`, with `changes_inv`. Its `set` and `clear` do to that
//! set what those of the map do to `in_use`, and `apply` makes it the `in_use` of the base.
//!
//! Three functions here state what a checkpoint and a reopen rely on:
//!
//! | Function | It shows |
//! |---|---|
//! | `changed_words_are_the_map` | What `take_changed` gives is, on the bitmap of the checkpoint before, the map |
//! | `bytes_give_the_map_back` | `from_bytes` reads what `to_bytes` wrote |
//! | `runs_turn_the_base_into_the_bitmap` | Toggling the `runs` of a change list in the base gives the changed bitmap |
//!
//! Not proven: that the callers keep what the contracts ask, and that `changed` has each word once.

use vstd::prelude::*;

use super::{Bitmap, Changes, run, unpack_run};

verus! {

/// The bit of page `a` in `words` is set. `a` may be past the last page.
pub open(super) spec fn bit(words: Seq<u64>, a: int) -> bool {
    words[a / 64] >> ((a % 64) as u64) & 1 == 1
}

/// The addresses below `pages` whose bit is set.
pub open(super) spec fn set_bits(words: Seq<u64>, pages: u64) -> Set<int> {
    vstd::set_lib::set_int_range(0, pages as int).filter(|a: int| bit(words, a))
}

/// Every page of the map.
pub open(super) spec fn all_pages(m: Bitmap) -> Set<int> {
    vstd::set_lib::set_int_range(0, m.pages as int)
}

/// The pages in use.
pub open(super) spec fn in_use(m: Bitmap) -> Set<int> {
    set_bits(m.words@, m.pages)
}

/// How many groups of `per` it takes to hold `n`.
pub open(super) spec fn groups(n: u64, per: int) -> int {
    (n + per - 1) / per
}

/// What always holds of a map.
pub open(super) spec fn inv(m: Bitmap) -> bool {
    // a bit for each page, and a mark for each word
    &&& m.words.len() == groups(m.pages, 64)
    &&& m.marks.len() == groups(m.pages, 4096)
    &&& m.hint <= m.pages
    &&& m.used == in_use(m).len()
    &&& m.used <= m.pages
    // no bit is set past the last page
    &&& forall|a: int| m.pages <= a < m.words.len() * 64 ==> !#[trigger] bit(m.words@, a)
    &&& notes_ok(m)
}

/// What always holds of the notes of what changed: a word in the list is a word of the map, and a word with a mark is
/// in the list.
pub open(super) spec fn notes_ok(m: Bitmap) -> bool {
    &&& m.words.len() <= m.marks.len() * 64
    &&& forall|k: int| 0 <= k < m.changed.len() ==> #[trigger] m.changed[k] < m.words.len()
    &&& forall|i: int| 0 <= i < m.marks.len() * 64 && #[trigger] bit(m.marks@, i) ==> m.changed@.contains(i as usize)
}

/// The list and the marks of a map that was just made.
pub open(super) spec fn no_note(m: Bitmap) -> bool {
    &&& m.words.len() == groups(m.pages, 64)
    &&& m.marks.len() == groups(m.pages, 4096)
    &&& m.changed.len() == 0
    &&& forall|j: int| 0 <= j < m.marks.len() ==> m.marks[j] == 0
}

/// Every word in which `m` differs from `base`, a map of the same pages, is noted as changed.
pub open(super) spec fn noted(m: Bitmap, base: Bitmap) -> bool {
    &&& m.pages == base.pages
    &&& m.words.len() == base.words.len()
    &&& forall|i: int| 0 <= i < m.words.len() && #[trigger] m.words[i] != base.words[i] ==> m.changed@.contains(i as usize)
}

/// From `old` to `new` the notes only grow, and each word that is another one now is noted.
pub open(super) spec fn notes_grow(old: Bitmap, new: Bitmap) -> bool {
    &&& new.words.len() == old.words.len()
    &&& forall|i: usize| old.changed@.contains(i) ==> new.changed@.contains(i)
    &&& forall|i: int| 0 <= i < new.words.len() && #[trigger] new.words[i] != old.words[i] ==> new.changed@.contains(i as usize)
}

pub open(super) spec fn has_free_post(word: u64, r: bool) -> bool {
    r == (word != u64::MAX)
}

/// The words fit in memory. With a 64-bit `usize` this is always true.
pub open(super) spec fn new_pre(pages: u64) -> bool {
    groups(pages, 64) <= usize::MAX
}

pub open(super) spec fn new_post(pages: u64, r: Bitmap) -> bool {
    inv(r) && r.pages == pages && in_use(r) == Set::<int>::empty()
}

/// The bits set in `words` from bit `from` on, also those past the last page of a map.
pub open(super) spec fn ones(words: Seq<u64>, from: int) -> Set<int> {
    vstd::set_lib::set_int_range(from, words.len() as int * 64).filter(|a: int| bit(words, a))
}

/// The word that the 8 bytes from `i * 8` on hold, the lowest byte first.
pub open(super) spec fn word_in(bytes: Seq<u8>, i: int) -> u64 {
    vstd::bytes::spec_u64_from_le_bytes(
        seq![
            bytes[i * 8],
            bytes[i * 8 + 1],
            bytes[i * 8 + 2],
            bytes[i * 8 + 3],
            bytes[i * 8 + 4],
            bytes[i * 8 + 5],
            bytes[i * 8 + 6],
            bytes[i * 8 + 7],
        ],
    )
}

/// The words that `bytes` hold.
pub open(super) spec fn words_in(bytes: Seq<u8>) -> Seq<u64> {
    Seq::new(bytes.len() / 8, |i: int| word_in(bytes, i))
}

/// `bytes` are the bytes of a map of `pages` pages: a word for each 64 pages, and no bit set past the last page.
pub open(super) spec fn bytes_fit(bytes: Seq<u8>, pages: u64) -> bool {
    bytes.len() == groups(pages, 64) * 8 && none_past(words_in(bytes), pages)
}

/// For any bytes and any page count. `Some`: exactly for the bytes of a map of `pages` pages, and then the map that has
/// these words, without a note of a change. `alloc` may be called on it.
pub open(super) spec fn from_bytes_post(bytes: &[u8], pages: u64, r: Option<Bitmap>) -> bool {
    match r {
        Some(m) => {
            &&& inv(m) && m.pages == pages && m.changed.len() == 0
            &&& bytes.len() == m.words.len() * 8 && m.words@ =~= words_in(bytes@)
        },
        None => !bytes_fit(bytes@, pages),
    }
}

/// The bytes fit in memory. With a 64-bit `usize` this is always true of a valid map.
pub open(super) spec fn byte_len_pre(m: Bitmap) -> bool {
    m.words.len() * 8 <= usize::MAX
}

pub open(super) spec fn byte_len_post(m: Bitmap, r: usize) -> bool {
    r == m.words.len() * 8
}

pub open(super) spec fn pages_post(m: Bitmap, r: u64) -> bool {
    r == m.pages
}

/// The same number of pages and the same words: for valid maps, the same pages in use.
pub open(super) spec fn eq_post(a: Bitmap, b: Bitmap, r: bool) -> bool {
    r == (a.pages == b.pages && a.words@ =~= b.words@)
}

// only Verus has `std_specs`: a build with the feature alone must not see this
#[cfg(verus_only)]
impl vstd::std_specs::cmp::PartialEqSpecImpl for Bitmap {
    open spec fn obeys_eq_spec() -> bool {
        true
    }

    open(super) spec fn eq_spec(&self, other: &Bitmap) -> bool {
        self.pages == other.pages && self.words@ =~= other.words@
    }
}

/// 8 bytes for each word, and `from_bytes` reads the words back.
pub open(super) spec fn to_bytes_post(m: Bitmap, r: Vec<u8>) -> bool {
    r.len() == m.words.len() * 8 && words_in(r@) =~= m.words@
}

/// In the loop of `to_bytes`, after `n` words: their bytes are written.
pub open(super) spec fn to_bytes_inv(m: Bitmap, bytes: Vec<u8>, n: int) -> bool {
    &&& 0 <= n <= m.words.len()
    &&& bytes.len() == n * 8
    &&& forall|j: int| 0 <= j < n ==> word_in(bytes@, j) == #[trigger] m.words[j]
}

/// No bit of `words` is set past the last page.
pub open(super) spec fn none_past(words: Seq<u64>, pages: u64) -> bool {
    forall|a: int| pages <= a < words.len() * 64 ==> !#[trigger] bit(words, a)
}

/// In the loop of `from_bytes`, before the word `i`: the words so far are as `inv` wants them, and `used` counts their
/// bits. `bytes` has all `len` words.
pub open(super) spec fn from_bytes_inv(bytes: &[u8], words: Vec<u64>, pages: u64, used: u64, i: usize, len: usize) -> bool {
    &&& len == groups(pages, 64) && len * 8 == bytes.len()
    &&& words.len() == i
    &&& forall|j: int| 0 <= j < i ==> #[trigger] words[j] == word_in(bytes@, j)
    &&& none_past(words@, pages)
    &&& used == ones(words@, 0).len() && used <= pages
}

pub open(super) spec fn mark_pre(m: Bitmap, i: usize) -> bool {
    notes_ok(m) && i < m.words.len()
}

/// Only the notes of what changed are different: word `i` is noted, and so is every word that was.
pub open(super) spec fn mark_post(old: Bitmap, new: Bitmap, i: usize) -> bool {
    &&& new == Bitmap { changed: new.changed, marks: new.marks, ..old }
    &&& new.marks.len() == old.marks.len()
    &&& notes_ok(new)
    &&& new.changed@.contains(i)
    &&& forall|j: usize| old.changed@.contains(j) ==> new.changed@.contains(j)
}

/// The words that changed, as they are, and no word is noted any more.
pub open(super) spec fn take_changed_post(old: Bitmap, new: Bitmap, r: Changes) -> bool {
    &&& inv(new)
    &&& new == Bitmap { changed: new.changed, marks: new.marks, ..old }
    &&& new.changed@.len() == 0
    &&& taken(old, r.words)
}

/// `words` has the words of `m` that are noted as changed.
pub open(super) spec fn taken(m: Bitmap, words: std::collections::BTreeMap<usize, u64>) -> bool {
    &&& vstd::std_specs::btree::btree_map_wf(&words)
    &&& forall|i: usize| #![trigger words@.contains_key(i)] #![trigger m.changed@.contains(i)] words@.contains_key(i) <==> m.changed@.contains(i)
    &&& forall|i: usize| #[trigger] words@.contains_key(i) ==> words@[i] == m.words[i as int]
}

/// In the loop of `take_changed`, after `n` words of the list: `words` has these, and only the later ones have a mark.
pub open(super) spec fn take_changed_inv(old: Bitmap, m: Bitmap, words: std::collections::BTreeMap<usize, u64>, n: int) -> bool {
    &&& inv(old)
    &&& m == Bitmap { marks: m.marks, ..old }
    &&& m.marks.len() == old.marks.len()
    &&& 0 <= n <= old.changed.len()
    &&& vstd::std_specs::btree::btree_map_wf(&words)
    &&& forall|i: usize| words@.contains_key(i) <==> exists|k: int| 0 <= k < n && #[trigger] old.changed[k] == i
    &&& forall|i: usize| #[trigger] words@.contains_key(i) ==> words@[i] == old.words[i as int]
    &&& forall|i: int|
        0 <= i < m.marks.len() * 64 && #[trigger] bit(m.marks@, i) ==> exists|k: int|
            n <= k < old.changed.len() && #[trigger] old.changed[k] == i
}

pub open(super) spec fn free_post(m: Bitmap, r: u64) -> bool {
    r == m.pages - in_use(m).len()
}

/// For every address: one past the last page is not in use.
pub open(super) spec fn is_set_post(m: Bitmap, addr: u64, r: bool) -> bool {
    r == in_use(m).contains(addr as int)
}

/// The caller must pass a free page of the map: this is a `requires`, not a checked path. The `assert!` in the body
/// stays for callers that Verus does not check.
pub open(super) spec fn set_pre(m: Bitmap, addr: u64) -> bool {
    inv(m) && addr < m.pages && !in_use(m).contains(addr as int)
}

/// `addr` is in use, and nothing else changed but the notes of what changed.
pub open(super) spec fn set_post(old: Bitmap, new: Bitmap, addr: u64) -> bool {
    one_more(old, new, addr) && notes_grow(old, new)
}

/// The part of `set_post` about the pages.
pub open(super) spec fn one_more(old: Bitmap, new: Bitmap, addr: u64) -> bool {
    inv(new) && (new.pages, new.hint) == (old.pages, old.hint) && in_use(new) == in_use(old).insert(addr as int)
}

/// The caller must pass a page in use, as for `set`.
pub open(super) spec fn clear_pre(m: Bitmap, addr: u64) -> bool {
    inv(m) && in_use(m).contains(addr as int)
}

/// `addr` is free, and nothing else changed but the notes of what changed.
pub open(super) spec fn clear_post(old: Bitmap, new: Bitmap, addr: u64) -> bool {
    one_less(old, new, addr) && notes_grow(old, new)
}

/// The part of `clear_post` about the pages.
pub open(super) spec fn one_less(old: Bitmap, new: Bitmap, addr: u64) -> bool {
    inv(new) && (new.pages, new.hint) == (old.pages, old.hint) && in_use(new) == in_use(old).remove(addr as int)
}

/// `Some`: a page of the map that was free and is in use now; no other page changed. `None`: exactly when every page
/// is in use, and nothing changed.
pub open(super) spec fn alloc_post(old: Bitmap, new: Bitmap, r: Option<u64>) -> bool {
    match r {
        Some(a) => {
            &&& a < old.pages && !in_use(old).contains(a as int)
            &&& inv(new) && new.pages == old.pages && in_use(new) == in_use(old).insert(a as int)
            &&& notes_grow(old, new)
        },
        None => in_use(old) =~= all_pages(old) && new == old,
    }
}

pub open(super) spec fn first_free_pre(m: Bitmap, range: std::ops::Range<usize>) -> bool {
    inv(m) && range.start <= range.end <= m.words.len()
}

pub open(super) spec fn first_free_post(m: Bitmap, range: std::ops::Range<usize>, r: Option<u64>) -> bool {
    match r {
        Some(a) => a < m.pages && !in_use(m).contains(a as int),
        None => forall|a: int| range.start * 64 <= a < range.end * 64 && a < m.pages ==> #[trigger] bit(m.words@, a),
    }
}

/// The longest run and the highest address that 8 bytes of a change list hold.
pub open(super) spec fn run_pre(addr: u64, len: u64) -> bool {
    addr <= super::RUN_ADDR && 1 <= len <= super::MAX_RUN
}

/// What `unpack_run` gives for `run`.
pub open(super) spec fn unpacked(run: u64) -> (u64, u64) {
    (run & super::RUN_ADDR, ((run >> 48) + 1) as u64)
}

/// `unpack_run` gives back what was packed.
pub open(super) spec fn run_post(addr: u64, len: u64, r: u64) -> bool {
    unpacked(r) == (addr, len)
}

/// For every 8 bytes, also those that `run` did not pack.
pub open(super) spec fn unpack_run_post(run: u64, r: (u64, u64)) -> bool {
    r == unpacked(run)
}

/// The pages in use in `new` are those of `old`, with each page from `from` up to `to` turned over. Nothing else
/// changed but the count and the notes of what changed.
pub open(super) spec fn toggled(old: Bitmap, new: Bitmap, from: u64, to: int) -> bool {
    &&& inv(new)
    &&& (new.pages, new.hint) == (old.pages, old.hint)
    &&& forall|a: int| #[trigger] in_use(new).contains(a) == (in_use(old).contains(a) != (from <= a < to))
    &&& notes_grow(old, new)
}

/// In the loop of `toggle`, before the page `a`: the pages before it are turned over, and the rest of the run are
/// pages of the map.
pub open(super) spec fn toggle_inv(old: Bitmap, new: Bitmap, addr: u64, a: u64, end: u64) -> bool {
    toggled(old, new, addr, a as int) && end <= new.pages
}

/// `true`: exactly when the run ends inside the map, and then exactly its pages changed. `false`:
/// nothing changed.
pub open(super) spec fn toggle_post(old: Bitmap, new: Bitmap, addr: u64, len: u64, r: bool) -> bool {
    &&& r == (addr + len <= old.pages)
    &&& if r { toggled(old, new, addr, addr + len) } else { new == old }
}

/// The words of the bitmap that `c` is on `base`: a changed word where `c` has one, else the word of the base.
pub open(super) spec fn words_of(c: Changes, base: Bitmap) -> Seq<u64> {
    Seq::new(base.words.len() as nat, |i: int| if c.words@.contains_key(i as usize) { c.words@[i as usize] } else { base.words[i] })
}

/// The pages in use in the bitmap that `c` is on `base`.
pub open(super) spec fn pages_of(c: Changes, base: Bitmap) -> Set<int> {
    set_bits(words_of(c, base), base.pages)
}

/// What always holds of changed words and their base.
pub open(super) spec fn changes_inv(c: Changes, base: Bitmap) -> bool {
    &&& inv(base)
    &&& vstd::std_specs::btree::btree_map_wf(&c.words)
    &&& forall|i: usize| c.words@.contains_key(i) ==> i < base.words.len()
    &&& forall|a: int| base.pages <= a < base.words.len() * 64 ==> !#[trigger] bit(words_of(c, base), a)
}

pub open(super) spec fn word_pre(c: Changes, base: Bitmap, addr: u64) -> bool {
    changes_inv(c, base) && addr < base.pages
}

pub open(super) spec fn word_post(c: Changes, base: Bitmap, addr: u64, r: (usize, u64, u64)) -> bool {
    r == ((addr / 64) as usize, words_of(c, base)[addr as int / 64], 1u64 << (addr % 64))
}

pub open(super) spec fn changes_set_pre(c: Changes, base: Bitmap, addr: u64) -> bool {
    changes_inv(c, base) && addr < base.pages && !pages_of(c, base).contains(addr as int)
}

pub open(super) spec fn changes_set_post(old: Changes, new: Changes, base: Bitmap, addr: u64) -> bool {
    changes_inv(new, base) && pages_of(new, base) == pages_of(old, base).insert(addr as int)
}

pub open(super) spec fn changes_clear_pre(c: Changes, base: Bitmap, addr: u64) -> bool {
    changes_inv(c, base) && pages_of(c, base).contains(addr as int)
}

pub open(super) spec fn changes_clear_post(old: Changes, new: Changes, base: Bitmap, addr: u64) -> bool {
    changes_inv(new, base) && pages_of(new, base) == pages_of(old, base).remove(addr as int)
}

pub open(super) spec fn changes_to_bytes_pre(c: Changes, base: Bitmap) -> bool {
    changes_inv(c, base) && byte_len_pre(base)
}

/// The bytes that `Bitmap::to_bytes` gives for the bitmap that `c` is on `base`.
pub open(super) spec fn changes_to_bytes_post(c: Changes, base: Bitmap, r: Vec<u8>) -> bool {
    r.len() == base.words.len() * 8 && words_in(r@) =~= words_of(c, base)
}

/// In the loop of `Changes::to_bytes`, after `n` words: these read as the ones of `c`, the others still as the ones of
/// the base.
pub open(super) spec fn changes_to_bytes_inv(c: Changes, base: Bitmap, bytes: Vec<u8>, seq: Seq<(&usize, &u64)>, n: int) -> bool {
    &&& changes_inv(c, base)
    &&& in_order(c, seq)
    &&& 0 <= n <= seq.len()
    &&& bytes.len() == base.words.len() * 8
    &&& forall|j: int|
        0 <= j < base.words.len() ==> #[trigger] word_in(bytes@, j) == if exists|k: int| 0 <= k < n && *(#[trigger] seq[k]).0 == j {
            words_of(c, base)[j]
        } else {
            base.words[j]
        }
}

/// The words of `c` as the loop of `apply` meets them: each word of `c` is in `seq`, and nothing else is.
pub open(super) spec fn in_order(c: Changes, seq: Seq<(&usize, &u64)>) -> bool {
    &&& forall|k: int| 0 <= k < seq.len() ==> c.words@.contains_key(*(#[trigger] seq[k]).0) && c.words@[*seq[k].0] == *seq[k].1
    &&& forall|i: usize| c.words@.contains_key(i) ==> exists|k: int| 0 <= k < seq.len() && *(#[trigger] seq[k]).0 == i
}

/// In the loop of `apply`, after `n` words: these words are the ones of `c`, the others are still the ones of the
/// base, and the map is a valid one.
pub open(super) spec fn apply_inv(c: Changes, old: Bitmap, new: Bitmap, seq: Seq<(&usize, &u64)>, n: int) -> bool {
    &&& changes_inv(c, old)
    &&& in_order(c, seq)
    &&& 0 <= n <= seq.len()
    &&& inv(new)
    &&& (new.pages, new.hint, new.words.len(), new.marks.len()) == (old.pages, old.hint, old.words.len(), old.marks.len())
    &&& forall|j: int|
        0 <= j < new.words.len() ==> #[trigger] new.words[j] == if exists|k: int| 0 <= k < n && *(#[trigger] seq[k]).0 == j {
            words_of(c, old)[j]
        } else {
            old.words[j]
        }
}

/// The base is the bitmap that `c` was on it, with the same hint. Of the notes of what changed this says nothing.
pub open(super) spec fn apply_post(c: Changes, old: Bitmap, new: Bitmap) -> bool {
    inv(new) && (new.pages, new.hint) == (old.pages, old.hint) && new.words@ =~= words_of(c, old)
}

// Uses each contract. Without these calls Verus would say nothing if a function lost its attribute line: it would only
// verify less. It also shows that the contracts say enough to follow a map of two pages.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn contracts_are_kept() {
    let mut m = Bitmap::new(2);
    let first = m.alloc();
    assert(first.is_some());
    let second = m.alloc();
    assert(second.is_some() && second != first);
    let third = m.alloc();
    assert(third.is_none());
    m.clear(1);
    let free = m.free();
    assert(free == 1);
    let past_the_end = m.is_set(2);
    assert(!past_the_end);
    let again = m.alloc();
    assert(again == Some(1u64));
    m.clear(0);
    m.set(0);
    let none = m.free();
    assert(none == 0);
    proof {
        run_limits();
    }
    let r = run(1, 1);
    let (addr, len) = unpack_run(r);
    assert((addr, len) == (1u64, 1u64));
    let ghost before = m;
    let past = m.toggle(1, 2);
    assert(!past && m == before);
    let once = m.toggle(addr, len);
    let is_free = m.is_set(1);
    assert(once && !is_free);
    let twice = m.toggle(addr, len);
    proof {
        toggled_twice(before, m, addr, len);
    }
    assert(twice && m.words@ == before.words@ && m.used == before.used);
}

// `from_bytes` asks nothing of its caller, and `alloc` may be called on what it gives.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn from_bytes_keeps_its_contract(bytes: &[u8], pages: u64) {
    if let Some(mut m) = Bitmap::from_bytes(bytes, pages) {
        assert(bytes_fit(bytes@, pages));
        let free = m.free();
        let page = m.alloc();
        assert(page.is_some() ==> page.unwrap() < pages);
        assert(free > 0 ==> page.is_some());
    }
}

// `toggle_runs` takes any bytes, and the map that it leaves is a valid one, also after a bad run.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn toggle_runs_keeps_its_contract(m: &mut Bitmap, bytes: &[u8])
    requires
        inv(*old(m)),
{
    let ghost before = *m;
    let ok = m.toggle_runs(bytes);
    assert(ok == runs_fit(bytes@, before.pages));
    assert(ok ==> runs_toggled(before, *m, words_in(bytes@)));
    let free = m.free();
}

// Uses each contract of `Changes`, as `contracts_are_kept` does for the map, and states what they are for: `direct` is
// the bitmap that `c` is on `base`. The same calls go to both, the short way through `c` and `apply` and the long way
// to `direct`, and give the same words and the same count. `calls` are the pages of the calls, in order: whether a page
// is free or in use says which call is allowed, so this is every sequence of allowed calls.
#[expect(dead_code, reason = "only Verus reads it")]
fn changes_equal_direct_calls(c: Changes, base: &mut Bitmap, direct: &mut Bitmap, calls: &[u64])
    requires
        changes_inv(c, *old(base)),
        inv(*old(direct)),
        old(direct).pages == old(base).pages,
        in_use(*old(direct)) == pages_of(c, *old(base)),
        forall|i: int| 0 <= i < calls.len() ==> #[trigger] calls[i] < old(base).pages,
    ensures
        (final(base).pages, final(base).used, final(base).words@) == (
            final(direct).pages,
            final(direct).used,
            final(direct).words@,
        ),
{
    let mut c = c;
    for &addr in it: calls.iter()
        invariant
            it.seq() == calls@.as_ref(),
            changes_inv(c, *base),
            inv(*direct),
            direct.pages == base.pages,
            in_use(*direct) == pages_of(c, *base),
            forall|i: int| 0 <= i < calls.len() ==> #[trigger] calls[i] < base.pages,
    {
        if direct.is_set(addr) {
            c.clear(base, addr);
            direct.clear(addr);
        } else {
            c.set(base, addr);
            direct.set(addr);
        }
    }
    c.apply(base);
    proof {
        same_words(*base, *direct);
    }
}

// `changes_inv` can hold: without a changed word, the bitmap is the base itself.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn no_changes_are_the_base(base: &Bitmap)
    requires
        inv(*base),
{
    let c = Changes { words: std::collections::BTreeMap::new() };
    assert(words_of(c, *base) =~= base.words@);
    assert(changes_inv(c, *base) && pages_of(c, *base) == in_use(*base));
}

/// A map whose words are all zero has no page in use, and no bit set past the last page.
pub(super) proof fn zeros_are_free()
    ensures
        forall|m: Bitmap|
            (forall|i: int| 0 <= i < m.words.len() ==> m.words[i] == 0) && m.words.len() == groups(m.pages, 64)
                ==> #[trigger] in_use(m) == Set::<int>::empty() && forall|a: int|
                0 <= a < m.words.len() * 64 ==> !#[trigger] bit(m.words@, a),
        forall|m: Bitmap| no_note(m) ==> #[trigger] notes_ok(m),
{
    no_notes();
    assert forall|m: Bitmap|
        (forall|i: int| 0 <= i < m.words.len() ==> m.words[i] == 0) && m.words.len() == groups(
            m.pages,
            64,
        ) implies #[trigger] in_use(m) == Set::<int>::empty() && forall|a: int|
        0 <= a < m.words.len() * 64 ==> !#[trigger] bit(m.words@, a) by {
        assert forall|a: int| 0 <= a < m.words.len() * 64 implies !#[trigger] bit(m.words@, a) by {
            let b = (a % 64) as u64;
            assert(0u64 >> b & 1 == 0) by (bit_vector);
        }
        assert(in_use(m) =~= Set::<int>::empty());
    }
}

/// `new` is `old` with `word` as the word of page `addr`, and `used` pages in use.
pub open(super) spec fn changed_word(old: Bitmap, new: Bitmap, addr: u64, word: u64, used: int) -> bool {
    &&& new.words@ == old.words@.update(addr as int / 64, word)
    &&& new.marks.len() == old.marks.len()
    &&& notes_ok(new)
    &&& (new.pages, new.hint, new.used as int) == (old.pages, old.hint, used)
}

/// Setting the bit of a free page is what the contract of `set` says, and the count cannot overflow.
pub(super) proof fn setting_a_bit(m: Bitmap, addr: u64)
    requires
        set_pre(m, addr),
    ensures
        m.used < m.pages,
        forall|new: Bitmap|
            changed_word(m, new, addr, m.words[addr as int / 64] | 1u64 << (addr % 64), m.used + 1)
                ==> #[trigger] one_more(m, new, addr),
{
    counts(m);
    assert forall|new: Bitmap|
        changed_word(m, new, addr, m.words[addr as int / 64] | 1u64 << (addr % 64), m.used + 1) implies #[trigger] one_more(m, new, addr) by {
        assert forall|a: int| 0 <= a < m.words.len() * 64 implies #[trigger] bit(new.words@, a) == (a == addr || bit(m.words@, a)) by {
            let (w, b, c) = (m.words[a / 64], addr % 64, (a % 64) as u64);
            assert(b < 64 && c < 64 ==> ((w | 1u64 << b) >> c & 1 == 1 <==> c == b || w >> c & 1 == 1)) by (bit_vector);
        }
        assert(in_use(new) =~= in_use(m).insert(addr as int));
    }
}

/// Clearing the bit of a page in use is what the contract of `clear` says, and the count cannot go below zero.
pub(super) proof fn clearing_a_bit(m: Bitmap, addr: u64)
    requires
        clear_pre(m, addr),
    ensures
        m.used > 0,
        forall|new: Bitmap|
            changed_word(m, new, addr, m.words[addr as int / 64] & !(1u64 << (addr % 64)), m.used - 1)
                ==> #[trigger] one_less(m, new, addr),
{
    assert(in_use(m).remove(addr as int).len() == in_use(m).len() - 1);
    assert forall|new: Bitmap|
        changed_word(m, new, addr, m.words[addr as int / 64] & !(1u64 << (addr % 64)), m.used - 1) implies #[trigger] one_less(
        m,
        new,
        addr,
    ) by {
        assert forall|a: int| 0 <= a < m.words.len() * 64 implies #[trigger] bit(new.words@, a) == (a != addr && bit(m.words@, a)) by {
            let (w, b, c) = (m.words[a / 64], addr % 64, (a % 64) as u64);
            assert(b < 64 && c < 64 ==> ((w & !(1u64 << b)) >> c & 1 == 1 <==> c != b && w >> c & 1 == 1))
                by (bit_vector);
        }
        assert(in_use(new) =~= in_use(m).remove(addr as int));
    }
}

/// The last word has as many bits set from bit `c` on as `count_ones` says.
proof fn counting_ones(words: Seq<u64>, c: u64)
    requires
        words.len() > 0,
        c < 64,
    ensures
        ones(words, words.len() * 64 - 64 + c).len() == vstd::bits::nat_count_ones((words.last() >> c) as nat),
    decreases 64 - c,
{
    let (w, a) = (words.last(), words.len() * 64 - 64 + c);
    let (here, rest) = (ones(words, a), ones(words, a + 1));
    assert(w >> c & 1 == (w >> c) % 2) by (bit_vector);
    if bit(words, a) {
        assert(here =~= rest.insert(a));
    } else {
        assert(here =~= rest);
    }
    if c < 63 {
        counting_ones(words, (c + 1) as u64);
        assert(c < 63 ==> w >> (c + 1) as u64 == (w >> c) / 2) by (bit_vector);
    } else {
        assert(rest =~= Set::<int>::empty());
        assert(w >> 63 < 2) by (bit_vector);
    }
}

/// One more word adds its ones to the count. If it has none past the last page, the count is at most the pages, so it
/// cannot overflow.
pub(super) proof fn adding_a_word(words: Seq<u64>, word: u64, pages: u64)
    requires
        words.len() < groups(pages, 64),
        none_past(words, pages),
        words.len() == pages / 64 ==> word >> (pages % 64) == 0,
    ensures
        none_past(words.push(word), pages),
        ones(words.push(word), 0).len() == ones(words, 0).len() + word.count_ones(),
        ones(words.push(word), 0).len() <= pages,
{
    let more = words.push(word);
    let (old, new) = (ones(words, 0), ones(more, words.len() as int * 64));
    assert(ones(more, 0) =~= old.union(new));
    vstd::set_lib::lemma_set_disjoint_lens(old, new);
    counting_ones(more, 0);
    assert(word >> 0 == word) by (bit_vector);
    vstd::arithmetic::power2::lemma2_to64_rest();
    vstd::bits::lemma_nat_count_ones_bound(word as nat, 64);

    assert forall|a: int| pages <= a < more.len() * 64 implies !#[trigger] bit(more, a) by {
        if a >= words.len() * 64 {
            let (p, c) = (pages % 64, (a % 64) as u64);
            assert(p <= c && c < 64 && word >> p == 0 ==> word >> c & 1 != 1) by (bit_vector);
        }
    }
    vstd::set_lib::lemma_len_subset(ones(more, 0), vstd::set_lib::set_int_range(0, pages as int));
}

/// An empty list of words has no bit set. Of the words of a whole map with none past the last page, the ones are the pages in use.
pub(super) proof fn ones_are_pages(pages: u64)
    ensures
        ones(Seq::empty(), 0).len() == 0,
        forall|words: Seq<u64>|
            words.len() == groups(pages, 64) && none_past(words, pages) ==> #[trigger] set_bits(words, pages) == ones(words, 0),
        forall|m: Bitmap| no_note(m) ==> #[trigger] notes_ok(m),
{
    no_notes();
    assert(ones(Seq::empty(), 0) =~= Set::<int>::empty());
}

/// A map of changed words with `word` as the word of page `addr`.
pub open(super) spec fn changed_change(old: Changes, new: Changes, addr: u64, word: u64) -> bool {
    new.words@ == old.words@.insert((addr / 64) as usize, word) && vstd::std_specs::btree::btree_map_wf(&new.words)
}

/// Setting the bit of a free page in a changed word is what the contract of `Changes::set` says.
pub(super) proof fn setting_a_changed_bit(c: Changes, base: Bitmap, addr: u64)
    requires
        changes_set_pre(c, base, addr),
    ensures
        words_of(c, base)[addr as int / 64] & 1u64 << (addr % 64) == 0,
        forall|new: Changes|
            changed_change(c, new, addr, words_of(c, base)[addr as int / 64] | 1u64 << (addr % 64))
                ==> #[trigger] changes_set_post(c, new, base, addr),
{
    let (w, b) = (words_of(c, base)[addr as int / 64], addr % 64);
    assert(bit(words_of(c, base), addr as int) == pages_of(c, base).contains(addr as int));
    assert(b < 64 && w >> b & 1 != 1 ==> w & 1u64 << b == 0) by (bit_vector);
    assert forall|new: Changes| changed_change(c, new, addr, w | 1u64 << b) implies #[trigger] changes_set_post(
        c,
        new,
        base,
        addr,
    ) by {
        assert forall|a: int| 0 <= a < base.words.len() * 64 implies #[trigger] bit(words_of(new, base), a) == (a == addr
            || bit(words_of(c, base), a)) by {
            let (x, d) = (words_of(c, base)[a / 64], (a % 64) as u64);
            assert(b < 64 && d < 64 ==> ((x | 1u64 << b) >> d & 1 == 1 <==> d == b || x >> d & 1 == 1)) by (bit_vector);
        }
        assert(pages_of(new, base) =~= pages_of(c, base).insert(addr as int));
    }
}

/// Clearing the bit of a page in use in a changed word is what the contract of `Changes::clear` says.
pub(super) proof fn clearing_a_changed_bit(c: Changes, base: Bitmap, addr: u64)
    requires
        changes_clear_pre(c, base, addr),
    ensures
        addr < base.pages,
        words_of(c, base)[addr as int / 64] & 1u64 << (addr % 64) != 0,
        forall|new: Changes|
            changed_change(c, new, addr, words_of(c, base)[addr as int / 64] & !(1u64 << (addr % 64)))
                ==> #[trigger] changes_clear_post(c, new, base, addr),
{
    let (w, b) = (words_of(c, base)[addr as int / 64], addr % 64);
    assert(bit(words_of(c, base), addr as int));
    assert(b < 64 && w >> b & 1 == 1 ==> w & 1u64 << b != 0) by (bit_vector);
    assert forall|new: Changes| changed_change(c, new, addr, w & !(1u64 << b)) implies #[trigger] changes_clear_post(
        c,
        new,
        base,
        addr,
    ) by {
        assert forall|a: int| 0 <= a < base.words.len() * 64 implies #[trigger] bit(words_of(new, base), a) == (a != addr
            && bit(words_of(c, base), a)) by {
            let (x, d) = (words_of(c, base)[a / 64], (a % 64) as u64);
            assert(b < 64 && d < 64 ==> ((x & !(1u64 << b)) >> d & 1 == 1 <==> d != b && x >> d & 1 == 1))
                by (bit_vector);
        }
        assert(pages_of(new, base) =~= pages_of(c, base).remove(addr as int));
    }
}

/// The pages of word `i` whose bit is set.
spec fn word_pages(words: Seq<u64>, i: int) -> Set<int> {
    vstd::set_lib::set_int_range(i * 64, i * 64 + 64).filter(|a: int| bit(words, a))
}

/// As many pages of a word are in use as `count_ones` says.
proof fn word_pages_len(words: Seq<u64>, i: int)
    requires
        0 <= i < words.len(),
    ensures
        word_pages(words, i).len() == vstd::bits::nat_count_ones(words[i] as nat),
{
    let (w, upto) = (words[i], words.take(i + 1));
    counting_ones(upto, 0);
    assert(word_pages(words, i) =~= ones(upto, i * 64));
    assert(w >> 0 == w) by (bit_vector);
}

/// With another word in place of word `i`, one that has no bit past the last page, the count changes by the bits
/// of the two words, and the map is a valid one.
pub(super) proof fn replacing_a_word(m: Bitmap, i: int, w: u64)
    requires
        inv(m),
        0 <= i < m.words.len(),
        forall|a: int| m.pages <= a < m.words.len() * 64 ==> !#[trigger] bit(m.words@.update(i, w), a),
    ensures
        ({
            let (was, now) = (vstd::bits::nat_count_ones(m.words[i] as nat), vstd::bits::nat_count_ones(w as nat));
            &&& was <= m.used && was <= 64 && now <= 64
            &&& m.used - was + now <= m.pages
            &&& forall|new: Bitmap| #[trigger] changed_word(m, new, (i * 64) as u64, w, m.used - was + now) ==> inv(new)
        }),
{
    let (was, now) = (vstd::bits::nat_count_ones(m.words[i] as nat), vstd::bits::nat_count_ones(w as nat));
    let words = m.words@.update(i, w);
    let (old_pages, new_pages) = (in_use(m), set_bits(words, m.pages));
    let rest = old_pages.filter(|a: int| a / 64 != i);
    vstd::bits::lemma_unsigned_int_max_is_pow2_minus_1();
    vstd::bits::lemma_nat_count_ones_bound(m.words[i] as nat, 64);
    vstd::bits::lemma_nat_count_ones_bound(w as nat, 64);
    word_pages_len(m.words@, i);
    word_pages_len(words, i);
    assert(old_pages =~= rest + word_pages(m.words@, i));
    assert(new_pages =~= rest + word_pages(words, i));
    vstd::set_lib::lemma_set_disjoint_lens(rest, word_pages(m.words@, i));
    vstd::set_lib::lemma_set_disjoint_lens(rest, word_pages(words, i));
    vstd::set_lib::lemma_int_range(0, m.pages as int);
    vstd::set_lib::lemma_len_subset(new_pages, all_pages(m));
}

/// One turn of the loop of `apply`: the word is one of the map, the count can be kept, and the loop goes on.
pub(super) proof fn applying(c: Changes, old: Bitmap, m: Bitmap, seq: Seq<(&usize, &u64)>, n: int)
    requires
        apply_inv(c, old, m, seq, n),
        n < seq.len(),
    ensures
        ({
            let (i, w) = (*seq[n].0, *seq[n].1);
            let (was, now) = (vstd::bits::nat_count_ones(m.words[i as int] as nat), vstd::bits::nat_count_ones(w as nat));
            &&& i < m.words.len()
            &&& was <= m.used && was <= 64 && now <= 64
            &&& m.used - was + now <= m.pages
            &&& forall|new: Bitmap, next: int|
                changed_word(m, new, (i * 64) as u64, w, m.used - was + now) && next == n + 1 ==> #[trigger] apply_inv(
                    c,
                    old,
                    new,
                    seq,
                    next,
                )
        }),
{
    let (i, w) = (*seq[n].0, *seq[n].1);
    let (was, now) = (vstd::bits::nat_count_ones(m.words[i as int] as nat), vstd::bits::nat_count_ones(w as nat));
    assert(c.words@.contains_key(i) && words_of(c, old)[i as int] == w);
    assert forall|a: int| m.pages <= a < m.words.len() * 64 implies !#[trigger] bit(m.words@.update(i as int, w), a) by {
        assert(!bit(words_of(c, old), a));
        assert(!bit(m.words@, a));
    }
    replacing_a_word(m, i as int, w);
    assert forall|new: Bitmap| #[trigger] changed_word(m, new, (i * 64) as u64, w, m.used - was + now) implies apply_inv(
        c,
        old,
        new,
        seq,
        n + 1,
    ) by {
        assert forall|j: int| 0 <= j < new.words.len() implies #[trigger] new.words[j] == if exists|k: int|
            0 <= k < n + 1 && *(#[trigger] seq[k]).0 == j {
            words_of(c, old)[j]
        } else {
            old.words[j]
        } by {
            if j == i {
                assert(*seq[n].0 == j);
            } else if exists|k: int| 0 <= k < n + 1 && *(#[trigger] seq[k]).0 == j {
                let k = choose|k: int| 0 <= k < n + 1 && *(#[trigger] seq[k]).0 == j;
                assert(k < n);
            }
        }
    }
}

/// The limits of a run as numbers: 16 bits for the length less one, 48 bits for the address.
pub(super) proof fn run_limits()
    ensures
        super::MAX_RUN == 0x1_0000,
        super::RUN_ADDR == 0xffff_ffff_ffff,
{
    assert(super::MAX_RUN == 0x1_0000 && super::RUN_ADDR == 0xffff_ffff_ffff) by (compute);
}

/// The parts of a run do not overlap, so they come back as they went in.
pub(super) proof fn packing(addr: u64, len: u64)
    requires
        run_pre(addr, len),
    ensures
        run_post(addr, len, addr | ((len - 1) as u64) << 48),
{
    let l = (len - 1) as u64;
    assert(addr <= 0xffff_ffff_ffff && l < 0x1_0000 ==> (addr | l << 48) & 0xffff_ffff_ffff == addr && (addr | l << 48)
        >> 48 == l) by (bit_vector);
    run_limits();
}

/// The length less one has 16 bits, so one more does not overflow.
pub(super) proof fn unpacking(run: u64)
    ensures
        run >> 48 < 0x1_0000,
{
    assert(run >> 48 < 0x1_0000) by (bit_vector);
}

/// Turning the bit of a page over sets it or clears it, and the count follows.
pub(super) proof fn flipping_a_bit(m: Bitmap, addr: u64)
    requires
        inv(m),
        addr < m.pages,
    ensures
        ({
            let (w, b) = (m.words[addr as int / 64], 1u64 << (addr % 64));
            &&& ((w ^ b) & b == 0) == in_use(m).contains(addr as int)
            &&& if in_use(m).contains(addr as int) { m.used > 0 } else { m.used < m.pages }
            &&& forall|new: Bitmap|
                changed_word(m, new, addr, w ^ b, if in_use(m).contains(addr as int) { m.used - 1 } else { m.used + 1 })
                    ==> inv(new) && #[trigger] in_use(new) == if in_use(m).contains(addr as int) {
                        in_use(m).remove(addr as int)
                    } else {
                        in_use(m).insert(addr as int)
                    }
        }),
{
    let (w, c) = (m.words[addr as int / 64], addr % 64);
    assert(c < 64 ==> ((w ^ 1u64 << c) & 1u64 << c == 0) == (w >> c & 1 == 1)) by (bit_vector);
    if in_use(m).contains(addr as int) {
        assert(c < 64 && w >> c & 1 == 1 ==> w ^ 1u64 << c == w & !(1u64 << c)) by (bit_vector);
        clearing_a_bit(m, addr);
        assert forall|new: Bitmap| changed_word(m, new, addr, w ^ 1u64 << c, m.used - 1) implies inv(new)
            && #[trigger] in_use(new) == in_use(m).remove(addr as int) by {
            assert(one_less(m, new, addr));
        }
    } else {
        assert(c < 64 && w >> c & 1 != 1 ==> w ^ 1u64 << c == w | 1u64 << c) by (bit_vector);
        setting_a_bit(m, addr);
        assert forall|new: Bitmap| changed_word(m, new, addr, w ^ 1u64 << c, m.used + 1) implies inv(new)
            && #[trigger] in_use(new) == in_use(m).insert(addr as int) by {
            assert(one_more(m, new, addr));
        }
    }
}

/// As many words with the same bits are the same words.
proof fn same_bits(a: Seq<u64>, b: Seq<u64>)
    requires
        a.len() == b.len(),
        forall|p: int| 0 <= p < a.len() * 64 ==> #[trigger] bit(a, p) == bit(b, p),
    ensures
        a == b,
{
    assert forall|i: int| 0 <= i < a.len() implies a[i] == b[i] by {
        let (x, y) = (a[i], b[i]);
        assert forall|c: u64| c < 64 implies (#[trigger] (x >> c) & 1 == 1) == (y >> c & 1 == 1) by {
            assert(bit(a, i * 64 + c) == bit(b, i * 64 + c));
        }
        assert((forall|c: u64| c < 64 ==> (#[trigger] (x >> c) & 1 == 1) == (y >> c & 1 == 1)) ==> x == y)
            by (bit_vector);
    }
    assert(a =~= b);
}

/// Two maps of the same pages with the same pages in use have the same words.
pub(super) proof fn same_words(a: Bitmap, b: Bitmap)
    requires
        inv(a),
        inv(b),
        a.pages == b.pages,
        in_use(a) == in_use(b),
    ensures
        a.words@ == b.words@,
        a.used == b.used,
{
    assert forall|p: int| 0 <= p < a.words.len() * 64 implies #[trigger] bit(a.words@, p) == bit(b.words@, p) by {
        assert(bit(a.words@, p) == in_use(a).contains(p));
        assert(bit(b.words@, p) == in_use(b).contains(p));
    }
    same_bits(a.words@, b.words@);
}

/// A run turned over twice gives the map back: the same pages, in use or free as before, and so the same words and
/// the same count. The notes of what changed are not the same: they name the words of the run.
pub(super) proof fn toggled_twice(old: Bitmap, new: Bitmap, addr: u64, len: u64)
    requires
        inv(old),
        exists|mid: Bitmap| toggle_post(old, mid, addr, len, true) && toggle_post(mid, new, addr, len, true),
    ensures
        (new.pages, new.hint, new.used, new.words@) == (old.pages, old.hint, old.used, old.words@),
{
    assert(in_use(new) =~= in_use(old));
    same_words(new, old);
}

/// The count says whether a page is free.
pub(super) proof fn counts(m: Bitmap)
    requires
        inv(m),
    ensures
        m.used == m.pages <==> in_use(m) == all_pages(m),
{
    vstd::set_lib::lemma_int_range(0, m.pages as int);
    vstd::set_lib::lemma_len_subset(in_use(m), all_pages(m));
    if m.used == m.pages {
        vstd::set_lib::lemma_subset_equality(in_use(m), all_pages(m));
    }
}

/// A full word has no free page; in another one, the lowest zero is the first free page. The search goes over the
/// words of `range` by reference: the last clause ties each reference to its word.
pub(super) proof fn lowest_zeros(m: Bitmap, range: std::ops::Range<usize>)
    requires
        first_free_pre(m, range),
    ensures
        forall|a: int| 0 <= a < m.words.len() * 64 && m.words[a / 64] == u64::MAX ==> #[trigger] bit(m.words@, a),
        forall|i: int|
            0 <= i < m.words.len() && m.words[i] != u64::MAX ==> {
                let zero = #[trigger] vstd::std_specs::bits::u64_trailing_zeros(!m.words[i]);
                &&& zero < 64
                &&& !bit(m.words@, i * 64 + zero)
                &&& forall|a: int| i * 64 <= a < i * 64 + zero ==> #[trigger] bit(m.words@, a)
            },
        forall|a: int|
            #![trigger bit(m.words@, a)]
            range.start * 64 <= a < range.end * 64 ==> {
                let words = m.words@.subrange(range.start as int, range.end as int).as_ref();
                *words[a / 64 - range.start] == m.words[a / 64]
            },
{
    assert forall|a: int| 0 <= a < m.words.len() * 64 && m.words[a / 64] == u64::MAX implies #[trigger] bit(m.words@, a) by {
        let c = (a % 64) as u64;
        assert(c < 64 ==> 0xffff_ffff_ffff_ffffu64 >> c & 1 == 1) by (bit_vector);
    }
    assert forall|i: int| 0 <= i < m.words.len() && m.words[i] != u64::MAX implies {
        let zero = #[trigger] vstd::std_specs::bits::u64_trailing_zeros(!m.words[i]);
        &&& zero < 64
        &&& !bit(m.words@, i * 64 + zero)
        &&& forall|a: int| i * 64 <= a < i * 64 + zero ==> #[trigger] bit(m.words@, a)
    } by {
        let w = m.words[i];
        let zero = vstd::std_specs::bits::u64_trailing_zeros(!w);
        vstd::std_specs::bits::axiom_u64_trailing_zeros(!w);
        assert(!w == 0 ==> w == 0xffff_ffff_ffff_ffff) by (bit_vector);
        let z = zero as u64;
        assert(!w >> z & 1 == 1 ==> w >> z & 1 != 1) by (bit_vector);
        assert forall|a: int| i * 64 <= a < i * 64 + zero implies #[trigger] bit(m.words@, a) by {
            let c = (a % 64) as u64;
            assert(!w >> c & 1 == 0);
            assert(c < 64 && !w >> c & 1 == 0 ==> w >> c & 1 == 1) by (bit_vector);
        }
    }
}

/// A new map has no notes: no word is in the list, and no mark is set.
proof fn no_notes()
    ensures
        forall|m: Bitmap| no_note(m) ==> #[trigger] notes_ok(m),
{
    assert forall|m: Bitmap| no_note(m) implies #[trigger] notes_ok(m) by {
        assert forall|a: int| 0 <= a < m.marks.len() * 64 implies !#[trigger] bit(m.marks@, a) by {
            let b = (a % 64) as u64;
            assert(0u64 >> b & 1 == 0) by (bit_vector);
        }
    }
}

/// One call of `mark`: the mark of word `i` is one of the map, the test reads it, and with the mark set and the word
/// in the list, or with nothing changed if it was set, the contract of `mark` holds.
pub(super) proof fn marking(m: Bitmap, i: usize)
    requires
        mark_pre(m, i),
    ensures
        ({
            let (w, b) = (m.marks[i as int / 64], 1u64 << (i % 64));
            &&& i / 64 < m.marks.len()
            &&& forall|new: Bitmap|
                new == (Bitmap { changed: new.changed, marks: new.marks, ..m }) && (if w & b == 0 {
                    new.marks@ == m.marks@.update(i as int / 64, w | b) && new.changed@ == m.changed@.push(i)
                } else {
                    new.marks@ == m.marks@.update(i as int / 64, w) && new.changed@ == m.changed@
                }) ==> #[trigger] mark_post(m, new, i)
        }),
{
    let (w, b) = (m.marks[i as int / 64], 1u64 << (i % 64));
    let c = (i % 64) as u64;
    assert(c < 64 ==> (w & 1u64 << c == 0) == (w >> c & 1 != 1)) by (bit_vector);
    assert(bit(m.marks@, i as int) == (w & b != 0));
    assert forall|new: Bitmap|
        new == (Bitmap { changed: new.changed, marks: new.marks, ..m }) && (if w & b == 0 {
                    new.marks@ == m.marks@.update(i as int / 64, w | b) && new.changed@ == m.changed@.push(i)
                } else {
                    new.marks@ == m.marks@.update(i as int / 64, w) && new.changed@ == m.changed@
                }) implies #[trigger] mark_post(m, new, i) by {
        if w & b == 0 {
            assert(new.changed@.last() == i);
            assert forall|j: usize| m.changed@.contains(j) implies new.changed@.contains(j) by {
                let k = choose|k: int| 0 <= k < m.changed.len() && m.changed[k] == j;
                assert(new.changed[k] == j);
            }
            assert forall|a: int| 0 <= a < m.marks.len() * 64 && #[trigger] bit(new.marks@, a) implies new.changed@.contains(
                a as usize,
            ) by {
                let (x, d) = (m.marks[a / 64], (a % 64) as u64);
                assert(c < 64 && d < 64 ==> ((x | 1u64 << c) >> d & 1 == 1 <==> d == c || x >> d & 1 == 1)) by (bit_vector);
                if a != i {
                    assert(bit(m.marks@, a));
                }
            }
        } else {
            assert(new.marks@ =~= m.marks@);
        }
    }
}

/// One turn of the loop of `take_changed`: the word is one of the map and has a mark to clear, and the loop goes on.
pub(super) proof fn unmarking(old: Bitmap, m: Bitmap, words: std::collections::BTreeMap<usize, u64>, n: int)
    requires
        take_changed_inv(old, m, words, n),
        n < old.changed.len(),
    ensures
        ({
            let i = old.changed[n];
            &&& i < m.words.len() && i / 64 < m.marks.len()
            &&& forall|new: Bitmap, more: std::collections::BTreeMap<usize, u64>, next: int|
                new == (Bitmap { marks: new.marks, ..m }) && new.marks@ == m.marks@.update(
                    i as int / 64,
                    m.marks[i as int / 64] & !(1u64 << (i % 64)),
                ) && more@ == words@.insert(i, m.words[i as int]) && vstd::std_specs::btree::btree_map_wf(&more) && next == n + 1
                    ==> #[trigger] take_changed_inv(old, new, more, next)
        }),
{
    let i = old.changed[n];
    let c = (i % 64) as u64;
    assert forall|new: Bitmap, more: std::collections::BTreeMap<usize, u64>, next: int|
        new == (Bitmap { marks: new.marks, ..m }) && new.marks@ == m.marks@.update(
            i as int / 64,
            m.marks[i as int / 64] & !(1u64 << (i % 64)),
        ) && more@ == words@.insert(i, m.words[i as int]) && vstd::std_specs::btree::btree_map_wf(&more) && next == n + 1
        implies #[trigger] take_changed_inv(old, new, more, next) by {
        assert forall|j: usize| more@.contains_key(j) <==> exists|k: int| 0 <= k < next && #[trigger] old.changed[k] == j by {
            if more@.contains_key(j) && j != i {
                let k = choose|k: int| 0 <= k < n && #[trigger] old.changed[k] == j;
                assert(k < next);
            }
            if exists|k: int| 0 <= k < next && #[trigger] old.changed[k] == j {
                let k = choose|k: int| 0 <= k < next && #[trigger] old.changed[k] == j;
                if k < n {
                    assert(words@.contains_key(j));
                }
            }
        }
        assert forall|a: int| 0 <= a < new.marks.len() * 64 && #[trigger] bit(new.marks@, a) implies exists|k: int|
            next <= k < old.changed.len() && #[trigger] old.changed[k] == a by {
            let (x, d) = (m.marks[a / 64], (a % 64) as u64);
            assert(c < 64 && d < 64 ==> ((x & !(1u64 << c)) >> d & 1 == 1 <==> d != c && x >> d & 1 == 1)) by (bit_vector);
            assert(bit(m.marks@, a) && a != i);
            let k = choose|k: int| n <= k < old.changed.len() && #[trigger] old.changed[k] == a;
            assert(k != n);
        }
    }
}

/// After the loop of `take_changed`, with the list emptied: the contract holds.
pub(super) proof fn took(old: Bitmap, m: Bitmap, words: std::collections::BTreeMap<usize, u64>)
    requires
        take_changed_inv(old, m, words, old.changed.len() as int),
    ensures
        forall|new: Bitmap, r: Changes|
            new == (Bitmap { changed: new.changed, ..m }) && new.changed@.len() == 0 && r.words == words
                ==> #[trigger] take_changed_post(old, new, r),
{
    assert forall|new: Bitmap, r: Changes|
        new == (Bitmap { changed: new.changed, ..m }) && new.changed@.len() == 0 && r.words == words
        implies #[trigger] take_changed_post(old, new, r) by {
        assert(new.words@ == old.words@);
        assert(in_use(new) == in_use(old));
        assert forall|i: usize| #[trigger] words@.contains_key(i) <==> old.changed@.contains(i) by {
            if old.changed@.contains(i) {
                let k = choose|k: int| 0 <= k < old.changed.len() && old.changed[k] == i;
                assert(old.changed[k] == i);
            }
        }
    }
}

/// The words that `take_changed` took are a bitmap on every valid map of the same pages. On a base from which every
/// word that differs was noted, they are the map itself.
pub(super) proof fn taken_is_the_map(m: Bitmap, c: Changes, base: Bitmap)
    requires
        inv(m),
        inv(base),
        m.pages == base.pages,
        taken(m, c.words),
    ensures
        changes_inv(c, base),
        noted(m, base) ==> words_of(c, base) == m.words@ && pages_of(c, base) == in_use(m),
{
    assert(m.words.len() == base.words.len());
    assert forall|i: usize| c.words@.contains_key(i) implies i < base.words.len() by {
        let k = choose|k: int| 0 <= k < m.changed.len() && m.changed[k] == i;
        assert(m.changed[k] < m.words.len());
    }
    assert forall|a: int| base.pages <= a < base.words.len() * 64 implies !#[trigger] bit(words_of(c, base), a) by {
        assert(!bit(m.words@, a) && !bit(base.words@, a));
    }
    if noted(m, base) {
        assert(words_of(c, base) =~= m.words@);
    }
}

// What a checkpoint does with the bitmap. `saved` is the bitmap of the checkpoint before, and every word in which the
// map differs from it is noted. Pages are taken and given back. Then the changed words are, on `saved`, the map.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn changed_words_are_the_map(m: &mut Bitmap, saved: &mut Bitmap, addr: u64)
    requires
        inv(*old(m)),
        inv(*old(saved)),
        noted(*old(m), *old(saved)),
    ensures
        (final(saved).pages, final(saved).words@) == (final(m).pages, final(m).words@),
{
    let page = m.alloc();
    if m.is_set(addr) {
        m.clear(addr);
    }
    let ghost before = *m;
    let c = m.take_changed();
    proof {
        taken_is_the_map(before, c, *saved);
    }
    c.apply(saved);
}

/// In the loop of `from_bytes`, before the word `i`: its 8 bytes are there. If it is the last word of the map and has
/// a bit past the last page, the bytes are not those of a map.
pub(super) proof fn reading_a_word(bytes: Seq<u8>, words: Seq<u64>, pages: u64)
    requires
        bytes.len() == groups(pages, 64) * 8,
        words.len() < groups(pages, 64),
    ensures
        words.len() * 8 + 8 <= bytes.len(),
        words.len() == pages / 64 && word_in(bytes, words.len() as int) >> (pages % 64) != 0 ==> !bytes_fit(bytes, pages),
{
    let (i, p) = (words.len() as int, pages % 64);
    let w = word_in(bytes, i);
    if i == pages / 64 && w >> p != 0 && bytes_fit(bytes, pages) {
        assert forall|c: u64| p <= c < 64 implies #[trigger] (w >> c) & 1 != 1 by {
            assert(!bit(words_in(bytes), i * 64 + c));
        }
        assert((forall|c: u64| p <= c < 64 ==> #[trigger] (w >> c) & 1 != 1) && p < 64 ==> w >> p == 0) by (bit_vector);
    }
}

// What `to_bytes` writes, `from_bytes` reads back as the same map: it takes the bytes of every valid map.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn bytes_give_the_map_back(m: &Bitmap)
    requires
        inv(*m),
        byte_len_pre(*m),
{
    let bytes = m.to_bytes();
    let back = Bitmap::from_bytes(&bytes, m.pages());
    assert(back matches Some(b) && b.pages == m.pages && b.words@ == m.words@ && in_use(b) == in_use(*m));
    let same = back.unwrap() == *m;
    assert(same);
}

/// `more` is `bytes` with other bytes in the 8 bytes of word `i` only, which now read as `w`.
pub open(super) spec fn wrote_word(bytes: Seq<u8>, more: Seq<u8>, i: int, w: u64) -> bool {
    &&& more.len() == bytes.len()
    &&& forall|k: int| 0 <= k < i * 8 || i * 8 + 8 <= k < bytes.len() ==> #[trigger] more[k] == bytes[k]
    &&& word_in(more, i) == w
}

/// One turn of the loop of `Changes::to_bytes`: the 8 bytes of the word are there, and with the word written the
/// loop goes on.
pub(super) proof fn writing_a_word(c: Changes, base: Bitmap, bytes: Vec<u8>, seq: Seq<(&usize, &u64)>, n: int)
    requires
        changes_to_bytes_inv(c, base, bytes, seq, n),
        n < seq.len(),
    ensures
        *seq[n].0 * 8 + 8 <= bytes.len(),
        forall|more: Vec<u8>, next: int|
            wrote_word(bytes@, more@, *seq[n].0 as int, *seq[n].1) && next == n + 1 ==> #[trigger] changes_to_bytes_inv(
                c,
                base,
                more,
                seq,
                next,
            ),
{
    let (i, w) = (*seq[n].0, *seq[n].1);
    assert(c.words@.contains_key(i) && words_of(c, base)[i as int] == w);
    assert forall|more: Vec<u8>, next: int| wrote_word(bytes@, more@, i as int, w) && next == n + 1 implies #[trigger] changes_to_bytes_inv(
        c,
        base,
        more,
        seq,
        next,
    ) by {
        assert forall|j: int| 0 <= j < base.words.len() implies #[trigger] word_in(more@, j) == if exists|k: int|
            0 <= k < next && *(#[trigger] seq[k]).0 == j {
            words_of(c, base)[j]
        } else {
            base.words[j]
        } by {
            if j == i {
                assert(*seq[n].0 == j);
            } else {
                assert(word_in(more@, j) == word_in(bytes@, j));
                if exists|k: int| 0 <= k < next && *(#[trigger] seq[k]).0 == j {
                    let k = choose|k: int| 0 <= k < next && *(#[trigger] seq[k]).0 == j;
                    assert(k < n);
                }
            }
        }
    }
}

/// Page `a` is in the run that `run` packs.
pub open(super) spec fn in_run(run: u64, a: int) -> bool {
    unpacked(run).0 <= a < unpacked(run).0 + unpacked(run).1
}

/// Toggling `runs` one after the other turns page `a` over: it is in an odd number of them.
pub open(super) spec fn turned(runs: Seq<u64>, a: int) -> bool
    decreases runs.len(),
{
    if runs.len() == 0 {
        false
    } else {
        turned(runs.drop_last(), a) != in_run(runs.last(), a)
    }
}

/// `bytes` are runs for a map of `pages` pages: 8 bytes for each, and none ends past the last page.
pub open(super) spec fn runs_fit(bytes: Seq<u8>, pages: u64) -> bool {
    &&& bytes.len() % 8 == 0
    &&& forall|i: int| 0 <= i < bytes.len() / 8 ==> run_fits(#[trigger] words_in(bytes)[i], pages)
}

pub open(super) spec fn run_fits(run: u64, pages: u64) -> bool {
    unpacked(run).0 + unpacked(run).1 <= pages
}

/// The pages in use in `new` are those of `old`, with the pages of each of `runs` turned over: a page in two of them is
/// as it was. Nothing else changed but the count and the notes of what changed.
pub open(super) spec fn runs_toggled(old: Bitmap, new: Bitmap, runs: Seq<u64>) -> bool {
    &&& inv(new)
    &&& (new.pages, new.hint) == (old.pages, old.hint)
    &&& forall|a: int| #[trigger] in_use(new).contains(a) == (in_use(old).contains(a) != turned(runs, a))
    &&& notes_grow(old, new)
}

/// For any bytes. `true`: exactly when they are runs for this map, and then each of them is turned over. `false`: the map
/// is still a valid one of as many pages, and nothing is said of which are in use.
pub open(super) spec fn toggle_runs_post(old: Bitmap, new: Bitmap, bytes: &[u8], r: bool) -> bool {
    &&& r == runs_fit(bytes@, old.pages)
    &&& if r { runs_toggled(old, new, words_in(bytes@)) } else { inv(new) && new.pages == old.pages }
}

/// In the loop of `toggle_runs`, after `n` runs: they fit, and their pages are turned over. `seq` is `bytes` in pieces
/// of 8, the last one shorter if they do not come out even.
pub open(super) spec fn toggle_runs_inv(old: Bitmap, m: Bitmap, bytes: &[u8], seq: Seq<&[u8]>, n: int) -> bool {
    &&& seq.len() == (bytes.len() + 7) / 8
    &&& forall|i: int| 0 <= i < seq.len() ==> (#[trigger] seq[i])@ == bytes@.subrange(
        i * 8,
        if i * 8 + 8 <= bytes.len() { i * 8 + 8 } else { bytes.len() as int },
    )
    &&& 0 <= n <= bytes.len() / 8
    &&& forall|i: int| 0 <= i < n ==> run_fits(#[trigger] words_in(bytes@)[i], old.pages)
    &&& runs_toggled(old, m, words_in(bytes@).take(n))
    // after the last run, these are all of them
    &&& n == bytes.len() / 8 ==> words_in(bytes@).take(n) =~= words_in(bytes@)
}

/// One turn of the loop of `toggle_runs`: a piece of 8 bytes reads as the next run, and with its pages turned over the
/// loop goes on. A shorter piece is not a run.
pub(super) proof fn reading_a_run(old: Bitmap, m: Bitmap, bytes: &[u8], seq: Seq<&[u8]>, n: int)
    requires
        toggle_runs_inv(old, m, bytes, seq, n),
        n < seq.len(),
    ensures
        seq[n].len() == 8 <==> n < bytes.len() / 8,
        seq[n].len() != 8 ==> bytes.len() % 8 != 0,
        seq[n].len() == 8 ==> word_in(seq[n]@, 0) == words_in(bytes@)[n],
        forall|new: Bitmap|
            seq[n].len() == 8 && #[trigger] toggled(
                m,
                new,
                unpacked(words_in(bytes@)[n]).0,
                unpacked(words_in(bytes@)[n]).0 + unpacked(words_in(bytes@)[n]).1,
            ) ==> runs_toggled(old, new, words_in(bytes@).take(n + 1)),
{
    let runs = words_in(bytes@);
    if seq[n].len() == 8 {
        assert(runs.take(n + 1) =~= runs.take(n).push(runs[n]));
        assert forall|a: int| #[trigger] turned(runs.take(n + 1), a) == (turned(runs.take(n), a) != in_run(runs[n], a)) by {
            one_more_run(runs.take(n), runs[n], a);
        }
    }
}

/// The bit of page `a` is set in `words`, pairs of a word's index and its bits.
pub open(super) spec fn pair_bit(words: Seq<(u64, u64)>, a: int) -> bool {
    exists|k: int| 0 <= k < words.len() && (#[trigger] words[k]).0 == a / 64 && words[k].1 >> ((a % 64) as u64) & 1 == 1
}

/// No index comes twice, and the pages of each word have addresses that a run holds.
pub open(super) spec fn pairs_ok(words: Seq<(u64, u64)>) -> bool {
    &&& forall|k: int| 0 <= k < words.len() ==> (#[trigger] words[k]).0 * 64 + 63 <= super::RUN_ADDR
    &&& forall|j: int, k: int| 0 <= j < k < words.len() ==> (#[trigger] words[j]).0 != (#[trigger] words[k]).0
}

pub open(super) spec fn runs_of_pre(words: &[(u64, u64)]) -> bool {
    pairs_ok(words@)
}

/// Toggling the runs turns over exactly the pages whose bit is set, and each page of each run is one of them.
pub open(super) spec fn runs_are(words: Seq<(u64, u64)>, r: Seq<u64>) -> bool {
    &&& forall|a: int| 0 <= a ==> #[trigger] turned(r, a) == pair_bit(words, a)
    &&& forall|j: int, a: int| 0 <= j < r.len() && #[trigger] in_run(r[j], a) ==> pair_bit(words, a)
}

pub open(super) spec fn runs_of_post(words: &[(u64, u64)], r: Vec<u64>) -> bool {
    runs_are(words@, r@)
}

/// Page `a` is in the open run.
pub open(super) spec fn open_run(start: u64, len: u64, a: int) -> bool {
    start <= a < start + len
}

/// `runs_of` has looked at page `a`: it is in one of the first `n` words, and if it is in the last of them, its bit
/// is not in `x`, the bits that are left of that word.
pub open(super) spec fn seen(words: Seq<(u64, u64)>, n: int, x: u64, a: int) -> bool {
    exists|k: int| 0 <= k < n && (#[trigger] words[k]).0 == a / 64 && (k == n - 1 ==> x >> ((a % 64) as u64) & 1 != 1)
}

/// What `runs_of` keeps for page `a`: the runs and the open run turn it over if it was looked at and its bit is set.
/// No page is in both, and the open run has only pages whose bit is set.
pub open(super) spec fn page_ok(words: Seq<(u64, u64)>, runs: Seq<u64>, start: u64, len: u64, n: int, x: u64, a: int) -> bool {
    &&& (turned(runs, a) != open_run(start, len, a)) == (pair_bit(words, a) && seen(words, n, x, a))
    &&& !(turned(runs, a) && open_run(start, len, a))
    &&& open_run(start, len, a) ==> pair_bit(words, a)
}

/// What `runs_of` keeps, after `n` words, less the bits `x` of the last of them.
pub open(super) spec fn so_far(words: Seq<(u64, u64)>, runs: Seq<u64>, start: u64, len: u64, n: int, x: u64) -> bool {
    &&& pairs_ok(words)
    &&& 0 <= n <= words.len()
    &&& len <= super::MAX_RUN
    &&& len > 0 ==> start + len <= super::RUN_ADDR + 1
    &&& forall|a: int| 0 <= a ==> #[trigger] page_ok(words, runs, start, len, n, x, a)
    &&& forall|j: int, a: int| 0 <= j < runs.len() && #[trigger] in_run(runs[j], a) ==> pair_bit(words, a)
}

/// In the inner loop of `runs_of`, in word `n`: `x` has bits of this word only.
pub open(super) spec fn in_a_word(words: Seq<(u64, u64)>, runs: Seq<u64>, start: u64, len: u64, n: int, i: u64, x: u64) -> bool {
    &&& 0 <= n < words.len()
    &&& i == words[n].0
    &&& x & words[n].1 == x
    &&& so_far(words, runs, start, len, n + 1, x)
}

/// With one more run, a page is turned over if it was turned over before or is in the run, and not both.
proof fn one_more_run(runs: Seq<u64>, packed: u64, a: int)
    ensures
        turned(runs.push(packed), a) == (turned(runs, a) != in_run(packed, a)),
{
    assert(runs.push(packed).drop_last() =~= runs);
}

/// A word begins: of its pages, those whose bit is not set need no look.
pub(super) proof fn a_word_begins(words: Seq<(u64, u64)>, runs: Seq<u64>, start: u64, len: u64, n: int)
    requires
        so_far(words, runs, start, len, n, 0),
        n < words.len(),
    ensures
        in_a_word(words, runs, start, len, n, words[n].0, words[n].1),
{
    let w = words[n].1;
    assert(w & w == w) by (bit_vector);
    assert forall|a: int| 0 <= a implies #[trigger] page_ok(words, runs, start, len, n + 1, w, a) by {
        let b = (a % 64) as u64;
        assert(page_ok(words, runs, start, len, n, 0, a));
        assert(0u64 >> b & 1 != 1) by (bit_vector);
        if seen(words, n, 0, a) {
            let k = choose|k: int| 0 <= k < n && (#[trigger] words[k]).0 == a / 64;
            assert(words[k].0 == a / 64 && k != n);
            assert(seen(words, n + 1, w, a));
        } else if seen(words, n + 1, w, a) {
            let k = choose|k: int| 0 <= k < n + 1 && (#[trigger] words[k]).0 == a / 64 && (k == n ==> w >> b & 1 != 1);
            if k < n {
                assert(words[k].0 == a / 64 && (k == n - 1 ==> 0u64 >> b & 1 != 1));
            }
            // a page of this word whose bit is not set
            assert(!pair_bit(words, a)) by {
                if pair_bit(words, a) {
                    let j = choose|j: int| 0 <= j < words.len() && (#[trigger] words[j]).0 == a / 64 && words[j].1 >> b & 1 == 1;
                    assert(j == n);
                }
            }
        }
    }
}

/// One turn of the inner loop of `runs_of`: the lowest bit that is left is a page whose bit is set and that was not
/// looked at. It makes the open run longer, or it begins a run, after the open one is packed.
pub(super) proof fn a_bit_is_next(words: Seq<(u64, u64)>, runs: Seq<u64>, start: u64, len: u64, n: int, x: u64)
    requires
        in_a_word(words, runs, start, len, n, words[n].0, x),
        x != 0,
    ensures
        ({
            let zeros = vstd::std_specs::bits::u64_trailing_zeros(x);
            let addr = (words[n].0 * 64 + zeros) as u64;
            let rest = x & sub(x, 1);
            &&& zeros < 64 && words[n].0 * 64 + zeros <= super::RUN_ADDR
            &&& rest < x
            &&& len > 0 ==> start + len <= u64::MAX && run_pre(start, len)
            &&& if len > 0 && addr == start + len && len < super::MAX_RUN {
                in_a_word(words, runs, start, (len + 1) as u64, n, words[n].0, rest)
            } else if len > 0 {
                forall|packed: u64|
                    unpacked(packed) == (start, len) ==> #[trigger] in_a_word(words, runs.push(packed), addr, 1, n, words[n].0, rest)
            } else {
                in_a_word(words, runs, addr, 1, n, words[n].0, rest)
            }
        }),
{
    let (i, w) = (words[n].0, words[n].1);
    let zeros = vstd::std_specs::bits::u64_trailing_zeros(x);
    let t = zeros as u64;
    let addr = (i * 64 + zeros) as u64;
    let rest = x & sub(x, 1);
    vstd::std_specs::bits::axiom_u64_trailing_zeros(x);
    run_limits();
    assert(x != 0 ==> x & sub(x, 1) < x) by (bit_vector);
    assert(x & w == x ==> (x & sub(x, 1)) & w == x & sub(x, 1)) by (bit_vector);
    assert(x << sub(64, t) == 0 && t < 64 && x >> t & 1 == 1 ==> forall|b: u64|
        b < 64 ==> (#[trigger] ((x & sub(x, 1)) >> b) & 1 == 1) == (b != t && x >> b & 1 == 1)) by (bit_vector);
    assert(x & w == x && t < 64 && x >> t & 1 == 1 ==> w >> t & 1 == 1) by (bit_vector);
    assert(addr / 64 == i && addr % 64 == t);
    assert(pair_bit(words, addr as int));
    assert(page_ok(words, runs, start, len, n + 1, x, addr as int));
    assert(!seen(words, n + 1, x, addr as int)) by {
        if seen(words, n + 1, x, addr as int) {
            let k = choose|k: int| 0 <= k < n + 1 && (#[trigger] words[k]).0 == addr / 64 && (k == n ==> x >> t & 1 != 1);
            assert(k < n && words[k].0 != words[n].0);
        }
    }
    // what was looked at: one page more
    assert forall|a: int| 0 <= a implies #[trigger] seen(words, n + 1, rest, a) == (a == addr || seen(words, n + 1, x, a)) by {
        let b = (a % 64) as u64;
        assert((((x & sub(x, 1)) >> b) & 1 == 1) == (b != t && x >> b & 1 == 1));
        if seen(words, n + 1, rest, a) {
            let k = choose|k: int| 0 <= k < n + 1 && (#[trigger] words[k]).0 == a / 64 && (k == n ==> rest >> b & 1 != 1);
            if a != addr {
                assert(words[k].0 == a / 64 && (k == n ==> x >> b & 1 != 1));
            }
        }
        if seen(words, n + 1, x, a) {
            let k = choose|k: int| 0 <= k < n + 1 && (#[trigger] words[k]).0 == a / 64 && (k == n ==> x >> b & 1 != 1);
            assert(words[k].0 == a / 64 && (k == n ==> rest >> b & 1 != 1));
        }
        if a == addr {
            assert(words[n].0 == a / 64 && rest >> b & 1 != 1);
        }
    }
    if len > 0 && addr == start + len && len < super::MAX_RUN {
        let more = (len + 1) as u64;
        assert forall|a: int| 0 <= a implies #[trigger] page_ok(words, runs, start, more, n + 1, rest, a) by {
            assert(page_ok(words, runs, start, len, n + 1, x, a));
            assert(seen(words, n + 1, rest, a) == (a == addr || seen(words, n + 1, x, a)));
        }
    } else if len > 0 {
        assert forall|packed: u64| unpacked(packed) == (start, len) implies #[trigger] in_a_word(
            words,
            runs.push(packed),
            addr,
            1,
            n,
            i,
            rest,
        ) by {
            let runs2 = runs.push(packed);
            assert forall|a: int| 0 <= a implies #[trigger] page_ok(words, runs2, addr, 1, n + 1, rest, a) by {
                assert(page_ok(words, runs, start, len, n + 1, x, a));
                assert(seen(words, n + 1, rest, a) == (a == addr || seen(words, n + 1, x, a)));
                one_more_run(runs, packed, a);
            }
            assert forall|j: int, a: int| 0 <= j < runs2.len() && #[trigger] in_run(runs2[j], a) implies pair_bit(words, a) by {
                if j < runs.len() {
                    assert(runs2[j] == runs[j]);
                } else {
                    assert(open_run(start, len, a));
                    assert(page_ok(words, runs, start, len, n + 1, x, a));
                }
            }
        }
    } else {
        assert forall|a: int| 0 <= a implies #[trigger] page_ok(words, runs, addr, 1, n + 1, rest, a) by {
            assert(page_ok(words, runs, start, len, n + 1, x, a));
            assert(seen(words, n + 1, rest, a) == (a == addr || seen(words, n + 1, x, a)));
        }
    }
}

/// After the last word: with the open run packed, the runs are those of the bits set.
pub(super) proof fn the_last_run(words: Seq<(u64, u64)>, runs: Seq<u64>, start: u64, len: u64)
    requires
        so_far(words, runs, start, len, words.len() as int, 0),
    ensures
        len > 0 ==> run_pre(start, len),
        if len > 0 {
            forall|packed: u64| unpacked(packed) == (start, len) ==> #[trigger] runs_are(words, runs.push(packed))
        } else {
            runs_are(words, runs)
        },
{
    run_limits();
    let n = words.len() as int;
    assert forall|a: int| 0 <= a && pair_bit(words, a) implies #[trigger] seen(words, n, 0, a) by {
        let b = (a % 64) as u64;
        let k = choose|k: int| 0 <= k < words.len() && (#[trigger] words[k]).0 == a / 64 && words[k].1 >> b & 1 == 1;
        assert(0u64 >> b & 1 != 1) by (bit_vector);
        assert(words[k].0 == a / 64 && (k == n - 1 ==> 0u64 >> b & 1 != 1));
    }
    if len > 0 {
        assert forall|packed: u64| unpacked(packed) == (start, len) implies #[trigger] runs_are(words, runs.push(packed)) by {
            let runs2 = runs.push(packed);
            assert forall|a: int| 0 <= a implies #[trigger] turned(runs2, a) == pair_bit(words, a) by {
                assert(page_ok(words, runs, start, len, n, 0, a));
                one_more_run(runs, packed, a);
            }
            assert forall|j: int, a: int| 0 <= j < runs2.len() && #[trigger] in_run(runs2[j], a) implies pair_bit(words, a) by {
                if j < runs.len() {
                    assert(runs2[j] == runs[j]);
                } else {
                    assert(open_run(start, len, a));
                    assert(page_ok(words, runs, start, len, n, 0, a));
                }
            }
        }
    } else {
        assert forall|a: int| 0 <= a implies #[trigger] turned(runs, a) == pair_bit(words, a) by {
            assert(page_ok(words, runs, start, len, n, 0, a));
        }
    }
}

/// The pages of the base have addresses that a run holds: at most 2^48 pages.
pub open(super) spec fn runs_pre(c: Changes, base: Bitmap) -> bool {
    changes_inv(c, base) && base.pages <= super::RUN_ADDR + 1
}

/// Page `a` is in use in one of the bitmap that `c` is on `base` and the base, and free in the other.
pub open(super) spec fn differs(c: Changes, base: Bitmap, a: int) -> bool {
    0 <= a < base.pages && pages_of(c, base).contains(a) != in_use(base).contains(a)
}

/// Toggling the runs turns over exactly the pages in which the bitmap differs from its base, and each run has only
/// such pages: `toggle` takes it.
pub open(super) spec fn runs_post(c: Changes, base: Bitmap, r: Vec<u64>) -> bool {
    &&& forall|a: int| 0 <= a ==> #[trigger] turned(r@, a) == differs(c, base, a)
    &&& forall|j: int, a: int| 0 <= j < r.len() && #[trigger] in_run(r[j], a) ==> differs(c, base, a)
}

/// In the loop of `Changes::runs`, after `n` words: each has its pair, the index and the bits that differ.
pub open(super) spec fn runs_inv(c: Changes, base: Bitmap, words: Seq<(u64, u64)>, seq: Seq<(&usize, &u64)>, n: int) -> bool {
    &&& runs_pre(c, base)
    &&& in_order(c, seq)
    &&& seq.no_duplicates()
    &&& 0 <= n <= seq.len()
    &&& words.len() == n
    &&& forall|k: int| 0 <= k < n ==> #[trigger] words[k] == (*seq[k].0 as u64, *seq[k].1 ^ base.words[*seq[k].0 as int])
}

/// One turn of the loop of `Changes::runs`: the word is one of the base.
pub(super) proof fn a_changed_word(c: Changes, base: Bitmap, words: Seq<(u64, u64)>, seq: Seq<(&usize, &u64)>, n: int)
    requires
        runs_inv(c, base, words, seq, n),
        n < seq.len(),
    ensures
        *seq[n].0 < base.words.len(),
{
    assert(c.words@.contains_key(*seq[n].0));
}

/// After the loop of `Changes::runs`: `runs_of` takes the pairs, and what it gives is what `runs` promises.
pub(super) proof fn changed_bits(c: Changes, base: Bitmap, words: Seq<(u64, u64)>)
    requires
        exists|seq: Seq<(&usize, &u64)>| #[trigger] runs_inv(c, base, words, seq, words.len() as int) && seq.len() == words.len(),
    ensures
        pairs_ok(words),
        forall|r: Vec<u64>| #[trigger] runs_are(words, r@) ==> runs_post(c, base, r),
{
    let seq = choose|seq: Seq<(&usize, &u64)>| #[trigger] runs_inv(c, base, words, seq, words.len() as int) && seq.len() == words.len();
    run_limits();
    assert forall|k: int| 0 <= k < words.len() implies (#[trigger] words[k]).0 * 64 + 63 <= super::RUN_ADDR by {
        assert(c.words@.contains_key(*seq[k].0));
    }
    assert forall|j: int, k: int| 0 <= j < k < words.len() implies (#[trigger] words[j]).0 != (#[trigger] words[k]).0 by {
        if *seq[j].0 == *seq[k].0 {
            assert(c.words@[*seq[j].0] == *seq[j].1 && c.words@[*seq[k].0] == *seq[k].1);
            assert(seq[j] == seq[k]);
        }
    }
    assert forall|a: int| 0 <= a implies #[trigger] pair_bit(words, a) == differs(c, base, a) by {
        let (i, b) = (a / 64, (a % 64) as u64);
        if pair_bit(words, a) {
            let k = choose|k: int| 0 <= k < words.len() && (#[trigger] words[k]).0 == a / 64 && words[k].1 >> b & 1 == 1;
            let (x, y) = (*seq[k].1, base.words[i]);
            assert(c.words@.contains_key(*seq[k].0) && words_of(c, base)[i] == x);
            assert(b < 64 ==> ((x ^ y) >> b & 1 == 1) == ((x >> b & 1 == 1) != (y >> b & 1 == 1))) by (bit_vector);
            assert(bit(words_of(c, base), a) != bit(base.words@, a));
            assert(a < base.pages);
        }
        if differs(c, base, a) {
            assert(bit(words_of(c, base), a) != bit(base.words@, a));
            assert(c.words@.contains_key(i as usize));
            let k = choose|k: int| 0 <= k < seq.len() && *(#[trigger] seq[k]).0 == i as usize;
            let (x, y) = (*seq[k].1, base.words[i]);
            assert(b < 64 ==> ((x ^ y) >> b & 1 == 1) == ((x >> b & 1 == 1) != (y >> b & 1 == 1))) by (bit_vector);
            assert(words[k].0 == a / 64 && words[k].1 >> b & 1 == 1);
        }
    }
}

// What a reopen does with one change list. `m` is the bitmap of the checkpoint before, as it was read, and `c` on
// `base` is the bitmap of this checkpoint. Toggling the runs that the checkpoint wrote in `m` gives that bitmap, and
// `toggle` takes each run. A reopen toggles several lists, the newest first: that this gives the same is not proven.
#[expect(dead_code, unused_variables, reason = "only Verus reads it")]
fn runs_turn_the_base_into_the_bitmap(c: &Changes, base: &Bitmap, m: &mut Bitmap)
    requires
        runs_pre(*c, *base),
        inv(*old(m)),
        old(m).pages == base.pages,
        in_use(*old(m)) == in_use(*base),
    ensures
        inv(*final(m)),
        final(m).pages == base.pages,
        in_use(*final(m)) == pages_of(*c, *base),
        final(m).words@ == words_of(*c, *base),
{
    let runs = c.runs(base);
    let mut n = 0;
    while n < runs.len()
        invariant
            n <= runs.len(),
            runs_post(*c, *base, runs),
            inv(*m),
            m.pages == base.pages,
            forall|a: int| 0 <= a ==> in_use(*m).contains(a) == (in_use(*base).contains(a) != #[trigger] turned(runs@.take(n as int), a)),
        decreases runs.len() - n,
    {
        let (addr, len) = unpack_run(runs[n]);
        proof {
            unpacking(runs[n as int]);
            assert(in_run(runs[n as int], addr + len - 1));
        }
        let ghost before = *m;
        let ok = m.toggle(addr, len);
        assert(ok);
        proof {
            assert(runs@.take(n + 1) =~= runs@.take(n as int).push(runs[n as int]));
            assert forall|a: int| 0 <= a implies in_use(*m).contains(a) == (in_use(*base).contains(a) != #[trigger] turned(
                runs@.take(n + 1),
                a,
            )) by {
                one_more_run(runs@.take(n as int), runs[n as int], a);
                assert(in_use(*m).contains(a) == (in_use(before).contains(a) != (addr <= a < addr + len)));
            }
        }
        n += 1;
    }
    proof {
        assert(runs@.take(runs.len() as int) =~= runs@);
        assert forall|a: int| in_use(*m).contains(a) == pages_of(*c, *base).contains(a) by {
            if 0 <= a {
                assert(turned(runs@.take(n as int), a) == differs(*c, *base, a));
            }
        }
        assert(in_use(*m) =~= pages_of(*c, *base));
        assert(words_of(*c, *base).len() == m.words.len());
        assert forall|p: int| 0 <= p < m.words.len() * 64 implies #[trigger] bit(m.words@, p) == bit(words_of(*c, *base), p) by {
            assert(bit(m.words@, p) == in_use(*m).contains(p));
            assert(bit(words_of(*c, *base), p) == pages_of(*c, *base).contains(p));
        }
        same_bits(m.words@, words_of(*c, *base));
    }
}

} // verus!
