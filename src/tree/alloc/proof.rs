//! What Verus proves about [`Bitmap`]: it never hands out a page that is in use, and it knows how many are free. Only
//! the feature `verify` compiles this file, and only `cargo verus verify --features verify` reads the contracts.
//!
//! The model of a map is the set of the pages in use, `in_use`. `inv` ties the fields to it. Each function has
//! its contract here, as `<function>_pre` and `<function>_post`; the lemmas they need are at the end.
//!
//! Not proven yet: which words count as changed, and every function without a contract. `from_bytes` and
//! `Changes::apply` also make or change a map: that they keep `inv` is an assumption.

use vstd::prelude::*;

use super::{Bitmap, run, unpack_run};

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

pub open(super) spec fn mark_pre(m: Bitmap, i: usize) -> bool {
    i < m.marks.len() * 64
}

/// Only the notes of what changed are different.
pub open(super) spec fn mark_post(old: Bitmap, new: Bitmap) -> bool {
    new == Bitmap { changed: new.changed, marks: new.marks, ..old } && new.marks.len() == old.marks.len()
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
    inv(new) && (new.pages, new.hint) == (old.pages, old.hint) && in_use(new) == in_use(old).insert(addr as int)
}

/// The caller must pass a page in use, as for `set`.
pub open(super) spec fn clear_pre(m: Bitmap, addr: u64) -> bool {
    inv(m) && in_use(m).contains(addr as int)
}

/// `addr` is free, and nothing else changed but the notes of what changed.
pub open(super) spec fn clear_post(old: Bitmap, new: Bitmap, addr: u64) -> bool {
    inv(new) && (new.pages, new.hint) == (old.pages, old.hint) && in_use(new) == in_use(old).remove(addr as int)
}

/// `Some`: a page of the map that was free and is in use now; no other page changed. `None`: exactly when every page
/// is in use, and nothing changed.
pub open(super) spec fn alloc_post(old: Bitmap, new: Bitmap, r: Option<u64>) -> bool {
    match r {
        Some(a) => {
            &&& a < old.pages && !in_use(old).contains(a as int)
            &&& inv(new) && new.pages == old.pages && in_use(new) == in_use(old).insert(a as int)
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

/// A map whose words are all zero has no page in use, and no bit set past the last page.
pub(super) proof fn zeros_are_free()
    ensures
        forall|m: Bitmap|
            (forall|i: int| 0 <= i < m.words.len() ==> m.words[i] == 0) && m.words.len() == groups(m.pages, 64)
                ==> #[trigger] in_use(m) == Set::<int>::empty() && forall|a: int|
                0 <= a < m.words.len() * 64 ==> !#[trigger] bit(m.words@, a),
{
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
                ==> #[trigger] set_post(m, new, addr),
{
    counts(m);
    assert forall|new: Bitmap|
        changed_word(m, new, addr, m.words[addr as int / 64] | 1u64 << (addr % 64), m.used + 1) implies #[trigger] set_post(
        m,
        new,
        addr,
    ) by {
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
                ==> #[trigger] clear_post(m, new, addr),
{
    assert(in_use(m).remove(addr as int).len() == in_use(m).len() - 1);
    assert forall|new: Bitmap|
        changed_word(m, new, addr, m.words[addr as int / 64] & !(1u64 << (addr % 64)), m.used - 1) implies #[trigger] clear_post(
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
            assert(clear_post(m, new, addr));
        }
    } else {
        assert(c < 64 && w >> c & 1 != 1 ==> w ^ 1u64 << c == w | 1u64 << c) by (bit_vector);
        setting_a_bit(m, addr);
        assert forall|new: Bitmap| changed_word(m, new, addr, w ^ 1u64 << c, m.used + 1) implies inv(new)
            && #[trigger] in_use(new) == in_use(m).insert(addr as int) by {
            assert(set_post(m, new, addr));
        }
    }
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
    assert forall|i: int| 0 <= i < a.words.len() implies a.words[i] == b.words[i] by {
        let (x, y) = (a.words[i], b.words[i]);
        assert forall|c: u64| c < 64 implies (#[trigger] (x >> c) & 1 == 1) == (y >> c & 1 == 1) by {
            let p = i * 64 + c;
            assert(bit(a.words@, p) == in_use(a).contains(p));
            assert(bit(b.words@, p) == in_use(b).contains(p));
        }
        assert((forall|c: u64| c < 64 ==> (#[trigger] (x >> c) & 1 == 1) == (y >> c & 1 == 1)) ==> x == y)
            by (bit_vector);
    }
    assert(a.words@ =~= b.words@);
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

} // verus!
