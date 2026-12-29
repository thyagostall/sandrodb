use serde_json::Value as JsonValue;
use sqlparser::ast;
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Token;

use crate::error::{Error, Result};
use crate::table::{Column, TableDef, Value, ValueType};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Column(String),
    Literal(Value),
    Unary(UnaryOperator, Box<Expr>),
    Binary(BinaryOperator, Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOperator {
    Not,
    Negate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    Select(Select),
    Insert(Insert),
    Update(Update),
    Delete(Delete),
    CreateTable(TableDef),
    CreateIndex(CreateIndex),
    DropTable(String),
    Begin,
    Commit,
    Rollback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Select {
    pub outputs: Vec<SelectOutput>,
    pub scan: Scan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectOutput {
    AllColumns,
    Expr { name: String, expr: Expr },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insert {
    pub table: String,
    pub columns: Option<Vec<String>>,
    pub rows: Vec<Vec<Expr>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub assignments: Vec<Assignment>,
    pub scan: Scan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    pub column: String,
    pub expr: Expr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delete {
    pub scan: Scan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateIndex {
    pub table: String,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub table: String,
    pub filter: Option<Expr>,
    pub offset: u64,
    pub limit: Option<u64>,
}

macro_rules! reject_unsupported_fields {
    (@json $serialized_node:expr, $sql_node:expr, $($field:ident),*) => {
        match $serialized_node {
            Some(JsonValue::Object(fields))
                if fields.iter().all(|(name, value)| {
                    [$(stringify!($field)),*].contains(&name.as_str()) || is_empty_json(value)
                }) =>
            {
                Ok(())
            }

            _ => Err(Error::UnsupportedSql($sql_node.to_string())),
        }
    };

    ($sql_node:expr, $($enum_type:ident)::+ => $variant:ident { $($field:ident),* $(,)? }) => {{
        let sql_node = $sql_node;

        match sql_node {
            $($enum_type)::+::$variant { $($field,)* .. } => {
                $(let _ = $field;)*

                let serialized_node = serde_json::to_value(sql_node);
                let serialized_fields = serialized_node
                    .as_ref()
                    .ok()
                    .map(|serialized_node| &serialized_node[stringify!($variant)]);

                reject_unsupported_fields!(@json serialized_fields, sql_node, $($field),*)
            }

            _ => Err(Error::UnsupportedSql(sql_node.to_string())),
        }
    }};

    ($sql_node:expr, $($node_type:ident)::+ { $($field:ident),+ $(,)? }) => {{
        let sql_node: &$($node_type)::+ = $sql_node;
        $(let _ = &sql_node.$field;)+

        let serialized_node = serde_json::to_value(sql_node);
        reject_unsupported_fields!(@json serialized_node.as_ref().ok(), sql_node, $($field),+)
    }};
}

pub fn parse_expr(sql: &str) -> Result<Expr> {
    let dialect = PostgreSqlDialect {};

    let mut parser = Parser::new(&dialect).try_with_sql(sql)?;
    let sql_expr = parser.parse_expr()?;

    parser.expect_token(&Token::EOF)?;
    convert_expr(&sql_expr)
}

pub fn parse_statement(sql: &str) -> Result<Statement> {
    let dialect = PostgreSqlDialect {};
    let sql_statements = Parser::parse_sql(&dialect, sql)?;

    let [sql_statement] = sql_statements.as_slice() else {
        return Err(Error::UnsupportedSql(
            "expected exactly one statement".to_string(),
        ));
    };

    match sql_statement {
        ast::Statement::Query(sql_query) => convert_select(sql_query).map(Statement::Select),
        ast::Statement::Insert(sql_insert) => convert_insert(sql_insert).map(Statement::Insert),
        ast::Statement::Update(sql_update) => convert_update(sql_update).map(Statement::Update),
        ast::Statement::Delete(sql_delete) => convert_delete(sql_delete).map(Statement::Delete),
        ast::Statement::CreateTable(sql_create_table) => {
            convert_create_table(sql_create_table).map(Statement::CreateTable)
        }

        ast::Statement::CreateIndex(sql_create_index) => {
            convert_create_index(sql_create_index).map(Statement::CreateIndex)
        }

        ast::Statement::Drop { .. } => convert_drop_table(sql_statement).map(Statement::DropTable),

        ast::Statement::StartTransaction { .. } => {
            reject_unsupported_fields!(
                sql_statement,
                ast::Statement => StartTransaction { begin, transaction }
            )?;
            Ok(Statement::Begin)
        }

        ast::Statement::Commit { .. } => {
            reject_unsupported_fields!(sql_statement, ast::Statement => Commit { end })?;
            Ok(Statement::Commit)
        }

        ast::Statement::Rollback { .. } => {
            reject_unsupported_fields!(sql_statement, ast::Statement => Rollback {})?;
            Ok(Statement::Rollback)
        }

        _ => Err(Error::UnsupportedSql(sql_statement.to_string())),
    }
}

fn convert_select(sql_query: &ast::Query) -> Result<Select> {
    let ast::SetExpr::Select(sql_select) = sql_query.body.as_ref() else {
        return Err(Error::UnsupportedSql(sql_query.to_string()));
    };

    reject_unsupported_fields!(sql_query, ast::Query { body, limit_clause })?;
    reject_unsupported_fields!(
        sql_select.as_ref(),
        ast::Select {
            select_token,
            projection,
            from,
            selection,
            flavor
        }
    )?;

    if sql_select.flavor != ast::SelectFlavor::Standard {
        return Err(Error::UnsupportedSql(sql_select.to_string()));
    }

    let outputs = sql_select
        .projection
        .iter()
        .map(convert_select_output)
        .collect::<Result<_>>()?;
    let (offset, limit) = convert_limit_clause(sql_query.limit_clause.as_ref())?;

    let scan = Scan {
        table: convert_from_clause(&sql_select.from)?,
        filter: convert_filter(sql_select.selection.as_ref())?,
        offset,
        limit,
    };

    Ok(Select { outputs, scan })
}

fn convert_select_output(sql_select_item: &ast::SelectItem) -> Result<SelectOutput> {
    match sql_select_item {
        ast::SelectItem::Wildcard(options) => {
            reject_unsupported_fields!(options, ast::WildcardAdditionalOptions { wildcard_token })?;
            Ok(SelectOutput::AllColumns)
        }

        ast::SelectItem::UnnamedExpr(ast::Expr::Identifier(identifier)) => Ok(SelectOutput::Expr {
            name: identifier.value.clone(),
            expr: Expr::Column(identifier.value.clone()),
        }),

        ast::SelectItem::UnnamedExpr(sql_expr) => Ok(SelectOutput::Expr {
            name: sql_expr.to_string(),
            expr: convert_expr(sql_expr)?,
        }),

        ast::SelectItem::ExprWithAlias {
            expr: sql_expr,
            alias,
        } => Ok(SelectOutput::Expr {
            name: alias.value.clone(),
            expr: convert_expr(sql_expr)?,
        }),

        _ => Err(Error::UnsupportedSql(sql_select_item.to_string())),
    }
}

fn convert_insert(sql_insert: &ast::Insert) -> Result<Insert> {
    let build_unsupported_error = || Error::UnsupportedSql(sql_insert.to_string());

    reject_unsupported_fields!(
        sql_insert,
        ast::Insert {
            insert_token,
            into,
            table,
            columns,
            source
        }
    )?;

    let ast::TableObject::TableName(sql_table_name) = &sql_insert.table else {
        return Err(build_unsupported_error());
    };

    let columns = if sql_insert.columns.is_empty() {
        None
    } else {
        Some(
            sql_insert
                .columns
                .iter()
                .map(convert_object_name)
                .collect::<Result<Vec<_>>>()?,
        )
    };

    let rows = convert_values(
        sql_insert
            .source
            .as_deref()
            .ok_or_else(build_unsupported_error)?,
    )?;

    let row_lengths_match = match &columns {
        Some(columns) => rows.iter().all(|row| row.len() == columns.len()),
        None => rows.iter().all(|row| row.len() == rows[0].len()),
    };

    if !row_lengths_match {
        return Err(Error::SqlSyntax(
            "VALUES rows must match the column count".to_string(),
        ));
    }

    Ok(Insert {
        table: convert_object_name(sql_table_name)?,
        columns,
        rows,
    })
}

fn convert_values(sql_query: &ast::Query) -> Result<Vec<Vec<Expr>>> {
    let ast::SetExpr::Values(sql_values) = sql_query.body.as_ref() else {
        return Err(Error::UnsupportedSql(sql_query.to_string()));
    };

    reject_unsupported_fields!(sql_query, ast::Query { body })?;
    reject_unsupported_fields!(sql_values, ast::Values { rows })?;

    sql_values
        .rows
        .iter()
        .map(|sql_row| sql_row.content.iter().map(convert_expr).collect())
        .collect()
}

fn convert_update(sql_update: &ast::Update) -> Result<Update> {
    reject_unsupported_fields!(
        sql_update,
        ast::Update {
            update_token,
            table,
            assignments,
            selection,
            limit
        }
    )?;

    let assignments = sql_update
        .assignments
        .iter()
        .map(convert_assignment)
        .collect::<Result<_>>()?;

    let scan = Scan {
        table: convert_table_name(&sql_update.table)?,
        filter: convert_filter(sql_update.selection.as_ref())?,
        offset: 0,
        limit: convert_limit(sql_update.limit.as_ref())?,
    };

    Ok(Update { assignments, scan })
}

fn convert_assignment(sql_assignment: &ast::Assignment) -> Result<Assignment> {
    let ast::AssignmentTarget::ColumnName(sql_column_name) = &sql_assignment.target else {
        return Err(Error::UnsupportedSql(sql_assignment.to_string()));
    };

    Ok(Assignment {
        column: convert_object_name(sql_column_name)?,
        expr: convert_expr(&sql_assignment.value)?,
    })
}

fn convert_delete(sql_delete: &ast::Delete) -> Result<Delete> {
    reject_unsupported_fields!(
        sql_delete,
        ast::Delete {
            delete_token,
            from,
            selection,
            limit
        }
    )?;

    let (ast::FromTable::WithFromKeyword(sql_from) | ast::FromTable::WithoutKeyword(sql_from)) =
        &sql_delete.from;

    let scan = Scan {
        table: convert_from_clause(sql_from)?,
        filter: convert_filter(sql_delete.selection.as_ref())?,
        offset: 0,
        limit: convert_limit(sql_delete.limit.as_ref())?,
    };

    Ok(Delete { scan })
}

fn convert_create_table(sql_create_table: &ast::CreateTable) -> Result<TableDef> {
    reject_unsupported_fields!(
        sql_create_table,
        ast::CreateTable {
            name,
            columns,
            constraints,
            hive_distribution,
            table_options
        }
    )?;

    if sql_create_table.hive_distribution != ast::HiveDistributionStyle::NONE
        || sql_create_table.table_options != ast::CreateTableOptions::None
    {
        return Err(Error::UnsupportedSql(sql_create_table.to_string()));
    }

    let columns: Vec<Column> = sql_create_table
        .columns
        .iter()
        .map(convert_column)
        .collect::<Result<_>>()?;

    let primary_key_column_names = extract_primary_key_column_names(sql_create_table)?;

    let leading_column_names = columns
        .iter()
        .map(|column| &column.name)
        .take(primary_key_column_names.len());

    if !leading_column_names.eq(primary_key_column_names.iter()) {
        return Err(Error::InvalidSchema(
            "primary key columns must come first, in the same order".to_string(),
        ));
    }

    TableDef::new(
        &convert_object_name(&sql_create_table.name)?,
        columns,
        primary_key_column_names.len(),
    )
}

fn convert_column(sql_column: &ast::ColumnDef) -> Result<Column> {
    reject_unsupported_fields!(
        sql_column,
        ast::ColumnDef {
            name,
            data_type,
            options
        }
    )?;

    for sql_option in &sql_column.options {
        reject_unsupported_fields!(sql_option, ast::ColumnOptionDef { option })?;

        let ast::ColumnOption::PrimaryKey(sql_primary_key) = &sql_option.option else {
            return Err(Error::UnsupportedSql(sql_column.to_string()));
        };

        reject_unsupported_fields!(sql_primary_key, ast::PrimaryKeyConstraint { columns })?;
    }

    Ok(Column::new(
        &sql_column.name.value,
        convert_data_type(&sql_column.data_type)?,
    ))
}

fn convert_data_type(sql_data_type: &ast::DataType) -> Result<ValueType> {
    match sql_data_type {
        ast::DataType::BigInt(None) => Ok(ValueType::Int64),
        ast::DataType::Bytea => Ok(ValueType::Bytes),
        _ => Err(Error::UnsupportedSql(sql_data_type.to_string())),
    }
}

fn extract_primary_key_column_names(sql_create_table: &ast::CreateTable) -> Result<Vec<String>> {
    let column_primary_keys = sql_create_table
        .columns
        .iter()
        .filter(|sql_column| is_primary_key_column(sql_column))
        .map(|sql_column| Ok(vec![sql_column.name.value.clone()]));

    let constraint_primary_keys = sql_create_table
        .constraints
        .iter()
        .map(convert_primary_key_constraint);

    let primary_keys: Vec<Vec<String>> = column_primary_keys
        .chain(constraint_primary_keys)
        .collect::<Result<_>>()?;

    match primary_keys.as_slice() {
        [] => Ok(Vec::new()),
        [primary_key] => Ok(primary_key.clone()),
        _ => Err(Error::InvalidSchema("multiple primary keys".to_string())),
    }
}

fn is_primary_key_column(sql_column: &ast::ColumnDef) -> bool {
    sql_column
        .options
        .iter()
        .any(|sql_option| matches!(sql_option.option, ast::ColumnOption::PrimaryKey(_)))
}

fn convert_primary_key_constraint(sql_constraint: &ast::TableConstraint) -> Result<Vec<String>> {
    let ast::TableConstraint::PrimaryKey(sql_primary_key) = sql_constraint else {
        return Err(Error::UnsupportedSql(sql_constraint.to_string()));
    };

    reject_unsupported_fields!(sql_primary_key, ast::PrimaryKeyConstraint { columns })?;

    sql_primary_key
        .columns
        .iter()
        .map(convert_index_column)
        .collect()
}

fn convert_create_index(sql_create_index: &ast::CreateIndex) -> Result<CreateIndex> {
    reject_unsupported_fields!(
        sql_create_index,
        ast::CreateIndex {
            table_name,
            columns
        }
    )?;

    let columns = sql_create_index
        .columns
        .iter()
        .map(convert_index_column)
        .collect::<Result<_>>()?;

    Ok(CreateIndex {
        table: convert_object_name(&sql_create_index.table_name)?,
        columns,
    })
}

fn convert_drop_table(sql_statement: &ast::Statement) -> Result<String> {
    reject_unsupported_fields!(sql_statement, ast::Statement => Drop { object_type, names })?;

    let ast::Statement::Drop {
        object_type: ast::ObjectType::Table,
        names,
        ..
    } = sql_statement
    else {
        return Err(Error::UnsupportedSql(sql_statement.to_string()));
    };

    let [sql_name] = names.as_slice() else {
        return Err(Error::UnsupportedSql(sql_statement.to_string()));
    };

    convert_object_name(sql_name)
}

fn convert_index_column(sql_index_column: &ast::IndexColumn) -> Result<String> {
    reject_unsupported_fields!(sql_index_column, ast::IndexColumn { column })?;
    reject_unsupported_fields!(&sql_index_column.column, ast::OrderByExpr { expr })?;

    let ast::Expr::Identifier(identifier) = &sql_index_column.column.expr else {
        return Err(Error::UnsupportedSql(sql_index_column.to_string()));
    };

    Ok(identifier.value.clone())
}

fn convert_from_clause(sql_from: &[ast::TableWithJoins]) -> Result<String> {
    let [sql_table_with_joins] = sql_from else {
        return Err(Error::UnsupportedSql(
            "expected exactly one table in FROM".to_string(),
        ));
    };

    convert_table_name(sql_table_with_joins)
}

fn convert_table_name(sql_table_with_joins: &ast::TableWithJoins) -> Result<String> {
    reject_unsupported_fields!(sql_table_with_joins, ast::TableWithJoins { relation })?;

    let ast::TableFactor::Table { name, .. } = &sql_table_with_joins.relation else {
        return Err(Error::UnsupportedSql(sql_table_with_joins.to_string()));
    };

    reject_unsupported_fields!(&sql_table_with_joins.relation, ast::TableFactor => Table { name })?;
    convert_object_name(name)
}

fn is_empty_json(value: &JsonValue) -> bool {
    match value {
        JsonValue::Null => true,
        JsonValue::Bool(flag) => !flag,
        JsonValue::Number(_) => false,
        JsonValue::String(text) => text.is_empty(),
        JsonValue::Array(items) => items.iter().all(is_empty_json),
        JsonValue::Object(fields) => fields.values().all(is_empty_json),
    }
}

fn convert_object_name(sql_name: &ast::ObjectName) -> Result<String> {
    let [ast::ObjectNamePart::Identifier(identifier)] = sql_name.0.as_slice() else {
        return Err(Error::UnsupportedSql(sql_name.to_string()));
    };

    Ok(identifier.value.clone())
}

fn convert_limit_clause(sql_limit_clause: Option<&ast::LimitClause>) -> Result<(u64, Option<u64>)> {
    match sql_limit_clause {
        None => Ok((0, None)),

        Some(ast::LimitClause::LimitOffset {
            limit,
            offset,
            limit_by,
        }) if limit_by.is_empty() => {
            let offset = match offset {
                Some(sql_offset) => convert_row_count(&sql_offset.value)?,
                None => 0,
            };

            let limit = convert_limit(limit.as_ref())?;

            Ok((offset, limit))
        }

        Some(sql_limit_clause) => Err(Error::UnsupportedSql(sql_limit_clause.to_string())),
    }
}

fn convert_filter(sql_selection: Option<&ast::Expr>) -> Result<Option<Expr>> {
    sql_selection.map(convert_expr).transpose()
}

fn convert_limit(sql_limit: Option<&ast::Expr>) -> Result<Option<u64>> {
    sql_limit.map(convert_row_count).transpose()
}

fn convert_row_count(sql_expr: &ast::Expr) -> Result<u64> {
    match convert_expr(sql_expr)? {
        Expr::Literal(Value::Int64(count)) if count >= 0 => Ok(count as u64),
        _ => Err(Error::UnsupportedSql(sql_expr.to_string())),
    }
}

fn convert_expr(sql_expr: &ast::Expr) -> Result<Expr> {
    match sql_expr {
        ast::Expr::Identifier(identifier) => Ok(Expr::Column(identifier.value.clone())),

        ast::Expr::Value(value_with_span) => {
            convert_value(&value_with_span.value).map(Expr::Literal)
        }

        ast::Expr::Nested(nested_expr) => convert_expr(nested_expr),

        ast::Expr::UnaryOp {
            op: ast::UnaryOperator::Minus,
            expr: operand,
        } if is_number(operand) => convert_negative_number(operand),

        ast::Expr::UnaryOp {
            op: sql_operator,
            expr: operand,
        } => Ok(Expr::Unary(
            convert_unary_operator(sql_operator, sql_expr)?,
            Box::new(convert_expr(operand)?),
        )),

        ast::Expr::BinaryOp {
            left,
            op: sql_operator,
            right,
        } => Ok(Expr::Binary(
            convert_binary_operator(sql_operator, sql_expr)?,
            Box::new(convert_expr(left)?),
            Box::new(convert_expr(right)?),
        )),

        _ => Err(Error::UnsupportedSql(sql_expr.to_string())),
    }
}

fn convert_value(sql_value: &ast::Value) -> Result<Value> {
    match sql_value {
        ast::Value::Number(digits, _) => digits
            .parse()
            .map(Value::Int64)
            .map_err(|_| Error::UnsupportedSql(sql_value.to_string())),

        ast::Value::SingleQuotedString(text) => Ok(Value::Bytes(text.as_bytes().to_vec())),
        _ => Err(Error::UnsupportedSql(sql_value.to_string())),
    }
}

fn is_number(sql_expr: &ast::Expr) -> bool {
    matches!(
        sql_expr,
        ast::Expr::Value(ast::ValueWithSpan {
            value: ast::Value::Number(..),
            ..
        })
    )
}

fn convert_negative_number(sql_expr: &ast::Expr) -> Result<Expr> {
    format!("-{sql_expr}")
        .parse()
        .map(|number| Expr::Literal(Value::Int64(number)))
        .map_err(|_| Error::UnsupportedSql(format!("-{sql_expr}")))
}

fn convert_unary_operator(
    sql_operator: &ast::UnaryOperator,
    sql_expr: &ast::Expr,
) -> Result<UnaryOperator> {
    match sql_operator {
        ast::UnaryOperator::Not => Ok(UnaryOperator::Not),
        ast::UnaryOperator::Minus => Ok(UnaryOperator::Negate),
        _ => Err(Error::UnsupportedSql(sql_expr.to_string())),
    }
}

fn convert_binary_operator(
    sql_operator: &ast::BinaryOperator,
    sql_expr: &ast::Expr,
) -> Result<BinaryOperator> {
    match sql_operator {
        ast::BinaryOperator::Or => Ok(BinaryOperator::Or),
        ast::BinaryOperator::And => Ok(BinaryOperator::And),
        ast::BinaryOperator::Eq => Ok(BinaryOperator::Equal),
        ast::BinaryOperator::NotEq => Ok(BinaryOperator::NotEqual),
        ast::BinaryOperator::Lt => Ok(BinaryOperator::Less),
        ast::BinaryOperator::LtEq => Ok(BinaryOperator::LessEqual),
        ast::BinaryOperator::Gt => Ok(BinaryOperator::Greater),
        ast::BinaryOperator::GtEq => Ok(BinaryOperator::GreaterEqual),
        ast::BinaryOperator::Plus => Ok(BinaryOperator::Add),
        ast::BinaryOperator::Minus => Ok(BinaryOperator::Subtract),
        ast::BinaryOperator::Multiply => Ok(BinaryOperator::Multiply),
        ast::BinaryOperator::Divide => Ok(BinaryOperator::Divide),
        _ => Err(Error::UnsupportedSql(sql_expr.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_expr_should_reject_syntax_error() {
        assert!(matches!(parse_expr("a +"), Err(Error::SqlSyntax(_))));
    }

    #[test]
    fn parse_expr_should_reject_trailing_input() {
        assert!(matches!(parse_expr("a b"), Err(Error::SqlSyntax(_))));
    }

    #[test]
    fn parse_expr_should_reject_function_call() {
        assert!(matches!(
            parse_expr("lower(a)"),
            Err(Error::UnsupportedSql(_))
        ));
    }

    #[test]
    fn parse_expr_should_reject_qualified_column() {
        assert!(matches!(
            parse_expr("users.a"),
            Err(Error::UnsupportedSql(_))
        ));
    }

    #[test]
    fn parse_expr_should_reject_decimal_number() {
        assert!(matches!(parse_expr("1.5"), Err(Error::UnsupportedSql(_))));
    }

    #[test]
    fn parse_expr_should_reject_number_above_max_int64() {
        assert!(matches!(
            parse_expr("9223372036854775808"),
            Err(Error::UnsupportedSql(_))
        ));
    }

    #[test]
    fn parse_expr_should_reject_unsupported_operator() {
        assert!(matches!(parse_expr("a % b"), Err(Error::UnsupportedSql(_))));
    }

    #[test]
    fn parse_expr_should_parse_column() {
        assert_eq!(parse_expr("age").unwrap(), build_column("age"));
    }

    #[test]
    fn parse_expr_should_parse_number_as_int64() {
        assert_eq!(parse_expr("42").unwrap(), Expr::Literal(Value::Int64(42)));
    }

    #[test]
    fn parse_expr_should_parse_negative_number_as_int64() {
        assert_eq!(parse_expr("-42").unwrap(), Expr::Literal(Value::Int64(-42)));
    }

    #[test]
    fn parse_expr_should_parse_min_int64() {
        assert_eq!(
            parse_expr("-9223372036854775808").unwrap(),
            Expr::Literal(Value::Int64(i64::MIN))
        );
    }

    #[test]
    fn parse_expr_should_parse_string_as_bytes() {
        assert_eq!(
            parse_expr("'ana'").unwrap(),
            Expr::Literal(Value::Bytes(b"ana".to_vec()))
        );
    }

    #[test]
    fn parse_expr_should_parse_not() {
        assert_eq!(
            parse_expr("NOT a").unwrap(),
            Expr::Unary(UnaryOperator::Not, Box::new(build_column("a")))
        );
    }

    #[test]
    fn parse_expr_should_parse_negate() {
        assert_eq!(
            parse_expr("-a").unwrap(),
            Expr::Unary(UnaryOperator::Negate, Box::new(build_column("a")))
        );
    }

    #[test]
    fn parse_expr_should_parse_each_binary_operator() {
        let operators = [
            ("OR", BinaryOperator::Or),
            ("AND", BinaryOperator::And),
            ("=", BinaryOperator::Equal),
            ("<>", BinaryOperator::NotEqual),
            ("<", BinaryOperator::Less),
            ("<=", BinaryOperator::LessEqual),
            (">", BinaryOperator::Greater),
            (">=", BinaryOperator::GreaterEqual),
            ("+", BinaryOperator::Add),
            ("-", BinaryOperator::Subtract),
            ("*", BinaryOperator::Multiply),
            ("/", BinaryOperator::Divide),
        ];

        for (sql_operator, operator) in operators {
            assert_eq!(
                parse_expr(&format!("a {sql_operator} b")).unwrap(),
                build_binary(operator, build_column("a"), build_column("b"))
            );
        }
    }

    #[test]
    fn parse_expr_should_group_same_operators_from_left() {
        assert_eq!(
            parse_expr("a - b - c").unwrap(),
            build_binary(
                BinaryOperator::Subtract,
                build_binary(
                    BinaryOperator::Subtract,
                    build_column("a"),
                    build_column("b")
                ),
                build_column("c")
            )
        );
    }

    #[test]
    fn parse_expr_should_apply_multiply_before_add() {
        assert_eq!(
            parse_expr("a + b * c").unwrap(),
            build_binary(
                BinaryOperator::Add,
                build_column("a"),
                build_binary(
                    BinaryOperator::Multiply,
                    build_column("b"),
                    build_column("c")
                )
            )
        );
    }

    #[test]
    fn parse_expr_should_apply_and_before_or() {
        assert_eq!(
            parse_expr("a OR b AND c").unwrap(),
            build_binary(
                BinaryOperator::Or,
                build_column("a"),
                build_binary(BinaryOperator::And, build_column("b"), build_column("c"))
            )
        );
    }

    #[test]
    fn parse_expr_should_apply_parentheses_first() {
        assert_eq!(
            parse_expr("(a + b) * c").unwrap(),
            build_binary(
                BinaryOperator::Multiply,
                build_binary(BinaryOperator::Add, build_column("a"), build_column("b")),
                build_column("c")
            )
        );
    }

    #[test]
    fn parse_expr_should_parse_condition_with_all_levels() {
        assert_eq!(
            parse_expr("NOT a + 1 > b AND c = 'x'").unwrap(),
            build_binary(
                BinaryOperator::And,
                Expr::Unary(
                    UnaryOperator::Not,
                    Box::new(build_binary(
                        BinaryOperator::Greater,
                        build_binary(
                            BinaryOperator::Add,
                            build_column("a"),
                            Expr::Literal(Value::Int64(1))
                        ),
                        build_column("b")
                    ))
                ),
                build_binary(
                    BinaryOperator::Equal,
                    build_column("c"),
                    Expr::Literal(Value::Bytes(b"x".to_vec()))
                )
            )
        );
    }

    #[test]
    fn parse_statement_should_reject_syntax_error() {
        assert!(matches!(
            parse_statement("SELECT FROM"),
            Err(Error::SqlSyntax(_))
        ));
    }

    #[test]
    fn parse_statement_should_reject_empty_input() {
        assert_unsupported("");
    }

    #[test]
    fn parse_statement_should_reject_multiple_statements() {
        assert_unsupported("SELECT a FROM users; SELECT b FROM users");
    }

    #[test]
    fn parse_statement_should_reject_unsupported_statement() {
        assert_unsupported("TRUNCATE TABLE users");
    }

    #[test]
    fn select_should_reject_missing_from() {
        assert_unsupported("SELECT 1");
    }

    #[test]
    fn select_should_reject_multiple_tables() {
        assert_unsupported("SELECT a FROM users, orders");
    }

    #[test]
    fn select_should_reject_join() {
        assert_unsupported("SELECT a FROM users JOIN orders ON a = b");
    }

    #[test]
    fn select_should_reject_table_alias() {
        assert_unsupported("SELECT a FROM users AS u");
    }

    #[test]
    fn select_should_reject_qualified_table() {
        assert_unsupported("SELECT a FROM public.users");
    }

    #[test]
    fn select_should_reject_subquery_in_from() {
        assert_unsupported("SELECT a FROM (SELECT a FROM users) AS inner_users");
    }

    #[test]
    fn select_should_reject_qualified_wildcard() {
        assert_unsupported("SELECT users.* FROM users");
    }

    #[test]
    fn select_should_reject_distinct() {
        assert_unsupported("SELECT DISTINCT a FROM users");
    }

    #[test]
    fn select_should_reject_group_by() {
        assert_unsupported("SELECT a FROM users GROUP BY a");
    }

    #[test]
    fn select_should_reject_order_by() {
        assert_unsupported("SELECT a FROM users ORDER BY a");
    }

    #[test]
    fn select_should_reject_union() {
        assert_unsupported("SELECT a FROM users UNION SELECT a FROM orders");
    }

    #[test]
    fn select_should_reject_negative_limit() {
        assert_unsupported("SELECT a FROM users LIMIT -1");
    }

    #[test]
    fn select_should_reject_column_as_limit() {
        assert_unsupported("SELECT a FROM users LIMIT a");
    }

    #[test]
    fn select_should_reject_unsupported_output_expression() {
        assert_unsupported("SELECT lower(a) FROM users");
    }

    #[test]
    fn select_should_parse_table_without_filter_or_limit() {
        let select = parse_select("SELECT a FROM users");

        assert_eq!(
            select.scan,
            Scan {
                table: "users".to_string(),
                filter: None,
                offset: 0,
                limit: None,
            }
        );
    }

    #[test]
    fn select_should_parse_all_columns() {
        let select = parse_select("SELECT * FROM users");

        assert_eq!(select.outputs, [SelectOutput::AllColumns]);
    }

    #[test]
    fn select_should_name_column_output_after_column() {
        let select = parse_select("SELECT age FROM users");

        assert_eq!(select.outputs, [build_output("age", build_column("age"))]);
    }

    #[test]
    fn select_should_name_output_after_alias() {
        let select = parse_select("SELECT age AS years FROM users");

        assert_eq!(select.outputs, [build_output("years", build_column("age"))]);
    }

    #[test]
    fn select_should_name_expression_output_after_its_sql() {
        let select = parse_select("SELECT age + 1 FROM users");

        assert_eq!(
            select.outputs,
            [build_output(
                "age + 1",
                build_binary(
                    BinaryOperator::Add,
                    build_column("age"),
                    Expr::Literal(Value::Int64(1))
                )
            )]
        );
    }

    #[test]
    fn select_should_keep_output_order() {
        let select = parse_select("SELECT name, *, age FROM users");

        assert_eq!(
            select.outputs,
            [
                build_output("name", build_column("name")),
                SelectOutput::AllColumns,
                build_output("age", build_column("age")),
            ]
        );
    }

    #[test]
    fn select_should_parse_where_as_filter() {
        let select = parse_select("SELECT a FROM users WHERE age > 30");

        assert_eq!(
            select.scan.filter,
            Some(build_binary(
                BinaryOperator::Greater,
                build_column("age"),
                Expr::Literal(Value::Int64(30))
            ))
        );
    }

    #[test]
    fn select_should_parse_limit() {
        let select = parse_select("SELECT a FROM users LIMIT 10");

        assert_eq!((select.scan.offset, select.scan.limit), (0, Some(10)));
    }

    #[test]
    fn select_should_parse_offset() {
        let select = parse_select("SELECT a FROM users OFFSET 5");

        assert_eq!((select.scan.offset, select.scan.limit), (5, None));
    }

    #[test]
    fn select_should_parse_limit_with_offset() {
        let select = parse_select("SELECT a FROM users LIMIT 10 OFFSET 5");

        assert_eq!((select.scan.offset, select.scan.limit), (5, Some(10)));
    }

    #[test]
    fn insert_should_reject_select_source() {
        assert_unsupported("INSERT INTO users SELECT a FROM orders");
    }

    #[test]
    fn insert_should_reject_on_conflict() {
        assert_unsupported("INSERT INTO users VALUES (1) ON CONFLICT DO NOTHING");
    }

    #[test]
    fn insert_should_reject_returning() {
        assert_unsupported("INSERT INTO users VALUES (1) RETURNING a");
    }

    #[test]
    fn insert_should_reject_qualified_table() {
        assert_unsupported("INSERT INTO public.users VALUES (1)");
    }

    #[test]
    fn insert_should_reject_row_longer_than_columns() {
        assert!(matches!(
            parse_statement("INSERT INTO users (name) VALUES ('ana', 30)"),
            Err(Error::SqlSyntax(_))
        ));
    }

    #[test]
    fn insert_should_reject_rows_of_different_lengths() {
        assert!(matches!(
            parse_statement("INSERT INTO users VALUES ('ana', 30), ('bob')"),
            Err(Error::SqlSyntax(_))
        ));
    }

    #[test]
    fn insert_should_leave_columns_empty_when_omitted() {
        let insert = parse_insert("INSERT INTO users VALUES ('ana', 30)");

        assert_eq!(insert.columns, None);
    }

    #[test]
    fn insert_should_parse_columns_and_rows() {
        let insert = parse_insert("INSERT INTO users (name, age) VALUES ('ana', 30), ('bob', -1)");

        assert_eq!(
            insert,
            Insert {
                table: "users".to_string(),
                columns: Some(vec!["name".to_string(), "age".to_string()]),
                rows: vec![
                    vec![
                        Expr::Literal(Value::Bytes(b"ana".to_vec())),
                        build_int64(30)
                    ],
                    vec![
                        Expr::Literal(Value::Bytes(b"bob".to_vec())),
                        build_int64(-1)
                    ],
                ],
            }
        );
    }

    #[test]
    fn update_should_reject_from() {
        assert_unsupported("UPDATE users SET age = 1 FROM orders");
    }

    #[test]
    fn update_should_reject_returning() {
        assert_unsupported("UPDATE users SET age = 1 RETURNING age");
    }

    #[test]
    fn update_should_reject_tuple_assignment() {
        assert_unsupported("UPDATE users SET (name, age) = ('ana', 1)");
    }

    #[test]
    fn update_should_parse_assignments_without_filter() {
        let update = parse_update("UPDATE users SET age = age + 1, name = 'ana'");

        assert_eq!(
            update,
            Update {
                assignments: vec![
                    Assignment {
                        column: "age".to_string(),
                        expr: build_binary(
                            BinaryOperator::Add,
                            build_column("age"),
                            build_int64(1)
                        ),
                    },
                    Assignment {
                        column: "name".to_string(),
                        expr: Expr::Literal(Value::Bytes(b"ana".to_vec())),
                    },
                ],
                scan: build_users_scan(None, None),
            }
        );
    }

    #[test]
    fn update_should_parse_where_and_limit() {
        let update = parse_update("UPDATE users SET age = 1 WHERE age > 30 LIMIT 2");

        assert_eq!(
            update.scan,
            build_users_scan(
                Some(build_binary(
                    BinaryOperator::Greater,
                    build_column("age"),
                    build_int64(30)
                )),
                Some(2)
            )
        );
    }

    #[test]
    fn delete_should_reject_using() {
        assert_unsupported("DELETE FROM users USING orders");
    }

    #[test]
    fn delete_should_reject_returning() {
        assert_unsupported("DELETE FROM users RETURNING age");
    }

    #[test]
    fn delete_should_parse_table_without_filter() {
        let delete = parse_delete("DELETE FROM users");

        assert_eq!(delete.scan, build_users_scan(None, None));
    }

    #[test]
    fn delete_should_parse_where_and_limit() {
        let delete = parse_delete("DELETE FROM users WHERE age > 30 LIMIT 2");

        assert_eq!(
            delete.scan,
            build_users_scan(
                Some(build_binary(
                    BinaryOperator::Greater,
                    build_column("age"),
                    build_int64(30)
                )),
                Some(2)
            )
        );
    }

    #[test]
    fn create_table_should_reject_missing_primary_key() {
        assert_invalid_schema("CREATE TABLE users (id BIGINT, name BYTEA)");
    }

    #[test]
    fn create_table_should_reject_multiple_primary_keys() {
        assert_invalid_schema(
            "CREATE TABLE users (id BIGINT PRIMARY KEY, name BYTEA, PRIMARY KEY (id))",
        );
    }

    #[test]
    fn create_table_should_reject_primary_key_after_first_column() {
        assert_invalid_schema("CREATE TABLE users (id BIGINT, name BYTEA, PRIMARY KEY (name))");
    }

    #[test]
    fn create_table_should_reject_primary_key_out_of_column_order() {
        assert_invalid_schema("CREATE TABLE users (id BIGINT, name BYTEA, PRIMARY KEY (name, id))");
    }

    #[test]
    fn create_table_should_reject_primary_key_on_unknown_column() {
        assert_invalid_schema("CREATE TABLE users (id BIGINT, PRIMARY KEY (id, name))");
    }

    #[test]
    fn create_table_should_reject_duplicate_column() {
        assert_invalid_schema("CREATE TABLE users (id BIGINT PRIMARY KEY, id BYTEA)");
    }

    #[test]
    fn create_table_should_reject_text_column() {
        assert_unsupported("CREATE TABLE users (id BIGINT PRIMARY KEY, name TEXT)");
    }

    #[test]
    fn create_table_should_reject_not_null() {
        assert_unsupported("CREATE TABLE users (id BIGINT PRIMARY KEY, name BYTEA NOT NULL)");
    }

    #[test]
    fn create_table_should_reject_unique_constraint() {
        assert_unsupported("CREATE TABLE users (id BIGINT PRIMARY KEY, name BYTEA, UNIQUE (name))");
    }

    #[test]
    fn create_table_should_reject_named_primary_key() {
        assert_unsupported("CREATE TABLE users (id BIGINT, CONSTRAINT users_pk PRIMARY KEY (id))");
    }

    #[test]
    fn create_table_should_reject_if_not_exists() {
        assert_unsupported("CREATE TABLE IF NOT EXISTS users (id BIGINT PRIMARY KEY)");
    }

    #[test]
    fn create_table_should_reject_temporary_table() {
        assert_unsupported("CREATE TEMPORARY TABLE users (id BIGINT PRIMARY KEY)");
    }

    #[test]
    fn create_table_should_reject_table_options() {
        assert_unsupported("CREATE TABLE users (id BIGINT PRIMARY KEY) WITH (fillfactor = 70)");
    }

    #[test]
    fn create_table_should_parse_column_primary_key() {
        let table_def =
            parse_create_table("CREATE TABLE users (id BIGINT PRIMARY KEY, name BYTEA)");

        let expected = TableDef::new(
            "users",
            vec![
                Column::new("id", ValueType::Int64),
                Column::new("name", ValueType::Bytes),
            ],
            1,
        )
        .unwrap();

        assert_eq!(table_def, expected);
    }

    #[test]
    fn create_table_should_parse_composite_primary_key() {
        let table_def = parse_create_table(
            "CREATE TABLE users (id BIGINT, name BYTEA, age BIGINT, PRIMARY KEY (id, name))",
        );

        let expected = TableDef::new(
            "users",
            vec![
                Column::new("id", ValueType::Int64),
                Column::new("name", ValueType::Bytes),
                Column::new("age", ValueType::Int64),
            ],
            2,
        )
        .unwrap();

        assert_eq!(table_def, expected);
    }

    #[test]
    fn create_index_should_reject_name() {
        assert_unsupported("CREATE INDEX users_name ON users (name)");
    }

    #[test]
    fn create_index_should_reject_unique() {
        assert_unsupported("CREATE UNIQUE INDEX ON users (name)");
    }

    #[test]
    fn create_index_should_reject_using() {
        assert_unsupported("CREATE INDEX ON users USING hash (name)");
    }

    #[test]
    fn create_index_should_reject_where() {
        assert_unsupported("CREATE INDEX ON users (name) WHERE age > 18");
    }

    #[test]
    fn create_index_should_reject_descending_column() {
        assert_unsupported("CREATE INDEX ON users (name DESC)");
    }

    #[test]
    fn create_index_should_reject_expression() {
        assert_unsupported("CREATE INDEX ON users ((age + 1))");
    }

    #[test]
    fn create_index_should_parse_single_column() {
        let create_index = parse_create_index("CREATE INDEX ON users (name)");

        let expected = CreateIndex {
            table: "users".to_string(),
            columns: vec!["name".to_string()],
        };

        assert_eq!(create_index, expected);
    }

    #[test]
    fn create_index_should_parse_columns_in_order() {
        let create_index = parse_create_index("CREATE INDEX ON users (name, age)");

        let expected = CreateIndex {
            table: "users".to_string(),
            columns: vec!["name".to_string(), "age".to_string()],
        };

        assert_eq!(create_index, expected);
    }

    #[test]
    fn drop_table_should_reject_missing_name() {
        assert!(matches!(
            parse_statement("DROP TABLE"),
            Err(Error::SqlSyntax(_))
        ));
    }

    #[test]
    fn drop_table_should_reject_if_exists() {
        assert_unsupported("DROP TABLE IF EXISTS users");
    }

    #[test]
    fn drop_table_should_reject_cascade() {
        assert_unsupported("DROP TABLE users CASCADE");
    }

    #[test]
    fn drop_table_should_reject_multiple_tables() {
        assert_unsupported("DROP TABLE users, admins");
    }

    #[test]
    fn drop_table_should_reject_qualified_table() {
        assert_unsupported("DROP TABLE public.users");
    }

    #[test]
    fn drop_table_should_reject_other_object_type() {
        assert_unsupported("DROP VIEW users");
    }

    #[test]
    fn drop_table_should_parse_table_name() {
        assert_eq!(
            parse_statement("DROP TABLE users").unwrap(),
            Statement::DropTable("users".to_string())
        );
    }

    #[test]
    fn begin_should_reject_isolation_level() {
        assert_unsupported("BEGIN ISOLATION LEVEL SERIALIZABLE");
    }

    #[test]
    fn begin_should_reject_read_only() {
        assert_unsupported("BEGIN READ ONLY");
    }

    #[test]
    fn begin_should_parse_begin() {
        assert_eq!(parse_statement("BEGIN").unwrap(), Statement::Begin);
    }

    #[test]
    fn begin_should_parse_start_transaction() {
        assert_eq!(
            parse_statement("START TRANSACTION").unwrap(),
            Statement::Begin
        );
    }

    #[test]
    fn commit_should_reject_chain() {
        assert_unsupported("COMMIT AND CHAIN");
    }

    #[test]
    fn commit_should_parse_commit() {
        assert_eq!(parse_statement("COMMIT").unwrap(), Statement::Commit);
    }

    #[test]
    fn commit_should_parse_end() {
        assert_eq!(parse_statement("END").unwrap(), Statement::Commit);
    }

    #[test]
    fn rollback_should_reject_chain() {
        assert_unsupported("ROLLBACK AND CHAIN");
    }

    #[test]
    fn rollback_should_reject_savepoint() {
        assert_unsupported("ROLLBACK TO SAVEPOINT before_insert");
    }

    #[test]
    fn rollback_should_parse_rollback() {
        assert_eq!(parse_statement("ROLLBACK").unwrap(), Statement::Rollback);
    }

    fn parse_select(sql: &str) -> Select {
        match parse_statement(sql).unwrap() {
            Statement::Select(select) => select,
            statement => panic!("expected SELECT, got {statement:?}"),
        }
    }

    fn parse_insert(sql: &str) -> Insert {
        match parse_statement(sql).unwrap() {
            Statement::Insert(insert) => insert,
            statement => panic!("expected INSERT, got {statement:?}"),
        }
    }

    fn parse_update(sql: &str) -> Update {
        match parse_statement(sql).unwrap() {
            Statement::Update(update) => update,
            statement => panic!("expected UPDATE, got {statement:?}"),
        }
    }

    fn parse_delete(sql: &str) -> Delete {
        match parse_statement(sql).unwrap() {
            Statement::Delete(delete) => delete,
            statement => panic!("expected DELETE, got {statement:?}"),
        }
    }

    fn parse_create_table(sql: &str) -> TableDef {
        match parse_statement(sql).unwrap() {
            Statement::CreateTable(table_def) => table_def,
            statement => panic!("expected CREATE TABLE, got {statement:?}"),
        }
    }

    fn parse_create_index(sql: &str) -> CreateIndex {
        match parse_statement(sql).unwrap() {
            Statement::CreateIndex(create_index) => create_index,
            statement => panic!("expected CREATE INDEX, got {statement:?}"),
        }
    }

    fn build_users_scan(filter: Option<Expr>, limit: Option<u64>) -> Scan {
        Scan {
            table: "users".to_string(),
            filter,
            offset: 0,
            limit,
        }
    }

    fn build_int64(number: i64) -> Expr {
        Expr::Literal(Value::Int64(number))
    }

    fn assert_unsupported(sql: &str) {
        let parsed = parse_statement(sql);

        assert!(
            matches!(parsed, Err(Error::UnsupportedSql(_))),
            "{sql}: {parsed:?}"
        );
    }

    fn build_output(name: &str, expr: Expr) -> SelectOutput {
        SelectOutput::Expr {
            name: name.to_string(),
            expr,
        }
    }

    fn build_column(name: &str) -> Expr {
        Expr::Column(name.to_string())
    }

    fn assert_invalid_schema(sql: &str) {
        let parsed = parse_statement(sql);

        assert!(
            matches!(parsed, Err(Error::InvalidSchema(_))),
            "{sql}: {parsed:?}"
        );
    }

    fn build_binary(operator: BinaryOperator, left: Expr, right: Expr) -> Expr {
        Expr::Binary(operator, Box::new(left), Box::new(right))
    }
}
