use std::fmt;

/// Why a tree call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The key is longer than a page of this size takes.
    KeyTooLong { len: usize, max: usize },
    /// Key plus value is longer than a page of this size takes. The caller splits such a value.
    EntryTooLarge { len: usize, max: usize },
    /// Bytes that should be a batch are not one.
    BadBatch(&'static str),
    /// The configuration is not usable.
    BadConfig(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::KeyTooLong { len, max } => write!(f, "key of {len} bytes, at most {max}"),
            Error::EntryTooLarge { len, max } => {
                write!(f, "key plus value of {len} bytes, at most {max}")
            }
            Error::BadBatch(m) => write!(f, "bad batch: {m}"),
            Error::BadConfig(m) => write!(f, "bad configuration: {m}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
