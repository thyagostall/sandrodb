use std::sync::Arc;

use futures::stream;
use pgwire::api::Type;
use pgwire::api::results::{DataRowEncoder, FieldFormat, FieldInfo, QueryResponse, Response, Tag};
use pgwire::error::{ErrorInfo, PgWireResult, SEVERITY_ERROR, SEVERITY_WARNING};
use pgwire::messages::data::DataRow;

use crate::error::Error;
use crate::evaluation::{ExprType, ExprValue};
use crate::executor::{CommandStatus, ResultColumn};
use crate::session::{QueryResult, Warning};

pub fn translate_result(result: &QueryResult) -> PgWireResult<Response> {
    let response = match result.status {
        CommandStatus::Select => Response::Query(build_query_response(result)?),

        CommandStatus::Insert(count) => {
            Response::Execution(Tag::new("INSERT").with_oid(0).with_rows(count as usize))
        }

        CommandStatus::Update(count) => {
            Response::Execution(Tag::new("UPDATE").with_rows(count as usize))
        }

        CommandStatus::Delete(count) => {
            Response::Execution(Tag::new("DELETE").with_rows(count as usize))
        }

        CommandStatus::CreateTable => Response::Execution(Tag::new("CREATE TABLE")),
        CommandStatus::CreateIndex => Response::Execution(Tag::new("CREATE INDEX")),
        CommandStatus::DropTable => Response::Execution(Tag::new("DROP TABLE")),

        CommandStatus::Begin => Response::TransactionStart(Tag::new("BEGIN")),
        CommandStatus::Commit => Response::TransactionEnd(Tag::new("COMMIT")),
        CommandStatus::Rollback => Response::TransactionEnd(Tag::new("ROLLBACK")),
    };

    Ok(response)
}

fn build_query_response(result: &QueryResult) -> PgWireResult<QueryResponse> {
    let fields: Arc<Vec<FieldInfo>> =
        Arc::new(result.columns.iter().map(build_field_info).collect());
    let mut encoder = DataRowEncoder::new(fields.clone());

    let data_rows = result
        .rows
        .iter()
        .map(|row| encode_row(&mut encoder, row))
        .collect::<PgWireResult<Vec<DataRow>>>()?;

    Ok(QueryResponse::new(
        fields,
        stream::iter(data_rows.into_iter().map(Ok)),
    ))
}

fn build_field_info(column: &ResultColumn) -> FieldInfo {
    let field_type = match column.expr_type {
        ExprType::Bool => Type::BOOL,
        ExprType::Int64 => Type::INT8,
        ExprType::Bytes => Type::BYTEA,
    };

    FieldInfo::new(
        column.name.clone(),
        None,
        None,
        field_type,
        FieldFormat::Text,
    )
}

fn encode_row(encoder: &mut DataRowEncoder, row: &[ExprValue]) -> PgWireResult<DataRow> {
    for value in row {
        match value {
            ExprValue::Bool(boolean) => encoder.encode_field(boolean)?,
            ExprValue::Int64(number) => encoder.encode_field(number)?,
            ExprValue::Bytes(bytes) => encoder.encode_field(&bytes.as_slice())?,
        }
    }

    Ok(encoder.take_row())
}

pub fn translate_error(error: &Error) -> ErrorInfo {
    let code = match error {
        Error::KeyInvalid | Error::ValInvalid => "54000",
        Error::BadFile | Error::Corrupt => "XX001",
        Error::Io(_) => "58030",

        Error::InvalidSchema(_) => "42P16",
        Error::TableNotFound(_) => "42P01",
        Error::TableExists(_) => "42P07",
        Error::IndexNotFound(_) => "42704",

        Error::MissingColumn(_) => "23502",
        Error::ExtraColumn(_) | Error::UnknownColumn(_) => "42703",
        Error::DuplicateColumn(_) => "42701",
        Error::WrongType(_) | Error::TypeMismatch(_) => "42804",
        Error::DuplicateKey(_) => "23505",

        Error::TransactionAborted => "25P02",
        Error::Conflict => "40001",

        Error::SqlSyntax(_) => "42601",
        Error::UnsupportedSql(_) => "0A000",
        Error::NumericOverflow => "22003",
        Error::DivisionByZero => "22012",
    };

    ErrorInfo::new(
        SEVERITY_ERROR.to_string(),
        code.to_string(),
        error.to_string(),
    )
}

pub fn translate_warning(warning: Warning) -> ErrorInfo {
    let code = match warning {
        Warning::TransactionAlreadyOpen => "25001",
        Warning::TransactionMissing => "25P01",
    };

    ErrorInfo::new(
        SEVERITY_WARNING.to_string(),
        code.to_string(),
        warning.to_string(),
    )
}
