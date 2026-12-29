use std::fmt;
use std::mem;

use crate::database::{Database, DatabaseTransaction};
use crate::error::{Error, Result};
use crate::evaluation::ExprValue;
use crate::executor::{CommandStatus, ResultColumn, ResultSet};
use crate::query::{Statement, parse_statement};

pub struct Session<'a> {
    database: &'a Database,
    transaction: SessionTransaction<'a>,
}

enum SessionTransaction<'a> {
    Idle,
    Open(DatabaseTransaction<'a>),
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryResult {
    pub columns: Vec<ResultColumn>,
    pub rows: Vec<Vec<ExprValue>>,
    pub status: CommandStatus,
    pub warning: Option<Warning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Warning {
    TransactionAlreadyOpen,
    TransactionMissing,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Warning::TransactionAlreadyOpen => {
                write!(f, "there is already a transaction in progress")
            }

            Warning::TransactionMissing => write!(f, "there is no transaction in progress"),
        }
    }
}

impl<'a> Session<'a> {
    pub fn new(database: &'a Database) -> Session<'a> {
        Session {
            database,
            transaction: SessionTransaction::Idle,
        }
    }

    pub fn is_idle(&self) -> bool {
        matches!(self.transaction, SessionTransaction::Idle)
    }

    pub fn execute(&mut self, sql: &str) -> Result<QueryResult> {
        let result = parse_statement(sql).and_then(|statement| self.execute_statement(statement));

        if result.is_err() && matches!(self.transaction, SessionTransaction::Open(_)) {
            self.transaction = SessionTransaction::Failed;
        }

        result
    }

    fn execute_statement(&mut self, statement: Statement) -> Result<QueryResult> {
        match statement {
            Statement::Begin => self.begin(),
            Statement::Commit => self.commit(),
            Statement::Rollback => Ok(self.rollback()),
            statement => self.execute_in_transaction(statement),
        }
    }

    fn begin(&mut self) -> Result<QueryResult> {
        match self.transaction {
            SessionTransaction::Idle => {
                self.transaction = SessionTransaction::Open(self.database.begin());
                Ok(QueryResult::from_status(CommandStatus::Begin))
            }

            SessionTransaction::Open(_) => Ok(QueryResult::from_warning(
                CommandStatus::Begin,
                Warning::TransactionAlreadyOpen,
            )),

            SessionTransaction::Failed => Err(Error::TransactionAborted),
        }
    }

    fn commit(&mut self) -> Result<QueryResult> {
        match mem::replace(&mut self.transaction, SessionTransaction::Idle) {
            SessionTransaction::Idle => Ok(QueryResult::from_warning(
                CommandStatus::Commit,
                Warning::TransactionMissing,
            )),

            SessionTransaction::Open(transaction) => {
                transaction.commit()?;
                Ok(QueryResult::from_status(CommandStatus::Commit))
            }

            SessionTransaction::Failed => Ok(QueryResult::from_status(CommandStatus::Rollback)),
        }
    }

    fn rollback(&mut self) -> QueryResult {
        match mem::replace(&mut self.transaction, SessionTransaction::Idle) {
            SessionTransaction::Idle => {
                QueryResult::from_warning(CommandStatus::Rollback, Warning::TransactionMissing)
            }

            SessionTransaction::Open(transaction) => {
                transaction.abort();
                QueryResult::from_status(CommandStatus::Rollback)
            }

            SessionTransaction::Failed => QueryResult::from_status(CommandStatus::Rollback),
        }
    }

    fn execute_in_transaction(&mut self, statement: Statement) -> Result<QueryResult> {
        match &mut self.transaction {
            SessionTransaction::Idle => {
                let mut transaction = self.database.begin();
                let result = QueryResult::from_result_set(transaction.execute(statement)?)?;

                transaction.commit()?;
                Ok(result)
            }

            SessionTransaction::Open(transaction) => {
                QueryResult::from_result_set(transaction.execute(statement)?)
            }

            SessionTransaction::Failed => Err(Error::TransactionAborted),
        }
    }
}

impl QueryResult {
    fn from_status(status: CommandStatus) -> QueryResult {
        QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            status,
            warning: None,
        }
    }

    fn from_warning(status: CommandStatus, warning: Warning) -> QueryResult {
        QueryResult {
            warning: Some(warning),
            ..QueryResult::from_status(status)
        }
    }

    fn from_result_set(result_set: ResultSet) -> Result<QueryResult> {
        Ok(QueryResult {
            columns: result_set.columns().to_vec(),
            status: result_set.status(),
            rows: result_set.collect::<Result<_>>()?,
            warning: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::evaluation::ExprType;
    use crate::test_helpers::temp_path;

    #[test]
    fn execute_should_reject_syntax_error() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        let executed = session.execute("SELEC name FROM users");

        assert!(matches!(executed, Err(Error::SqlSyntax(_))));
    }

    #[test]
    fn execute_should_discard_failed_statement_without_begin() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        let executed = session.execute("INSERT INTO users VALUES ('bob', 25), ('ana', 31)");

        assert!(matches!(executed, Err(Error::DuplicateKey(_))));
        assert_eq!(read_names(&mut session), ["ana"]);
    }

    #[test]
    fn execute_should_save_statement_without_begin() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        session
            .execute("INSERT INTO users VALUES ('bob', 25)")
            .unwrap();

        assert_eq!(read_names(&mut Session::new(&db)), ["ana", "bob"]);
    }

    #[test]
    fn execute_should_return_columns_and_rows() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        let result = session.execute("SELECT age FROM users").unwrap();

        assert_eq!(
            result,
            QueryResult {
                columns: vec![ResultColumn {
                    name: "age".to_string(),
                    expr_type: ExprType::Int64,
                }],
                rows: vec![vec![ExprValue::Int64(30)]],
                status: CommandStatus::Select,
                warning: None,
            }
        );
    }

    #[test]
    fn execute_should_fail_transaction_after_statement_error() {
        assert_error_fails_transaction("INSERT INTO users VALUES ('ana', 31)");
    }

    #[test]
    fn execute_should_fail_transaction_after_syntax_error() {
        assert_error_fails_transaction("SELEC name FROM users");
    }

    #[test]
    fn execute_should_fail_transaction_after_row_error() {
        assert_error_fails_transaction("SELECT age / 0 FROM users");
    }

    #[test]
    fn execute_should_read_own_writes_in_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        execute_all(
            &mut session,
            &["BEGIN", "INSERT INTO users VALUES ('bob', 25)"],
        );

        assert_eq!(read_names(&mut session), ["ana", "bob"]);
    }

    #[test]
    fn begin_should_be_rejected_in_failed_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = open_failed_session(&db);

        let executed = session.execute("BEGIN");

        assert!(matches!(executed, Err(Error::TransactionAborted)));
    }

    #[test]
    fn begin_should_report_begin_status() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        let result = session.execute("BEGIN").unwrap();

        assert_eq!(result, QueryResult::from_status(CommandStatus::Begin));
    }

    #[test]
    fn begin_should_hide_writes_from_other_sessions() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        execute_all(
            &mut session,
            &["BEGIN", "INSERT INTO users VALUES ('bob', 25)"],
        );

        assert_eq!(read_names(&mut Session::new(&db)), ["ana"]);
    }

    #[test]
    fn begin_should_warn_and_keep_open_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        execute_all(
            &mut session,
            &["BEGIN", "INSERT INTO users VALUES ('bob', 25)"],
        );

        let result = session.execute("BEGIN").unwrap();

        assert_eq!(
            result,
            QueryResult::from_warning(CommandStatus::Begin, Warning::TransactionAlreadyOpen)
        );
        assert_eq!(read_names(&mut session), ["ana", "bob"]);
    }

    #[test]
    fn commit_should_warn_without_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        let result = session.execute("COMMIT").unwrap();

        assert_eq!(
            result,
            QueryResult::from_warning(CommandStatus::Commit, Warning::TransactionMissing)
        );
    }

    #[test]
    fn commit_should_save_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        execute_all(
            &mut session,
            &["BEGIN", "INSERT INTO users VALUES ('bob', 25)"],
        );

        let result = session.execute("COMMIT").unwrap();

        assert_eq!(result, QueryResult::from_status(CommandStatus::Commit));
        assert_eq!(read_names(&mut Session::new(&db)), ["ana", "bob"]);
    }

    #[test]
    fn commit_should_roll_back_failed_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = open_failed_session(&db);

        let result = session.execute("COMMIT").unwrap();

        assert_eq!(result, QueryResult::from_status(CommandStatus::Rollback));
        assert_eq!(read_names(&mut session), ["ana"]);
    }

    #[test]
    fn commit_should_end_transaction_after_conflict() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut ana_session = Session::new(&db);
        let mut bob_session = Session::new(&db);

        execute_all(&mut ana_session, &["BEGIN", "UPDATE users SET age = 31"]);
        execute_all(&mut bob_session, &["BEGIN", "UPDATE users SET age = 32"]);
        execute_all(&mut ana_session, &["COMMIT"]);

        let committed = bob_session.execute("COMMIT");

        assert!(matches!(committed, Err(Error::Conflict)));
        assert_eq!(read_ages(&mut bob_session), [31]);
    }

    #[test]
    fn rollback_should_warn_without_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        let result = session.execute("ROLLBACK").unwrap();

        assert_eq!(
            result,
            QueryResult::from_warning(CommandStatus::Rollback, Warning::TransactionMissing)
        );
    }

    #[test]
    fn rollback_should_discard_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        execute_all(
            &mut session,
            &["BEGIN", "INSERT INTO users VALUES ('bob', 25)"],
        );

        let result = session.execute("ROLLBACK").unwrap();

        assert_eq!(result, QueryResult::from_status(CommandStatus::Rollback));
        assert_eq!(read_names(&mut session), ["ana"]);
    }

    #[test]
    fn rollback_should_end_failed_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = open_failed_session(&db);

        let result = session.execute("ROLLBACK").unwrap();

        assert_eq!(result, QueryResult::from_status(CommandStatus::Rollback));
        assert_eq!(read_names(&mut session), ["ana"]);
    }

    #[test]
    fn drop_should_discard_open_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        execute_all(
            &mut session,
            &["BEGIN", "INSERT INTO users VALUES ('bob', 25)"],
        );

        drop(session);

        assert_eq!(read_names(&mut Session::new(&db)), ["ana"]);
    }

    #[test]
    fn is_idle_should_be_true_without_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);

        assert!(Session::new(&db).is_idle());
    }

    #[test]
    fn is_idle_should_be_false_in_open_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        execute_all(&mut session, &["BEGIN"]);

        assert!(!session.is_idle());
    }

    #[test]
    fn is_idle_should_be_false_in_failed_transaction() {
        let path = temp_path();
        let db = open_database_with_users(&path);

        assert!(!open_failed_session(&db).is_idle());
    }

    fn open_database_with_users(path: &Path) -> Database {
        let db = Database::open(path).unwrap();

        execute_all(
            &mut Session::new(&db),
            &[
                "CREATE TABLE users (name BYTEA PRIMARY KEY, age BIGINT)",
                "INSERT INTO users VALUES ('ana', 30)",
            ],
        );

        db
    }

    fn open_failed_session(db: &Database) -> Session<'_> {
        let mut session = Session::new(db);

        execute_all(
            &mut session,
            &["BEGIN", "INSERT INTO users VALUES ('bob', 25)"],
        );
        session.execute("SELECT name FROM orders").unwrap_err();

        session
    }

    fn execute_all(session: &mut Session, statements: &[&str]) {
        for sql in statements {
            session.execute(sql).unwrap();
        }
    }

    fn read_names(session: &mut Session) -> Vec<String> {
        let result = session.execute("SELECT name FROM users").unwrap();

        result
            .rows
            .into_iter()
            .map(|row| match row.as_slice() {
                [ExprValue::Bytes(name)] => String::from_utf8(name.clone()).unwrap(),
                row => panic!("expected one name, got {row:?}"),
            })
            .collect()
    }

    fn read_ages(session: &mut Session) -> Vec<i64> {
        let result = session.execute("SELECT age FROM users").unwrap();

        result
            .rows
            .into_iter()
            .map(|row| match row.as_slice() {
                [ExprValue::Int64(age)] => *age,
                row => panic!("expected one age, got {row:?}"),
            })
            .collect()
    }

    fn assert_error_fails_transaction(sql: &str) {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut session = Session::new(&db);

        execute_all(&mut session, &["BEGIN"]);
        session.execute(sql).unwrap_err();

        let executed = session.execute("SELECT name FROM users");

        assert!(matches!(executed, Err(Error::TransactionAborted)));
    }
}
