//! A batch: a list of changes that is applied in order, all or nothing.
//!
//! A batch is encoded once, as the caller adds operations, in the form that is also written to a log:
//!
//! ```text
//! payload_len u32 | payload | op | op | ...
//!
//! put:  1 | klen u32 | vlen u32 | key | value
//! del:  2 | klen u32 | key
//! range: 3 | start len u32 | end len u32 | start | end
//! ```
//!
//! The payload is opaque bytes of the caller. The tree is changed from this buffer and a log stores this buffer, so a
//! key or value is copied into it exactly once.
//!
//! A length has four bytes, so a longer slice is cut. Such a slice makes the whole batch 4 GiB or larger, and
//! [`Batch::ops`] refuses that.

use crate::tree::{Error, Result};
#[cfg(feature = "verify")]
use vstd::prelude::*;

#[cfg(feature = "verify")]
mod proof;

#[cfg_attr(feature = "verify", verus_verify)]
const PUT: u8 = 1;
#[cfg_attr(feature = "verify", verus_verify)]
const DEL: u8 = 2;
#[cfg_attr(feature = "verify", verus_verify)]
const DEL_RANGE: u8 = 3;

/// Most bytes of a batch. In one that is not longer, every length fits its four bytes.
#[cfg_attr(feature = "verify", verus_verify)]
const MAX_BATCH: usize = u32::MAX as usize;

/// One change of a batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op<'a> {
    Put {
        key: &'a [u8],
        val: &'a [u8],
    },
    Del {
        key: &'a [u8],
    },
    /// Remove every key from `start` (included) to `end` (excluded).
    DelRange {
        start: &'a [u8],
        end: &'a [u8],
    },
}

/// A list of changes under construction.
///
/// The whole batch, payload included, must be smaller than 4 GiB. The store refuses a larger one with
/// `BatchTooLarge` before it reads any of it.
#[cfg_attr(feature = "verify", verus_verify(external_derive))]
#[derive(Clone, Debug)]
pub struct Batch {
    buf: Vec<u8>,
    ops_at: usize,
    /// Most bytes: [`MAX_BATCH`], and less only in a test.
    max: usize,
}

#[cfg_attr(feature = "verify", verus_verify)]
impl Default for Batch {
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::new_post(&[], r)))]
    fn default() -> Self {
        Batch::new()
    }
}

#[cfg_attr(feature = "verify", verus_verify)]
impl Batch {
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::new_post(&[], r)))]
    pub fn new() -> Batch {
        Batch::with_payload(&[])
    }

    /// A batch that carries `payload`, opaque bytes of the caller, in front of its operations.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::payload_fits(payload) ensures proof::new_post(payload, r)))]
    pub fn with_payload(payload: &[u8]) -> Batch {
        let mut buf = Vec::with_capacity(4 + payload.len() + 64);
        buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        buf.extend_from_slice(payload);
        Batch {
            ops_at: buf.len(),
            buf,
            max: MAX_BATCH,
        }
    }

    /// Set `key` to `val`.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::fit(key, val) ensures proof::added(old(self), r, *final(r), *final(self), Op::Put { key, val })))]
    pub fn put(&mut self, key: &[u8], val: &[u8]) -> &mut Self {
        self.buf.push(PUT);
        self.buf.extend_from_slice(&(key.len() as u32).to_le_bytes());
        self.buf.extend_from_slice(&(val.len() as u32).to_le_bytes());
        self.buf.extend_from_slice(key);
        self.buf.extend_from_slice(val);
        self
    }

    /// Remove `key`.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::fit(key, key) ensures proof::added(old(self), r, *final(r), *final(self), Op::Del { key })))]
    pub fn del(&mut self, key: &[u8]) -> &mut Self {
        self.buf.push(DEL);
        self.buf.extend_from_slice(&(key.len() as u32).to_le_bytes());
        self.buf.extend_from_slice(key);
        self
    }

    /// Remove every key from `start` (included) to `end` (excluded).
    ///
    /// In one batch, range deletes must not overlap, and no later put may lie inside an earlier range.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::fit(start, end) ensures proof::added(old(self), r, *final(r), *final(self), Op::DelRange { start, end })))]
    pub fn del_range(&mut self, start: &[u8], end: &[u8]) -> &mut Self {
        self.buf.push(DEL_RANGE);
        self.buf.extend_from_slice(&(start.len() as u32).to_le_bytes());
        self.buf.extend_from_slice(&(end.len() as u32).to_le_bytes());
        self.buf.extend_from_slice(start);
        self.buf.extend_from_slice(end);
        self
    }

    /// Forget the operations and keep the payload, so the buffer can be used again.
    #[cfg_attr(feature = "verify", verus_spec(ensures proof::clear_post(old(self), final(self))))]
    pub fn clear(&mut self) {
        self.buf.truncate(self.ops_at);
    }

    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::is_empty_post(self, r)))]
    pub fn is_empty(&self) -> bool {
        self.buf.len() == self.ops_at
    }

    /// The whole batch as bytes: what the log stores. Its length is the size of the batch.
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::bytes_post(self, r)))]
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    /// The whole batch as its buffer, with no copy.
    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::into_bytes_post(self, r)))]
    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// The operations, in the order they were added. `Err`: the batch is too large for its lengths to be right.
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::ops_pre(self) ensures proof::ops_post(self, r)))]
    pub(crate) fn ops(&self) -> Result<Ops<'_>> {
        if self.buf.len() > self.max {
            return Err(Error::BatchTooLarge);
        }
        Ok(Ops(&self.buf[self.ops_at..]))
    }

    /// Take `max` for the most bytes, so that a test needs no batch of 4 GiB.
    #[cfg(test)]
    pub(crate) fn limit(&mut self, max: usize) {
        self.max = max;
    }
}

/// The operations of a batch.
#[cfg_attr(feature = "verify", verus_verify(external_derive))]
#[derive(Clone, Debug)]
pub struct Ops<'a>(&'a [u8]);

#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::take_post(old(b)@, final(b)@, n, r)))]
fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = b.split_at_checked(n)?;
    *b = tail;
    Some(head)
}

#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::take_len_post(old(b)@, final(b)@, r)))]
fn take_len(b: &mut &[u8]) -> Option<usize> {
    let l = take(b, 4)?;
    Some(u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize)
}

#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::next_op_post(old(b)@, final(b)@, r)))]
fn next_op<'a>(b: &mut &'a [u8]) -> Option<Op<'a>> {
    match take(b, 1)?[0] {
        PUT => {
            let (klen, vlen) = (take_len(b)?, take_len(b)?);
            Some(Op::Put {
                key: take(b, klen)?,
                val: take(b, vlen)?,
            })
        }
        DEL => {
            let klen = take_len(b)?;
            Some(Op::Del { key: take(b, klen)? })
        }
        DEL_RANGE => {
            let (slen, elen) = (take_len(b)?, take_len(b)?);
            Some(Op::DelRange {
                start: take(b, slen)?,
                end: take(b, elen)?,
            })
        }
        _ => None,
    }
}

#[cfg_attr(feature = "verify", verus_verify)]
impl<'a> Iterator for Ops<'a> {
    type Item = Op<'a>;

    #[cfg_attr(feature = "verify", verus_spec(r => ensures proof::next_post(old(self), final(self), r)))]
    fn next(&mut self) -> Option<Op<'a>> {
        if self.0.is_empty() {
            return None;
        }
        // the bytes were written by `Batch` or checked by `decode`
        #[cfg(feature = "verify")]
        proof!(use_type_invariant(&*self); proof::one_op_reads(self.0@););
        let mut rest = self.0;
        let op = next_op(&mut rest);
        debug_assert!(op.is_some(), "a batch that was not checked");
        self.0 = rest;
        op
    }
}

/// Read a batch from the bytes [`Batch::as_bytes`] gave: its payload and its operations. The slices lie in `bytes`.
#[cfg_attr(feature = "verify", verus_spec(r => ensures proof::decode_post(bytes@, r)))]
pub fn decode(bytes: &[u8]) -> Result<(&[u8], Ops<'_>)> {
    let bad = Error::BadBatch("the bytes are not a batch");
    let mut b = bytes;
    let Some(len) = take_len(&mut b) else {
        return Err(bad);
    };
    let Some(payload) = take(&mut b, len) else {
        return Err(bad);
    };
    let ops = b;
    #[cfg_attr(verus_only, verus_spec(invariant proof::decode_inv(bytes@, payload@, ops@, b@), decreases b.len()))]
    while !b.is_empty() {
        if next_op(&mut b).is_none() {
            return Err(bad);
        }
    }
    Ok((payload, Ops(ops)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::sim::Rng;

    #[test]
    fn operations_come_back_in_order() {
        let mut b = Batch::new();
        assert!(b.is_empty());
        b.put(b"k1", b"v1").del(b"k2").put(b"", b"");
        let want = [
            Op::Put { key: b"k1", val: b"v1" },
            Op::Del { key: b"k2" },
            Op::Put { key: b"", val: b"" },
        ];
        assert_eq!(b.ops().unwrap().collect::<Vec<_>>(), want);
        assert!(!b.is_empty());
    }

    #[test]
    fn decode_gives_the_payload_and_the_same_operations() {
        let mut b = Batch::with_payload(b"caller bytes");
        b.put(b"a", b"1").del(b"b");
        let (payload, ops) = decode(b.as_bytes()).unwrap();
        assert_eq!(payload, b"caller bytes");
        assert_eq!(ops.collect::<Vec<_>>(), b.ops().unwrap().collect::<Vec<_>>());
    }

    #[test]
    fn a_batch_over_its_limit_gives_no_operations() {
        let mut b = Batch::with_payload(b"p");
        assert_eq!(b.max, u32::MAX as usize);
        b.put(b"a", b"1");
        let len = b.as_bytes().len();
        b.limit(len);
        assert_eq!(b.ops().unwrap().count(), 1);
        b.limit(len - 1);
        assert_eq!(b.ops().err(), Some(Error::BatchTooLarge));
    }

    #[test]
    fn clear_keeps_the_payload() {
        let mut b = Batch::with_payload(b"p");
        b.put(b"a", b"1");
        b.clear();
        assert!(b.is_empty());
        assert_eq!(decode(b.as_bytes()).unwrap().0, b"p");
    }

    #[test]
    fn decode_refuses_damaged_bytes_without_a_panic() {
        let mut b = Batch::with_payload(b"pp");
        b.put(b"key", b"value").del(b"other").put(b"k", &[7; 300]);
        let good = b.as_bytes().to_vec();
        for cut in 0..good.len() {
            // a batch cut short is refused, unless the cut falls exactly between two operations
            if let Ok((_, ops)) = decode(&good[..cut]) {
                assert!(ops.count() < 3);
            }
        }
        let mut rng = Rng::new(1);
        for _ in 0..5000 {
            let mut bytes = good.clone();
            let at = rng.below(bytes.len() as u64) as usize;
            bytes[at] = rng.u64() as u8;
            if let Ok((_, ops)) = decode(&bytes) {
                let _ = ops.count();
            }
        }
    }
}
