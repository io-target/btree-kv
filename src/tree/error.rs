use std::fmt;

/// Why a tree call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The key is longer than a page of this size takes.
    KeyTooLong { len: usize, max: usize },
    /// Key plus value is longer than a page of this size takes. The caller splits such a value.
    EntryTooLarge { len: usize, max: usize },
    /// The device failed.
    Io(crate::io::Error),
    /// What was read from the device is not what was written there.
    Corrupt(String),
    /// A device write failed earlier, or a checkpoint failed or was dropped after it began. The tree must be opened again.
    Poisoned,
    /// The batch touches more pages than the cache can hold at once, or has 4 GiB or more.
    BatchTooLarge,
    /// The device has no room for the change.
    NoSpace,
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
            Error::Io(e) => write!(f, "{e}"),
            Error::Corrupt(m) => write!(f, "corrupt: {m}"),
            Error::Poisoned => f.write_str("a device write or a checkpoint failed earlier; open the tree again"),
            Error::BatchTooLarge => {
                f.write_str("the batch touches more pages than the cache holds, or has 4 GiB or more")
            }
            Error::NoSpace => f.write_str("no space left on the device"),
            Error::BadBatch(m) => write!(f, "bad batch: {m}"),
            Error::BadConfig(m) => write!(f, "bad configuration: {m}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
