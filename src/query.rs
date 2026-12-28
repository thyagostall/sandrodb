use sqlparser::ast;
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Token;

use crate::error::{Error, Result};
use crate::table::Value;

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
pub struct Scan {
    pub table: String,
    pub filter: Option<Expr>,
    pub offset: u64,
    pub limit: Option<u64>,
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
        _ => Err(Error::UnsupportedSql(sql_statement.to_string())),
    }
}

fn convert_select(sql_query: &ast::Query) -> Result<Select> {
    let ast::SetExpr::Select(sql_select) = sql_query.body.as_ref() else {
        return Err(Error::UnsupportedSql(sql_query.to_string()));
    };

    if !is_plain_select(sql_query, sql_select) {
        return Err(Error::UnsupportedSql(sql_query.to_string()));
    }

    let outputs = sql_select
        .projection
        .iter()
        .map(convert_select_output)
        .collect::<Result<_>>()?;
    let (offset, limit) = convert_limit_clause(sql_query.limit_clause.as_ref())?;

    let scan = Scan {
        table: convert_table_name(&sql_select.from)?,
        filter: sql_select
            .selection
            .as_ref()
            .map(convert_expr)
            .transpose()?,
        offset,
        limit,
    };

    Ok(Select { outputs, scan })
}

fn is_plain_select(sql_query: &ast::Query, sql_select: &ast::Select) -> bool {
    let is_plain_query = sql_query.with.is_none()
        && sql_query.order_by.is_none()
        && sql_query.fetch.is_none()
        && sql_query.locks.is_empty()
        && sql_query.for_clause.is_none()
        && sql_query.settings.is_none()
        && sql_query.format_clause.is_none()
        && sql_query.pipe_operators.is_empty();

    let grouping_is_empty = sql_select.group_by == ast::GroupByExpr::Expressions(vec![], vec![])
        && sql_select.having.is_none()
        && sql_select.named_window.is_empty()
        && sql_select.qualify.is_none();

    let modifiers_are_empty = sql_select.distinct.is_none()
        && sql_select.select_modifiers.is_none()
        && sql_select.top.is_none()
        && sql_select.into.is_none()
        && sql_select.exclude.is_none()
        && sql_select.value_table_mode.is_none()
        && sql_select.optimizer_hints.is_empty()
        && sql_select.flavor == ast::SelectFlavor::Standard;

    let extra_clauses_are_empty = sql_select.lateral_views.is_empty()
        && sql_select.prewhere.is_none()
        && sql_select.connect_by.is_empty()
        && sql_select.cluster_by.is_empty()
        && sql_select.distribute_by.is_empty()
        && sql_select.sort_by.is_empty();

    is_plain_query && grouping_is_empty && modifiers_are_empty && extra_clauses_are_empty
}

fn convert_select_output(sql_select_item: &ast::SelectItem) -> Result<SelectOutput> {
    match sql_select_item {
        ast::SelectItem::Wildcard(options)
            if *options == ast::WildcardAdditionalOptions::default() =>
        {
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

fn convert_table_name(sql_from: &[ast::TableWithJoins]) -> Result<String> {
    let [sql_table_with_joins] = sql_from else {
        return Err(Error::UnsupportedSql(
            "expected exactly one table in FROM".to_string(),
        ));
    };

    let build_unsupported_error = || Error::UnsupportedSql(sql_table_with_joins.to_string());

    let ast::TableWithJoins {
        relation:
            ast::TableFactor::Table {
                name,
                alias: None,
                args: None,
                ..
            },
        joins,
    } = sql_table_with_joins
    else {
        return Err(build_unsupported_error());
    };

    let [ast::ObjectNamePart::Identifier(identifier)] = name.0.as_slice() else {
        return Err(build_unsupported_error());
    };

    if !joins.is_empty() {
        return Err(build_unsupported_error());
    }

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

            let limit = limit.as_ref().map(convert_row_count).transpose()?;

            Ok((offset, limit))
        }

        Some(sql_limit_clause) => Err(Error::UnsupportedSql(sql_limit_clause.to_string())),
    }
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
        assert_unsupported("DROP TABLE users");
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

    fn parse_select(sql: &str) -> Select {
        let Statement::Select(select) = parse_statement(sql).unwrap();

        select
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

    fn build_binary(operator: BinaryOperator, left: Expr, right: Expr) -> Expr {
        Expr::Binary(operator, Box::new(left), Box::new(right))
    }
}
