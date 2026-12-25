use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    NotFound,
    KeyInvalid,
    ValInvalid,
    BadFile,
    Corrupt,
    InvalidSchema(String),
    MissingColumn(String),
    ExtraColumn(String),
    DuplicateColumn(String),
    WrongType(String),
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
            Error::InvalidSchema(reason) => write!(f, "invalid table definition: {reason}"),
            Error::MissingColumn(column) => write!(f, "missing column {column}"),
            Error::ExtraColumn(column) => write!(f, "extra column {column}"),
            Error::DuplicateColumn(column) => write!(f, "column {column} given twice"),
            Error::WrongType(column) => write!(f, "wrong type for column {column}"),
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
