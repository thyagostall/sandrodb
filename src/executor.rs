use crate::database::{DatabaseTransaction, Direction, Scanner};
use crate::error::{Error, Result};
use crate::evaluation::{ExprType, ExprValue, evaluate, infer_type};
use crate::planner::{build_index_bounds, plan_index};
use crate::query::{
    Assignment, CreateIndex, Delete, Expr, Insert, Scan, Select, SelectOutput, Statement, Update,
};
use crate::table::{Record, TableDef};

pub struct ResultSet<'a> {
    columns: Vec<ResultColumn>,
    rows: Box<dyn Iterator<Item = Result<Vec<ExprValue>>> + 'a>,
    status: CommandStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultColumn {
    pub name: String,
    pub expr_type: ExprType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandStatus {
    Select,
    Insert(u64),
    Update(u64),
    Delete(u64),
    CreateTable,
    CreateIndex,
    DropTable,
    Begin,
    Commit,
    Rollback,
}

struct MatchingRows<'a> {
    scanner: Scanner<'a>,
    filter: Option<Expr>,

    rows_to_skip: u64,
    rows_left: Option<u64>,
}

impl<'a> ResultSet<'a> {
    pub fn columns(&self) -> &[ResultColumn] {
        &self.columns
    }

    pub fn status(&self) -> CommandStatus {
        self.status
    }

    fn from_status(status: CommandStatus) -> ResultSet<'a> {
        ResultSet {
            columns: Vec::new(),
            rows: Box::new(std::iter::empty()),
            status,
        }
    }
}

impl Iterator for ResultSet<'_> {
    type Item = Result<Vec<ExprValue>>;

    fn next(&mut self) -> Option<Result<Vec<ExprValue>>> {
        self.rows.next()
    }
}

impl<'a> MatchingRows<'a> {
    fn new(transaction: &'a DatabaseTransaction<'a>, scan: &Scan) -> Result<MatchingRows<'a>> {
        let table_def = transaction.load_table_def(&scan.table)?;
        let plan = plan_index(scan.filter.as_ref(), &table_def);
        let (low, high) = build_index_bounds(&plan);

        Ok(MatchingRows {
            scanner: transaction.read_index_range(
                table_def,
                plan.index,
                low.as_ref(),
                high.as_ref(),
                Direction::Ascending,
            )?,
            filter: plan.filter,

            rows_to_skip: scan.offset,
            rows_left: scan.limit,
        })
    }
}

impl Iterator for MatchingRows<'_> {
    type Item = Result<Record>;

    fn next(&mut self) -> Option<Result<Record>> {
        if self.rows_left == Some(0) {
            return None;
        }

        loop {
            let row = match self.scanner.next()? {
                Ok(row) => row,
                Err(error) => return Some(Err(error)),
            };

            match is_matching_row(&row, self.filter.as_ref()) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => return Some(Err(error)),
            }

            if self.rows_to_skip > 0 {
                self.rows_to_skip -= 1;
                continue;
            }

            if let Some(rows_left) = &mut self.rows_left {
                *rows_left -= 1;
            }

            return Some(Ok(row));
        }
    }
}

impl<'a> DatabaseTransaction<'a> {
    pub fn execute(&mut self, statement: Statement) -> Result<ResultSet<'_>> {
        match statement {
            Statement::Select(select) => self.execute_select(select),

            Statement::Insert(insert) => {
                let inserted_count = self.execute_insert(&insert)?;
                Ok(ResultSet::from_status(CommandStatus::Insert(
                    inserted_count,
                )))
            }

            Statement::Update(update) => {
                let updated_count = self.execute_update(&update)?;
                Ok(ResultSet::from_status(CommandStatus::Update(updated_count)))
            }

            Statement::Delete(delete) => {
                let deleted_count = self.execute_delete(&delete)?;
                Ok(ResultSet::from_status(CommandStatus::Delete(deleted_count)))
            }

            Statement::CreateTable(table_def) => {
                self.create_table(table_def)?;
                Ok(ResultSet::from_status(CommandStatus::CreateTable))
            }

            Statement::CreateIndex(CreateIndex { table, columns }) => {
                let column_names: Vec<&str> = columns.iter().map(String::as_str).collect();

                self.create_index(&table, &column_names)?;
                Ok(ResultSet::from_status(CommandStatus::CreateIndex))
            }

            Statement::DropTable(table) => {
                self.drop_table(&table)?;
                Ok(ResultSet::from_status(CommandStatus::DropTable))
            }

            Statement::Begin | Statement::Commit | Statement::Rollback => Err(
                Error::UnsupportedSql("transaction control inside a transaction".to_string()),
            ),
        }
    }

    fn execute_select(&self, select: Select) -> Result<ResultSet<'_>> {
        let table_def = self.load_table_def(&select.scan.table)?;
        let columns = build_result_columns(&select.outputs, &table_def)?;
        let matching_rows = MatchingRows::new(self, &select.scan)?;

        let outputs = select.outputs;
        let rows = matching_rows.map(move |row| build_output_values(&row?, &outputs));

        Ok(ResultSet {
            columns,
            rows: Box::new(rows),
            status: CommandStatus::Select,
        })
    }

    fn execute_insert(&mut self, insert: &Insert) -> Result<u64> {
        let table_def = self.load_table_def(&insert.table)?;
        let column_names = match &insert.columns {
            Some(columns) => columns.iter().map(String::as_str).collect(),
            None => table_def.column_names(),
        };

        for values in &insert.rows {
            if values.len() > column_names.len() {
                return Err(Error::SqlSyntax(
                    "INSERT has more values than columns".to_string(),
                ));
            }

            let mut row = Record::new();

            for (column_name, value) in column_names.iter().zip(values) {
                row = row.add_value(column_name, evaluate(value, &Record::new())?.into_value()?);
            }

            if !self.insert(&insert.table, row)? {
                return Err(Error::DuplicateKey(insert.table.clone()));
            }
        }

        Ok(insert.rows.len() as u64)
    }

    fn execute_update(&mut self, update: &Update) -> Result<u64> {
        let table_def = self.load_table_def(&update.scan.table)?;
        reject_invalid_assignments(&update.assignments, &table_def)?;

        let rows: Vec<Record> = MatchingRows::new(self, &update.scan)?.collect::<Result<_>>()?;

        for row in &rows {
            let updated_row = build_updated_row(row, &update.assignments)?;
            self.update(&update.scan.table, updated_row)?;
        }

        Ok(rows.len() as u64)
    }

    fn execute_delete(&mut self, delete: &Delete) -> Result<u64> {
        let table_def = self.load_table_def(&delete.scan.table)?;
        let rows: Vec<Record> = MatchingRows::new(self, &delete.scan)?.collect::<Result<_>>()?;

        for row in &rows {
            let primary_key = build_primary_key(row, &table_def);
            self.delete(&delete.scan.table, &primary_key)?;
        }

        Ok(rows.len() as u64)
    }
}

fn is_matching_row(row: &Record, filter: Option<&Expr>) -> Result<bool> {
    let Some(filter) = filter else {
        return Ok(true);
    };

    match evaluate(filter, row)? {
        ExprValue::Bool(flag) => Ok(flag),
        other_value => Err(Error::TypeMismatch(format!(
            "WHERE must be bool, not {}",
            other_value.type_name()
        ))),
    }
}

fn build_result_columns(
    outputs: &[SelectOutput],
    table_def: &TableDef,
) -> Result<Vec<ResultColumn>> {
    outputs
        .iter()
        .flat_map(|output| match output {
            SelectOutput::AllColumns => table_def
                .column_names()
                .into_iter()
                .map(|column_name| {
                    (
                        column_name.to_string(),
                        Expr::Column(column_name.to_string()),
                    )
                })
                .collect(),

            SelectOutput::Expr { name, expr } => vec![(name.clone(), expr.clone())],
        })
        .map(|(name, expr)| {
            let expr_type = infer_type(&expr, table_def)?;

            Ok(ResultColumn { name, expr_type })
        })
        .collect()
}

fn build_output_values(row: &Record, outputs: &[SelectOutput]) -> Result<Vec<ExprValue>> {
    let mut values = Vec::new();

    for output in outputs {
        match output {
            SelectOutput::AllColumns => {
                for column_name in row.column_names() {
                    values.push(evaluate(&Expr::Column(column_name.clone()), row)?);
                }
            }

            SelectOutput::Expr { expr, .. } => values.push(evaluate(expr, row)?),
        }
    }

    Ok(values)
}

fn reject_invalid_assignments(assignments: &[Assignment], table_def: &TableDef) -> Result<()> {
    let column_names = table_def.column_names();
    let primary_key_column_names = table_def.primary_key_column_names();

    for (position, assignment) in assignments.iter().enumerate() {
        let column = assignment.column.as_str();

        if !column_names.contains(&column) {
            return Err(Error::UnknownColumn(column.to_string()));
        }

        if primary_key_column_names.contains(&column) {
            return Err(Error::UnsupportedSql(format!(
                "updating primary key column {column}"
            )));
        }

        if assignments[..position]
            .iter()
            .any(|earlier_assignment| earlier_assignment.column == assignment.column)
        {
            return Err(Error::DuplicateColumn(column.to_string()));
        }
    }

    Ok(())
}

fn build_updated_row(row: &Record, assignments: &[Assignment]) -> Result<Record> {
    let mut updated_row = Record::new();

    for column_name in row.column_names() {
        let assignment = assignments
            .iter()
            .find(|assignment| &assignment.column == column_name);

        let value = match assignment {
            Some(assignment) => evaluate(&assignment.expr, row)?.into_value()?,
            None => row.get(column_name).cloned().ok_or(Error::Corrupt)?,
        };

        updated_row = updated_row.add_value(column_name, value);
    }

    Ok(updated_row)
}

fn build_primary_key(row: &Record, table_def: &TableDef) -> Record {
    let mut primary_key = Record::new();

    for column_name in table_def.primary_key_column_names() {
        if let Some(value) = row.get(column_name) {
            primary_key = primary_key.add_value(column_name, value.clone());
        }
    }

    primary_key
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::database::Database;
    use crate::query::parse_statement;
    use crate::test_helpers::temp_path;

    #[test]
    fn execute_should_reject_transaction_control() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        for sql in ["BEGIN", "COMMIT", "ROLLBACK"] {
            let executed = execute_sql(&mut tx, sql);

            assert!(matches!(executed, Err(Error::UnsupportedSql(_))), "{sql}");
        }
    }

    #[test]
    fn select_should_fail_for_unknown_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "SELECT name FROM users");

        assert!(matches!(executed, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn select_should_reject_where_that_is_not_bool() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT name FROM users WHERE age");

        assert!(matches!(rows, Err(Error::TypeMismatch(_))));
    }

    #[test]
    fn select_should_reject_unknown_column() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT email FROM users");

        assert!(matches!(rows, Err(Error::UnknownColumn(column)) if column == "email"));
    }

    #[test]
    fn select_should_report_select_status() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let result_set = execute_sql(&mut tx, "SELECT name FROM users").unwrap();

        assert_eq!(result_set.status(), CommandStatus::Select);
    }

    #[test]
    fn select_should_return_all_columns() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let result_set = execute_sql(&mut tx, "SELECT * FROM users").unwrap();
        let columns = result_set.columns().to_vec();
        let rows: Vec<Vec<ExprValue>> = result_set.collect::<Result<_>>().unwrap();

        assert_eq!(
            columns,
            [
                build_result_column("name", ExprType::Bytes),
                build_result_column("age", ExprType::Int64),
            ]
        );
        assert_eq!(
            rows,
            [
                build_user_values("ana", 30),
                build_user_values("bob", 25),
                build_user_values("carl", 40),
            ]
        );
    }

    #[test]
    fn select_should_describe_output_columns() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let result_set = execute_sql(&mut tx, "SELECT name, age + 1, age > 26 FROM users").unwrap();

        assert_eq!(
            result_set.columns(),
            [
                build_result_column("name", ExprType::Bytes),
                build_result_column("age + 1", ExprType::Int64),
                build_result_column("age > 26", ExprType::Bool),
            ]
        );
    }

    #[test]
    fn select_should_evaluate_outputs() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT age + 1, age > 26 FROM users LIMIT 1").unwrap();

        assert_eq!(rows, [[ExprValue::Int64(31), ExprValue::Bool(true)]]);
    }

    #[test]
    fn select_should_filter_rows_with_where() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT name FROM users WHERE age > 26").unwrap();

        assert_eq!(rows, [[build_bytes("ana")], [build_bytes("carl")]]);
    }

    #[test]
    fn select_should_skip_offset_rows() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT name FROM users OFFSET 1").unwrap();

        assert_eq!(rows, [[build_bytes("bob")], [build_bytes("carl")]]);
    }

    #[test]
    fn select_should_stop_at_limit() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT name FROM users LIMIT 2").unwrap();

        assert_eq!(rows, [[build_bytes("ana")], [build_bytes("bob")]]);
    }

    #[test]
    fn select_should_apply_offset_after_filter() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT name FROM users WHERE age > 26 OFFSET 1").unwrap();

        assert_eq!(rows, [[build_bytes("carl")]]);
    }

    #[test]
    fn select_should_find_rows_by_index_equal() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT name FROM users WHERE age = 25").unwrap();

        assert_eq!(rows, [[build_bytes("bob")]]);
    }

    #[test]
    fn select_should_find_rows_by_index_range_in_index_order() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(
            &mut tx,
            "SELECT name FROM users WHERE age >= 25 AND age <= 40",
        )
        .unwrap();

        assert_eq!(
            rows,
            [
                [build_bytes("bob")],
                [build_bytes("ana")],
                [build_bytes("carl")]
            ]
        );
    }

    #[test]
    fn select_should_apply_leftover_filter_after_index_range() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(
            &mut tx,
            "SELECT name FROM users WHERE age >= 25 AND name <> 'bob'",
        )
        .unwrap();

        assert_eq!(rows, [[build_bytes("ana")], [build_bytes("carl")]]);
    }

    #[test]
    fn select_should_find_row_by_primary_key() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let rows = collect_rows(&mut tx, "SELECT age FROM users WHERE name = 'bob'").unwrap();

        assert_eq!(rows, [[ExprValue::Int64(25)]]);
    }

    #[test]
    fn insert_should_reject_existing_primary_key() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "INSERT INTO users VALUES ('ana', 31)");

        assert!(matches!(executed, Err(Error::DuplicateKey(table)) if table == "users"));
    }

    #[test]
    fn insert_should_reject_bool_value() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "INSERT INTO users VALUES ('dan', 1 = 1)");

        assert!(matches!(executed, Err(Error::TypeMismatch(_))));
    }

    #[test]
    fn insert_should_reject_more_values_than_columns() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "INSERT INTO users VALUES ('dan', 20, 1)");

        assert!(matches!(executed, Err(Error::SqlSyntax(_))));
    }

    #[test]
    fn insert_should_reject_missing_column() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "INSERT INTO users (name) VALUES ('dan')");

        assert!(matches!(executed, Err(Error::MissingColumn(column)) if column == "age"));
    }

    #[test]
    fn insert_should_report_inserted_count() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "INSERT INTO users VALUES ('dan', 20), ('eve', 22)");

        assert_eq!(status, CommandStatus::Insert(2));
    }

    #[test]
    fn insert_should_store_rows() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        execute_status(&mut tx, "INSERT INTO users VALUES ('dan', 20)");

        let rows = collect_rows(&mut tx, "SELECT * FROM users WHERE name = 'dan'").unwrap();
        assert_eq!(rows, [build_user_values("dan", 20)]);
    }

    #[test]
    fn insert_should_match_values_to_named_columns() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        execute_status(&mut tx, "INSERT INTO users (age, name) VALUES (20, 'dan')");

        let rows = collect_rows(&mut tx, "SELECT * FROM users WHERE name = 'dan'").unwrap();
        assert_eq!(rows, [build_user_values("dan", 20)]);
    }

    #[test]
    fn update_should_reject_primary_key_column() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "UPDATE users SET name = 'dan'");

        assert!(matches!(executed, Err(Error::UnsupportedSql(_))));
    }

    #[test]
    fn update_should_reject_unknown_column() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "UPDATE users SET email = 'a'");

        assert!(matches!(executed, Err(Error::UnknownColumn(column)) if column == "email"));
    }

    #[test]
    fn update_should_reject_repeated_column() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "UPDATE users SET age = 1, age = 2");

        assert!(matches!(executed, Err(Error::DuplicateColumn(column)) if column == "age"));
    }

    #[test]
    fn update_should_report_zero_when_nothing_matches() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "UPDATE users SET age = 1 WHERE age > 100");

        assert_eq!(status, CommandStatus::Update(0));
    }

    #[test]
    fn update_should_report_updated_count() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "UPDATE users SET age = age + 1 WHERE age > 26");

        assert_eq!(status, CommandStatus::Update(2));
    }

    #[test]
    fn update_should_change_only_matching_rows() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        execute_status(&mut tx, "UPDATE users SET age = age + 1 WHERE age > 26");

        let rows = collect_rows(&mut tx, "SELECT * FROM users").unwrap();
        assert_eq!(
            rows,
            [
                build_user_values("ana", 31),
                build_user_values("bob", 25),
                build_user_values("carl", 41),
            ]
        );
    }

    #[test]
    fn delete_should_report_zero_when_nothing_matches() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "DELETE FROM users WHERE age > 100");

        assert_eq!(status, CommandStatus::Delete(0));
    }

    #[test]
    fn delete_should_remove_only_matching_rows() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "DELETE FROM users WHERE age > 26");

        let rows = collect_rows(&mut tx, "SELECT name FROM users").unwrap();
        assert_eq!(status, CommandStatus::Delete(2));
        assert_eq!(rows, [[build_bytes("bob")]]);
    }

    #[test]
    fn delete_should_stop_at_limit() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "DELETE FROM users LIMIT 1");

        let rows = collect_rows(&mut tx, "SELECT name FROM users").unwrap();
        assert_eq!(status, CommandStatus::Delete(1));
        assert_eq!(rows, [[build_bytes("bob")], [build_bytes("carl")]]);
    }

    #[test]
    fn create_table_should_report_create_table_status() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "CREATE TABLE users (name BYTEA PRIMARY KEY)");

        assert_eq!(status, CommandStatus::CreateTable);
    }

    #[test]
    fn create_index_should_report_create_index_status() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "CREATE INDEX ON users (age)");

        assert_eq!(status, CommandStatus::CreateIndex);
    }

    #[test]
    fn drop_table_should_fail_for_unknown_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let executed = execute_sql(&mut tx, "DROP TABLE users");

        assert!(matches!(executed, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn drop_table_should_remove_table() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let status = execute_status(&mut tx, "DROP TABLE users");

        let selected = execute_sql(&mut tx, "SELECT name FROM users");

        assert_eq!(status, CommandStatus::DropTable);
        assert!(matches!(selected, Err(Error::TableNotFound(table)) if table == "users"));
    }

    fn open_database_with_users(path: &Path) -> Database {
        let db = Database::open(path).unwrap();
        let mut tx = db.begin();

        execute_status(
            &mut tx,
            "CREATE TABLE users (name BYTEA PRIMARY KEY, age BIGINT)",
        );
        execute_status(
            &mut tx,
            "INSERT INTO users VALUES ('ana', 30), ('bob', 25), ('carl', 40)",
        );

        tx.commit().unwrap();
        db
    }

    fn open_database_with_indexed_users(path: &Path) -> Database {
        let db = open_database_with_users(path);
        let mut tx = db.begin();

        execute_status(&mut tx, "CREATE INDEX ON users (age)");

        tx.commit().unwrap();
        db
    }

    fn execute_sql<'a>(tx: &'a mut DatabaseTransaction<'_>, sql: &str) -> Result<ResultSet<'a>> {
        tx.execute(parse_statement(sql)?)
    }

    fn execute_status(tx: &mut DatabaseTransaction, sql: &str) -> CommandStatus {
        execute_sql(tx, sql).unwrap().status()
    }

    fn collect_rows(tx: &mut DatabaseTransaction, sql: &str) -> Result<Vec<Vec<ExprValue>>> {
        execute_sql(tx, sql)?.collect()
    }

    fn build_result_column(name: &str, expr_type: ExprType) -> ResultColumn {
        ResultColumn {
            name: name.to_string(),
            expr_type,
        }
    }

    fn build_user_values(name: &str, age: i64) -> Vec<ExprValue> {
        vec![build_bytes(name), ExprValue::Int64(age)]
    }

    fn build_bytes(text: &str) -> ExprValue {
        ExprValue::Bytes(text.as_bytes().to_vec())
    }
}
