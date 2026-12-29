use std::cmp::Ordering;

use crate::error::{Error, Result};
use crate::query::{BinaryOperator, Expr, UnaryOperator};
use crate::table::{Record, TableDef, Value, ValueType};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprValue {
    Bool(bool),
    Int64(i64),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExprType {
    Bool,
    Int64,
    Bytes,
}

impl ExprValue {
    pub fn into_value(self) -> Result<Value> {
        match self {
            ExprValue::Int64(number) => Ok(Value::Int64(number)),
            ExprValue::Bytes(bytes) => Ok(Value::Bytes(bytes)),
            ExprValue::Bool(_) => Err(Error::TypeMismatch(
                "bool cannot be stored in a column".to_string(),
            )),
        }
    }

    pub(crate) fn type_name(&self) -> &'static str {
        match self {
            ExprValue::Bool(_) => "bool",
            ExprValue::Int64(_) => "int64",
            ExprValue::Bytes(_) => "bytes",
        }
    }
}

impl From<Value> for ExprValue {
    fn from(value: Value) -> ExprValue {
        match value {
            Value::Int64(number) => ExprValue::Int64(number),
            Value::Bytes(bytes) => ExprValue::Bytes(bytes),
        }
    }
}

impl From<ValueType> for ExprType {
    fn from(value_type: ValueType) -> ExprType {
        match value_type {
            ValueType::Int64 => ExprType::Int64,
            ValueType::Bytes => ExprType::Bytes,
        }
    }
}

pub fn infer_type(expr: &Expr, table_def: &TableDef) -> Result<ExprType> {
    match expr {
        Expr::Column(column) => table_def
            .find_value_type(column)
            .map(ExprType::from)
            .ok_or_else(|| Error::UnknownColumn(column.clone())),

        Expr::Literal(value) => Ok(ExprType::from(value.value_type())),

        Expr::Unary(UnaryOperator::Not, _) => Ok(ExprType::Bool),

        Expr::Unary(UnaryOperator::Negate, _) => Ok(ExprType::Int64),

        Expr::Binary(operator, _, _) => Ok(infer_binary_type(*operator)),
    }
}

pub fn evaluate(expr: &Expr, row: &Record) -> Result<ExprValue> {
    match expr {
        Expr::Column(column) => row
            .get(column)
            .cloned()
            .map(ExprValue::from)
            .ok_or_else(|| Error::UnknownColumn(column.clone())),

        Expr::Literal(value) => Ok(ExprValue::from(value.clone())),

        Expr::Unary(operator, operand) => evaluate_unary(*operator, evaluate(operand, row)?),

        Expr::Binary(operator, left, right) => {
            evaluate_binary(*operator, evaluate(left, row)?, evaluate(right, row)?)
        }
    }
}

fn infer_binary_type(operator: BinaryOperator) -> ExprType {
    match operator {
        BinaryOperator::Or
        | BinaryOperator::And
        | BinaryOperator::Equal
        | BinaryOperator::NotEqual
        | BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => ExprType::Bool,

        BinaryOperator::Add
        | BinaryOperator::Subtract
        | BinaryOperator::Multiply
        | BinaryOperator::Divide => ExprType::Int64,
    }
}

fn evaluate_unary(operator: UnaryOperator, operand: ExprValue) -> Result<ExprValue> {
    match (operator, operand) {
        (UnaryOperator::Not, ExprValue::Bool(flag)) => Ok(ExprValue::Bool(!flag)),

        (UnaryOperator::Negate, ExprValue::Int64(number)) => number
            .checked_neg()
            .map(ExprValue::Int64)
            .ok_or(Error::NumericOverflow),

        (operator, operand) => Err(Error::TypeMismatch(format!(
            "{operator:?} does not take {}",
            operand.type_name()
        ))),
    }
}

fn evaluate_binary(
    operator: BinaryOperator,
    left: ExprValue,
    right: ExprValue,
) -> Result<ExprValue> {
    match operator {
        BinaryOperator::Or | BinaryOperator::And => evaluate_logic(operator, left, right),

        BinaryOperator::Equal
        | BinaryOperator::NotEqual
        | BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => evaluate_comparison(operator, left, right),

        BinaryOperator::Add
        | BinaryOperator::Subtract
        | BinaryOperator::Multiply
        | BinaryOperator::Divide => evaluate_arithmetic(operator, left, right),
    }
}

fn evaluate_logic(
    operator: BinaryOperator,
    left: ExprValue,
    right: ExprValue,
) -> Result<ExprValue> {
    let (ExprValue::Bool(left_flag), ExprValue::Bool(right_flag)) = (&left, &right) else {
        return Err(build_operand_error(operator, &left, &right));
    };

    let combined_flag = match operator {
        BinaryOperator::Or => *left_flag || *right_flag,
        _ => *left_flag && *right_flag,
    };

    Ok(ExprValue::Bool(combined_flag))
}

fn evaluate_comparison(
    operator: BinaryOperator,
    left: ExprValue,
    right: ExprValue,
) -> Result<ExprValue> {
    let ordering = match (&left, &right) {
        (ExprValue::Bool(left_flag), ExprValue::Bool(right_flag)) => left_flag.cmp(right_flag),
        (ExprValue::Int64(left_number), ExprValue::Int64(right_number)) => {
            left_number.cmp(right_number)
        }
        (ExprValue::Bytes(left_bytes), ExprValue::Bytes(right_bytes)) => {
            left_bytes.cmp(right_bytes)
        }
        _ => return Err(build_operand_error(operator, &left, &right)),
    };

    let is_satisfied = match operator {
        BinaryOperator::Equal => ordering == Ordering::Equal,
        BinaryOperator::NotEqual => ordering != Ordering::Equal,
        BinaryOperator::Less => ordering == Ordering::Less,
        BinaryOperator::LessEqual => ordering != Ordering::Greater,
        BinaryOperator::Greater => ordering == Ordering::Greater,
        _ => ordering != Ordering::Less,
    };

    Ok(ExprValue::Bool(is_satisfied))
}

fn evaluate_arithmetic(
    operator: BinaryOperator,
    left: ExprValue,
    right: ExprValue,
) -> Result<ExprValue> {
    let (ExprValue::Int64(left_number), ExprValue::Int64(right_number)) = (&left, &right) else {
        return Err(build_operand_error(operator, &left, &right));
    };

    if operator == BinaryOperator::Divide && *right_number == 0 {
        return Err(Error::DivisionByZero);
    }

    let computed = match operator {
        BinaryOperator::Add => left_number.checked_add(*right_number),
        BinaryOperator::Subtract => left_number.checked_sub(*right_number),
        BinaryOperator::Multiply => left_number.checked_mul(*right_number),
        _ => left_number.checked_div(*right_number),
    };

    computed.map(ExprValue::Int64).ok_or(Error::NumericOverflow)
}

fn build_operand_error(operator: BinaryOperator, left: &ExprValue, right: &ExprValue) -> Error {
    Error::TypeMismatch(format!(
        "{operator:?} does not take {} and {}",
        left.type_name(),
        right.type_name()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::parse_expr;
    use crate::table::Column;

    #[test]
    fn infer_type_should_reject_unknown_column() {
        let inferred = infer_type(&parse_expr("email").unwrap(), &build_user_table());

        assert!(matches!(inferred, Err(Error::UnknownColumn(column)) if column == "email"));
    }

    #[test]
    fn infer_type_should_return_int64_for_int64_column() {
        assert_eq!(infer_type_on_user("age"), ExprType::Int64);
    }

    #[test]
    fn infer_type_should_return_bytes_for_bytes_column() {
        assert_eq!(infer_type_on_user("name"), ExprType::Bytes);
    }

    #[test]
    fn infer_type_should_return_int64_for_int64_literal() {
        assert_eq!(infer_type_on_user("1"), ExprType::Int64);
    }

    #[test]
    fn infer_type_should_return_bytes_for_bytes_literal() {
        assert_eq!(infer_type_on_user("'bob'"), ExprType::Bytes);
    }

    #[test]
    fn infer_type_should_return_int64_for_negate() {
        assert_eq!(infer_type_on_user("-age"), ExprType::Int64);
    }

    #[test]
    fn infer_type_should_return_int64_for_arithmetic() {
        for sql in ["age + 1", "age - 1", "age * 2", "age / 2"] {
            assert_eq!(infer_type_on_user(sql), ExprType::Int64, "{sql}");
        }
    }

    #[test]
    fn infer_type_should_return_bool_for_not() {
        assert_eq!(infer_type_on_user("NOT age = 1"), ExprType::Bool);
    }

    #[test]
    fn infer_type_should_return_bool_for_comparison() {
        for sql in [
            "age = 1", "age <> 1", "age < 1", "age <= 1", "age > 1", "age >= 1",
        ] {
            assert_eq!(infer_type_on_user(sql), ExprType::Bool, "{sql}");
        }
    }

    #[test]
    fn infer_type_should_return_bool_for_logic() {
        for sql in ["age = 1 OR age = 2", "age = 1 AND age = 2"] {
            assert_eq!(infer_type_on_user(sql), ExprType::Bool, "{sql}");
        }
    }

    #[test]
    fn evaluate_should_reject_unknown_column() {
        let evaluated = evaluate(&parse_expr("email").unwrap(), &build_user_row());

        assert!(matches!(evaluated, Err(Error::UnknownColumn(column)) if column == "email"));
    }

    #[test]
    fn evaluate_should_read_int64_column() {
        assert_eq!(evaluate_on_user("age"), ExprValue::Int64(30));
    }

    #[test]
    fn evaluate_should_read_bytes_column() {
        assert_eq!(evaluate_on_user("name"), ExprValue::Bytes(b"ana".to_vec()));
    }

    #[test]
    fn evaluate_should_return_literal() {
        assert_eq!(evaluate_on_user("'bob'"), ExprValue::Bytes(b"bob".to_vec()));
    }

    #[test]
    fn not_should_reject_int64() {
        assert_type_mismatch("NOT age");
    }

    #[test]
    fn not_should_invert_bool() {
        assert_eq!(evaluate_on_user("NOT age = 30"), ExprValue::Bool(false));
    }

    #[test]
    fn negate_should_reject_bytes() {
        assert_type_mismatch("-name");
    }

    #[test]
    fn negate_should_reject_overflow() {
        let row = Record::new().add_int64("age", i64::MIN);

        let evaluated = evaluate(&parse_expr("-age").unwrap(), &row);

        assert!(matches!(evaluated, Err(Error::NumericOverflow)));
    }

    #[test]
    fn negate_should_negate_int64() {
        assert_eq!(evaluate_on_user("-age"), ExprValue::Int64(-30));
    }

    #[test]
    fn and_should_reject_int64() {
        assert_type_mismatch("age = 30 AND 1");
    }

    #[test]
    fn and_should_be_false_when_one_side_is_false() {
        assert_eq!(
            evaluate_on_user("age = 30 AND age = 31"),
            ExprValue::Bool(false)
        );
    }

    #[test]
    fn and_should_be_true_when_both_sides_are_true() {
        assert_eq!(
            evaluate_on_user("age = 30 AND name = 'ana'"),
            ExprValue::Bool(true)
        );
    }

    #[test]
    fn or_should_reject_bytes() {
        assert_type_mismatch("age = 30 OR name");
    }

    #[test]
    fn or_should_be_false_when_both_sides_are_false() {
        assert_eq!(
            evaluate_on_user("age = 31 OR name = 'bob'"),
            ExprValue::Bool(false)
        );
    }

    #[test]
    fn or_should_be_true_when_one_side_is_true() {
        assert_eq!(
            evaluate_on_user("age = 31 OR name = 'ana'"),
            ExprValue::Bool(true)
        );
    }

    #[test]
    fn comparison_should_reject_int64_and_bytes() {
        assert_type_mismatch("age = name");
    }

    #[test]
    fn equal_should_compare_int64() {
        assert_eq!(evaluate_on_user("age = 30"), ExprValue::Bool(true));
    }

    #[test]
    fn equal_should_compare_bytes() {
        assert_eq!(evaluate_on_user("name = 'ana'"), ExprValue::Bool(true));
    }

    #[test]
    fn equal_should_compare_bool() {
        assert_eq!(
            evaluate_on_user("(age = 30) = (age = 31)"),
            ExprValue::Bool(false)
        );
    }

    #[test]
    fn not_equal_should_compare_int64() {
        assert_eq!(evaluate_on_user("age <> 30"), ExprValue::Bool(false));
    }

    #[test]
    fn less_should_compare_int64() {
        assert_eq!(evaluate_on_user("age < 31"), ExprValue::Bool(true));
    }

    #[test]
    fn less_should_compare_bytes_byte_by_byte() {
        assert_eq!(evaluate_on_user("'B' < 'a'"), ExprValue::Bool(true));
    }

    #[test]
    fn less_equal_should_accept_equal_values() {
        assert_eq!(evaluate_on_user("age <= 30"), ExprValue::Bool(true));
    }

    #[test]
    fn greater_should_compare_int64() {
        assert_eq!(evaluate_on_user("age > 30"), ExprValue::Bool(false));
    }

    #[test]
    fn greater_equal_should_accept_equal_values() {
        assert_eq!(evaluate_on_user("age >= 30"), ExprValue::Bool(true));
    }

    #[test]
    fn arithmetic_should_reject_bytes() {
        assert_type_mismatch("name + 1");
    }

    #[test]
    fn add_should_reject_overflow() {
        assert_overflow("9223372036854775807 + 1");
    }

    #[test]
    fn add_should_add_int64() {
        assert_eq!(evaluate_on_user("age + 1"), ExprValue::Int64(31));
    }

    #[test]
    fn subtract_should_reject_overflow() {
        assert_overflow("-9223372036854775808 - 1");
    }

    #[test]
    fn subtract_should_subtract_int64() {
        assert_eq!(evaluate_on_user("age - 1"), ExprValue::Int64(29));
    }

    #[test]
    fn multiply_should_reject_overflow() {
        assert_overflow("9223372036854775807 * 2");
    }

    #[test]
    fn multiply_should_multiply_int64() {
        assert_eq!(evaluate_on_user("age * 2"), ExprValue::Int64(60));
    }

    #[test]
    fn divide_should_reject_zero_divisor() {
        let evaluated = evaluate(&parse_expr("age / 0").unwrap(), &build_user_row());

        assert!(matches!(evaluated, Err(Error::DivisionByZero)));
    }

    #[test]
    fn divide_should_reject_overflow() {
        assert_overflow("-9223372036854775808 / -1");
    }

    #[test]
    fn divide_should_truncate_toward_zero() {
        assert_eq!(evaluate_on_user("-7 / 2"), ExprValue::Int64(-3));
    }

    fn build_user_table() -> TableDef {
        let columns = vec![
            Column::new("name", ValueType::Bytes),
            Column::new("age", ValueType::Int64),
        ];

        TableDef::new("users", columns, 1).unwrap()
    }

    fn build_user_row() -> Record {
        Record::new().add_bytes("name", b"ana").add_int64("age", 30)
    }

    fn infer_type_on_user(sql: &str) -> ExprType {
        infer_type(&parse_expr(sql).unwrap(), &build_user_table()).unwrap()
    }

    fn evaluate_on_user(sql: &str) -> ExprValue {
        evaluate(&parse_expr(sql).unwrap(), &build_user_row()).unwrap()
    }

    fn assert_type_mismatch(sql: &str) {
        let evaluated = evaluate(&parse_expr(sql).unwrap(), &build_user_row());

        assert!(
            matches!(evaluated, Err(Error::TypeMismatch(_))),
            "{sql}: {evaluated:?}"
        );
    }

    fn assert_overflow(sql: &str) {
        let evaluated = evaluate(&parse_expr(sql).unwrap(), &build_user_row());

        assert!(
            matches!(evaluated, Err(Error::NumericOverflow)),
            "{sql}: {evaluated:?}"
        );
    }
}
