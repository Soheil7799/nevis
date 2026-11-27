//! What the library's fallible functions return when they fail (`Error`): a value to show or
//! act on, never a panic.

use std::fmt;
use std::io;

use crate::keys::KeysError;

/// Why a library function failed.
///
/// ```
/// let err = libnevis::Error::from(std::io::Error::from(std::io::ErrorKind::NotFound));
/// assert!(matches!(&err, libnevis::Error::Io(e) if e.kind() == std::io::ErrorKind::NotFound));
/// assert_eq!(err.to_string(), "entity not found");
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Reading, writing or moving a file failed (the caller knows which file).
    Io(io::Error),
    /// `bind_default_keys` bound nothing.
    Keys(KeysError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(err) => err.fmt(f),
            Error::Keys(err) => err.fmt(f),
        }
    }
}

/// Transparent: `Display` is the inner error's, so `source` is the inner error's source (an error
/// report then never says the same thing twice).
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(err) => std::error::Error::source(err),
            Error::Keys(err) => std::error::Error::source(err),
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(err)
    }
}

impl From<KeysError> for Error {
    fn from(err: KeysError) -> Self {
        Error::Keys(err)
    }
}
