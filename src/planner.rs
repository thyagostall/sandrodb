use std::ops::Bound;

use crate::evaluation::evaluate;
use crate::query::{BinaryOperator, Expr};
use crate::table::{IndexId, Record, TableDef, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexPlan {
    pub(crate) index: IndexId,
    pub(crate) index_conditions: Vec<Expr>,
    pub(crate) filter: Option<Expr>,
}

struct ColumnComparison {
    condition_position: usize,
    column: String,
    operator: BinaryOperator,
    value: Value,
}

struct IndexRange<'a> {
    index: IndexId,
    equal_comparisons: Vec<&'a ColumnComparison>,
    lower_comparison: Option<&'a ColumnComparison>,
    upper_comparison: Option<&'a ColumnComparison>,
}

impl IndexRange<'_> {
    fn count_covered_columns(&self) -> usize {
        let has_range = self.lower_comparison.is_some() || self.upper_comparison.is_some();

        self.equal_comparisons.len() + usize::from(has_range)
    }

    fn list_comparisons(&self) -> impl Iterator<Item = &ColumnComparison> {
        self.equal_comparisons
            .iter()
            .copied()
            .chain(self.lower_comparison)
            .chain(self.upper_comparison)
    }
}

pub(crate) fn plan_index(filter: Option<&Expr>, table_def: &TableDef) -> IndexPlan {
    let conditions = filter.map(collect_conditions).unwrap_or_default();

    let comparisons: Vec<ColumnComparison> = conditions
        .iter()
        .enumerate()
        .filter_map(|(position, condition)| {
            extract_column_comparison(position, condition, table_def)
        })
        .collect();

    let index_range = table_def
        .index_ids()
        .map(|index| build_index_range(index, table_def, &comparisons))
        .rev()
        .max_by_key(IndexRange::count_covered_columns)
        .expect("every table has a primary key");

    let filter_conditions = conditions
        .iter()
        .enumerate()
        .filter(|(position, _)| {
            !index_range
                .list_comparisons()
                .any(|comparison| comparison.condition_position == *position)
        })
        .map(|(_, condition)| (*condition).clone());

    IndexPlan {
        index: index_range.index,
        index_conditions: index_range
            .list_comparisons()
            .map(build_condition)
            .collect(),
        filter: filter_conditions.reduce(|left, right| {
            Expr::Binary(BinaryOperator::And, Box::new(left), Box::new(right))
        }),
    }
}

pub(crate) fn build_index_bounds(plan: &IndexPlan) -> (Bound<Record>, Bound<Record>) {
    let mut equal_prefix = Record::new();
    let mut lower_condition = None;
    let mut upper_condition = None;

    for condition in &plan.index_conditions {
        let (column, operator, value) = read_condition(condition);

        match operator {
            BinaryOperator::Equal => equal_prefix = equal_prefix.add_value(column, value.clone()),
            BinaryOperator::Greater | BinaryOperator::GreaterEqual => {
                lower_condition = Some((column, operator, value));
            }
            _ => upper_condition = Some((column, operator, value)),
        }
    }

    (
        build_bound(&equal_prefix, lower_condition, BinaryOperator::Greater),
        build_bound(&equal_prefix, upper_condition, BinaryOperator::Less),
    )
}

fn collect_conditions(filter: &Expr) -> Vec<&Expr> {
    match filter {
        Expr::Binary(BinaryOperator::And, left, right) => {
            let mut conditions = collect_conditions(left);

            conditions.extend(collect_conditions(right));
            conditions
        }

        _ => vec![filter],
    }
}

fn extract_column_comparison(
    condition_position: usize,
    condition: &Expr,
    table_def: &TableDef,
) -> Option<ColumnComparison> {
    let Expr::Binary(operator, left, right) = condition else {
        return None;
    };

    let (column, constant, operator) = match (left.as_ref(), right.as_ref()) {
        (Expr::Column(column), constant) => (column, constant, *operator),
        (constant, Expr::Column(column)) => (column, constant, flip_comparison(*operator)?),
        _ => return None,
    };

    let value = evaluate(constant, &Record::new()).ok()?.into_value().ok()?;

    if table_def.find_value_type(column)? != value.value_type() {
        return None;
    }

    Some(ColumnComparison {
        condition_position,
        column: column.clone(),
        operator,
        value,
    })
}

fn flip_comparison(operator: BinaryOperator) -> Option<BinaryOperator> {
    match operator {
        BinaryOperator::Equal => Some(BinaryOperator::Equal),
        BinaryOperator::Less => Some(BinaryOperator::Greater),
        BinaryOperator::LessEqual => Some(BinaryOperator::GreaterEqual),
        BinaryOperator::Greater => Some(BinaryOperator::Less),
        BinaryOperator::GreaterEqual => Some(BinaryOperator::LessEqual),
        _ => None,
    }
}

fn build_index_range<'a>(
    index: IndexId,
    table_def: &TableDef,
    comparisons: &'a [ColumnComparison],
) -> IndexRange<'a> {
    let find_comparison = |column: &str, operators: &[BinaryOperator]| {
        comparisons.iter().find(|comparison| {
            comparison.column == column && operators.contains(&comparison.operator)
        })
    };

    let mut equal_comparisons = Vec::new();

    for column in table_def.build_index_column_names(index) {
        match find_comparison(column, &[BinaryOperator::Equal]) {
            Some(comparison) => equal_comparisons.push(comparison),

            None => {
                return IndexRange {
                    index,
                    equal_comparisons,
                    lower_comparison: find_comparison(
                        column,
                        &[BinaryOperator::Greater, BinaryOperator::GreaterEqual],
                    ),
                    upper_comparison: find_comparison(
                        column,
                        &[BinaryOperator::Less, BinaryOperator::LessEqual],
                    ),
                };
            }
        }
    }

    IndexRange {
        index,
        equal_comparisons,
        lower_comparison: None,
        upper_comparison: None,
    }
}

fn build_condition(comparison: &ColumnComparison) -> Expr {
    Expr::Binary(
        comparison.operator,
        Box::new(Expr::Column(comparison.column.clone())),
        Box::new(Expr::Literal(comparison.value.clone())),
    )
}

fn read_condition(condition: &Expr) -> (&str, BinaryOperator, &Value) {
    let Expr::Binary(operator, left, right) = condition else {
        unreachable!("index conditions are built by build_condition");
    };

    let (Expr::Column(column), Expr::Literal(value)) = (left.as_ref(), right.as_ref()) else {
        unreachable!("index conditions are built by build_condition");
    };

    (column, *operator, value)
}

fn build_bound(
    equal_prefix: &Record,
    range_condition: Option<(&str, BinaryOperator, &Value)>,
    excluding_operator: BinaryOperator,
) -> Bound<Record> {
    let Some((column, operator, value)) = range_condition else {
        if equal_prefix.column_names().is_empty() {
            return Bound::Unbounded;
        }

        return Bound::Included(equal_prefix.clone());
    };

    let bound_record = equal_prefix.clone().add_value(column, value.clone());

    if operator == excluding_operator {
        Bound::Excluded(bound_record)
    } else {
        Bound::Included(bound_record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::parse_expr;
    use crate::table::{Column, ValueType};

    const AGE_INDEX: IndexId = IndexId::Secondary(0);
    const CITY_AGE_INDEX: IndexId = IndexId::Secondary(1);

    #[test]
    fn plan_index_should_scan_primary_key_without_filter() {
        assert_eq!(
            plan_index(None, &build_users_table_def()),
            build_plan(IndexId::PrimaryKey, &[], None)
        );
    }

    #[test]
    fn plan_index_should_keep_column_inside_expression_in_filter() {
        assert_eq!(
            plan_filter("age + 1 = 31"),
            build_plan(IndexId::PrimaryKey, &[], Some("age + 1 = 31"))
        );
    }

    #[test]
    fn plan_index_should_keep_or_in_filter() {
        assert_eq!(
            plan_filter("age = 30 OR age = 31"),
            build_plan(IndexId::PrimaryKey, &[], Some("age = 30 OR age = 31"))
        );
    }

    #[test]
    fn plan_index_should_keep_not_equal_in_filter() {
        assert_eq!(
            plan_filter("age <> 30"),
            build_plan(IndexId::PrimaryKey, &[], Some("age <> 30"))
        );
    }

    #[test]
    fn plan_index_should_keep_value_of_other_type_in_filter() {
        assert_eq!(
            plan_filter("age = 'thirty'"),
            build_plan(IndexId::PrimaryKey, &[], Some("age = 'thirty'"))
        );
    }

    #[test]
    fn plan_index_should_keep_column_compared_with_column_in_filter() {
        assert_eq!(
            plan_filter("age = name"),
            build_plan(IndexId::PrimaryKey, &[], Some("age = name"))
        );
    }

    #[test]
    fn plan_index_should_use_primary_key_for_equal() {
        assert_eq!(
            plan_filter("name = 'ana'"),
            build_plan(IndexId::PrimaryKey, &["name = 'ana'"], None)
        );
    }

    #[test]
    fn plan_index_should_use_index_for_equal() {
        assert_eq!(
            plan_filter("age = 30"),
            build_plan(AGE_INDEX, &["age = 30"], None)
        );
    }

    #[test]
    fn plan_index_should_evaluate_constant_expression() {
        assert_eq!(
            plan_filter("age = 10 + 20"),
            build_plan(AGE_INDEX, &["age = 30"], None)
        );
    }

    #[test]
    fn plan_index_should_flip_constant_on_left() {
        assert_eq!(
            plan_filter("30 < age"),
            build_plan(AGE_INDEX, &["age > 30"], None)
        );
    }

    #[test]
    fn plan_index_should_use_index_for_closed_range() {
        assert_eq!(
            plan_filter("age > 30 AND age <= 40"),
            build_plan(AGE_INDEX, &["age > 30", "age <= 40"], None)
        );
    }

    #[test]
    fn plan_index_should_use_equal_prefix_then_range() {
        assert_eq!(
            plan_filter("city = 'rio' AND age > 30"),
            build_plan(CITY_AGE_INDEX, &["city = 'rio'", "age > 30"], None)
        );
    }

    #[test]
    fn plan_index_should_prefer_index_covering_more_columns() {
        assert_eq!(
            plan_filter("age = 30 AND city = 'rio'"),
            build_plan(CITY_AGE_INDEX, &["city = 'rio'", "age = 30"], None)
        );
    }

    #[test]
    fn plan_index_should_prefer_primary_key_on_tie() {
        assert_eq!(
            plan_filter("age > 30 AND name = 'ana'"),
            build_plan(IndexId::PrimaryKey, &["name = 'ana'"], Some("age > 30"))
        );
    }

    #[test]
    fn plan_index_should_keep_unused_conditions_in_filter() {
        assert_eq!(
            plan_filter("city = 'rio' AND age > 30 AND name <> 'bob'"),
            build_plan(
                CITY_AGE_INDEX,
                &["city = 'rio'", "age > 30"],
                Some("name <> 'bob'")
            )
        );
    }

    #[test]
    fn plan_index_should_keep_second_range_on_same_column_in_filter() {
        assert_eq!(
            plan_filter("age > 30 AND age > 35"),
            build_plan(AGE_INDEX, &["age > 30"], Some("age > 35"))
        );
    }

    #[test]
    fn plan_index_should_find_conditions_in_nested_and() {
        assert_eq!(
            plan_filter("(age > 30 AND city > 'a') AND age < 40"),
            build_plan(AGE_INDEX, &["age > 30", "age < 40"], Some("city > 'a'"))
        );
    }

    #[test]
    fn build_index_bounds_should_scan_everything_without_conditions() {
        assert_eq!(
            build_condition_bounds(&[]),
            (Bound::Unbounded, Bound::Unbounded)
        );
    }

    #[test]
    fn build_index_bounds_should_include_equal_value_on_both_sides() {
        let age = build_record(&[("age", Value::Int64(30))]);

        assert_eq!(
            build_condition_bounds(&["age = 30"]),
            (Bound::Included(age.clone()), Bound::Included(age))
        );
    }

    #[test]
    fn build_index_bounds_should_include_greater_equal() {
        let age = build_record(&[("age", Value::Int64(30))]);

        assert_eq!(
            build_condition_bounds(&["age >= 30"]),
            (Bound::Included(age), Bound::Unbounded)
        );
    }

    #[test]
    fn build_index_bounds_should_exclude_greater() {
        let age = build_record(&[("age", Value::Int64(30))]);

        assert_eq!(
            build_condition_bounds(&["age > 30"]),
            (Bound::Excluded(age), Bound::Unbounded)
        );
    }

    #[test]
    fn build_index_bounds_should_include_less_equal() {
        let age = build_record(&[("age", Value::Int64(40))]);

        assert_eq!(
            build_condition_bounds(&["age <= 40"]),
            (Bound::Unbounded, Bound::Included(age))
        );
    }

    #[test]
    fn build_index_bounds_should_exclude_less() {
        let age = build_record(&[("age", Value::Int64(40))]);

        assert_eq!(
            build_condition_bounds(&["age < 40"]),
            (Bound::Unbounded, Bound::Excluded(age))
        );
    }

    #[test]
    fn build_index_bounds_should_put_equal_prefix_before_range() {
        let city = build_record(&[("city", build_bytes("rio"))]);
        let city_and_age = city.clone().add_value("age", Value::Int64(30));

        assert_eq!(
            build_condition_bounds(&["city = 'rio'", "age > 30"]),
            (Bound::Excluded(city_and_age), Bound::Included(city))
        );
    }

    fn build_users_table_def() -> TableDef {
        let columns = vec![
            Column::new("name", ValueType::Bytes),
            Column::new("age", ValueType::Int64),
            Column::new("city", ValueType::Bytes),
        ];

        TableDef::new("users", columns, 1)
            .unwrap()
            .add_index(&["age"])
            .unwrap()
            .add_index(&["city", "age"])
            .unwrap()
    }

    fn plan_filter(filter: &str) -> IndexPlan {
        plan_index(Some(&parse_expr(filter).unwrap()), &build_users_table_def())
    }

    fn build_plan(index: IndexId, index_conditions: &[&str], filter: Option<&str>) -> IndexPlan {
        IndexPlan {
            index,
            index_conditions: index_conditions
                .iter()
                .map(|condition| parse_expr(condition).unwrap())
                .collect(),
            filter: filter.map(|filter| parse_expr(filter).unwrap()),
        }
    }

    fn build_condition_bounds(index_conditions: &[&str]) -> (Bound<Record>, Bound<Record>) {
        build_index_bounds(&build_plan(IndexId::PrimaryKey, index_conditions, None))
    }

    fn build_record(columns: &[(&str, Value)]) -> Record {
        columns
            .iter()
            .fold(Record::new(), |record, (column, value)| {
                record.add_value(column, value.clone())
            })
    }

    fn build_bytes(text: &str) -> Value {
        Value::Bytes(text.as_bytes().to_vec())
    }
}
