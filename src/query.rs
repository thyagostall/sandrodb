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

pub fn parse_expr(sql: &str) -> Result<Expr> {
    let dialect = PostgreSqlDialect {};

    let mut parser = Parser::new(&dialect)
        .try_with_sql(sql)
        .map_err(|error| Error::SqlSyntax(error.to_string()))?;

    let sql_expr = parser
        .parse_expr()
        .map_err(|error| Error::SqlSyntax(error.to_string()))?;

    parser
        .expect_token(&Token::EOF)
        .map_err(|error| Error::SqlSyntax(error.to_string()))?;

    convert_expr(&sql_expr)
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

    fn build_column(name: &str) -> Expr {
        Expr::Column(name.to_string())
    }

    fn build_binary(operator: BinaryOperator, left: Expr, right: Expr) -> Expr {
        Expr::Binary(operator, Box::new(left), Box::new(right))
    }
}
