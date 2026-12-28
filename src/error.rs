use std::fmt;
use std::io;

use sqlparser::parser::ParserError;

#[derive(Debug)]
pub enum Error {
    KeyInvalid,
    ValInvalid,
    BadFile,
    Corrupt,
    InvalidSchema(String),
    MissingColumn(String),
    ExtraColumn(String),
    DuplicateColumn(String),
    WrongType(String),
    TableNotFound(String),
    TableExists(String),
    DuplicateKey(String),
    IndexNotFound(String),
    TransactionAborted,
    Conflict,
    SqlSyntax(String),
    UnsupportedSql(String),
    UnknownColumn(String),
    TypeMismatch(String),
    NumericOverflow,
    DivisionByZero,
    Io(io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::KeyInvalid => write!(f, "key is empty or too long"),
            Error::ValInvalid => write!(f, "value is too long"),
            Error::BadFile => write!(f, "file is not a SandroDB database"),
            Error::Corrupt => write!(f, "database page is corrupt"),
            Error::InvalidSchema(reason) => write!(f, "invalid table definition: {reason}"),
            Error::MissingColumn(column) => write!(f, "missing column {column}"),
            Error::ExtraColumn(column) => write!(f, "extra column {column}"),
            Error::DuplicateColumn(column) => write!(f, "column {column} given twice"),
            Error::WrongType(column) => write!(f, "wrong type for column {column}"),
            Error::TableNotFound(table) => write!(f, "table {table} does not exist"),
            Error::TableExists(table) => write!(f, "table {table} already exists"),
            Error::DuplicateKey(table) => write!(f, "duplicate primary key in table {table}"),
            Error::IndexNotFound(columns) => write!(f, "no index covers columns {columns}"),
            Error::TransactionAborted => write!(f, "transaction was aborted by an earlier error"),
            Error::Conflict => write!(f, "a concurrent commit changed keys this transaction read"),
            Error::SqlSyntax(reason) => write!(f, "SQL syntax error: {reason}"),
            Error::UnsupportedSql(sql) => write!(f, "unsupported SQL: {sql}"),
            Error::UnknownColumn(column) => write!(f, "column {column} does not exist"),
            Error::TypeMismatch(reason) => write!(f, "type mismatch: {reason}"),
            Error::NumericOverflow => write!(f, "int64 out of range"),
            Error::DivisionByZero => write!(f, "division by zero"),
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

impl From<ParserError> for Error {
    fn from(error: ParserError) -> Error {
        Error::SqlSyntax(error.to_string())
    }
}
