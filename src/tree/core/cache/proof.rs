//! What Verus proves about the page cache: so far, two small functions. Only the feature `verify` compiles this file.

use vstd::prelude::*;

use super::super::Frame;
use super::Cache;
use crate::io::IoBuf;

verus! {

/// Frame `f` holds a page.
pub open(super) spec fn live<B: IoBuf>(c: &Cache<B>, f: u32) -> bool {
    f < c.frames@.len() && c.frames@[f as int] is Some
}

/// The contract of `frame`: the frame in place `f`, and no other.
pub open(super) spec fn frame_post<B: IoBuf>(c: &Cache<B>, f: u32, r: &Frame<B>) -> bool {
    c.frames@[f as int] == Some(*r)
}

/// Frame `f` holds a page, and its buffer is not out for a device write. Then no `expect` in `buf` fails. What the
/// `as_ref` of the buffer does is up to its type.
pub open(super) spec fn in_memory<B: IoBuf>(c: &Cache<B>, f: u32) -> bool {
    live(c, f) && c.frames@[f as int].unwrap().buf is Some
}

// If `frame` loses its contract, Verus refuses this call. Without the call, Verus would pass and verify less.
#[expect(dead_code, reason = "only Verus reads it")]
fn frame_keeps_its_contract<B: IoBuf>(c: &Cache<B>, f: u32) -> (r: &Frame<B>)
    requires
        live(c, f),
    ensures
        frame_post(c, f, r),
{
    c.frame(f)
}

// The same for `buf`.
#[expect(dead_code, reason = "only Verus reads it")]
fn buf_keeps_its_contract<B: IoBuf>(c: &Cache<B>, f: u32) -> &[u8]
    requires
        in_memory(c, f),
{
    c.buf(f)
}

} // verus!
