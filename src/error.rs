use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    NotFound,
    KeyInvalid,
    ValInvalid,
    BadFile,
    Corrupt,
    Io(io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotFound => write!(f, "key not found"),
            Error::KeyInvalid => write!(f, "key is empty or too long"),
            Error::ValInvalid => write!(f, "value is too long"),
            Error::BadFile => write!(f, "file is not a SandroDB database"),
            Error::Corrupt => write!(f, "database page is corrupt"),
            Error::Io(error) => write!(f, "I/O error: {error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        Error::Io(error)
    }
}
