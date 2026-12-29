use std::fmt::Debug;
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use futures::{Sink, SinkExt};
use pgwire::api::query::SimpleQueryHandler;
use pgwire::api::results::Response;
use pgwire::api::{ClientInfo, PgWireServerHandlers};
use pgwire::error::{PgWireError, PgWireResult};
use pgwire::messages::PgWireBackendMessage;
use pgwire::messages::response::{NoticeResponse, TransactionStatus};
use pgwire::tokio::process_socket;
use tokio::net::TcpListener;
use tokio::task;

use crate::database::Database;
use crate::session::Session;

mod translator;

use translator::{translate_error, translate_result, translate_warning};

struct Connection {
    session: Mutex<Session<'static>>,
}

struct ConnectionHandlers {
    connection: Arc<Connection>,
}

pub async fn serve(listener: TcpListener, database: &'static Database) -> ! {
    loop {
        match listener.accept().await {
            Ok((socket, _)) => {
                let handlers = ConnectionHandlers {
                    connection: Arc::new(Connection::new(database)),
                };

                tokio::spawn(process_socket(socket, None, handlers));
            }

            Err(error) => eprintln!("cannot accept connection: {error}"),
        }
    }
}

impl Connection {
    fn new(database: &'static Database) -> Connection {
        Connection {
            session: Mutex::new(Session::new(database)),
        }
    }

    fn lock_session(&self) -> MutexGuard<'_, Session<'static>> {
        self.session
            .lock()
            .expect("a thread panicked while holding the session")
    }
}

impl PgWireServerHandlers for ConnectionHandlers {
    fn simple_query_handler(&self) -> Arc<impl SimpleQueryHandler> {
        self.connection.clone()
    }
}

#[async_trait]
impl SimpleQueryHandler for Connection {
    async fn do_query<C>(&self, client: &mut C, sql: &str) -> PgWireResult<Vec<Response>>
    where
        C: ClientInfo + Sink<PgWireBackendMessage> + Unpin + Send + Sync,
        C::Error: Debug,
        PgWireError: From<<C as Sink<PgWireBackendMessage>>::Error>,
    {
        let executed = task::block_in_place(|| self.lock_session().execute(sql));

        if self.lock_session().is_idle() {
            client.set_transaction_status(TransactionStatus::Idle);
        }

        let result =
            executed.map_err(|error| PgWireError::UserError(Box::new(translate_error(&error))))?;

        if let Some(warning) = result.warning {
            let notice = NoticeResponse::from(translate_warning(warning));

            client
                .send(PgWireBackendMessage::NoticeResponse(notice))
                .await?;
        }

        Ok(vec![translate_result(&result)?])
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};

    use bytes::{Buf, BytesMut};
    use pgwire::api::Type;
    use pgwire::messages::data::DataRow;
    use pgwire::messages::simplequery::Query;
    use pgwire::messages::startup::Startup;
    use pgwire::messages::{DecodeContext, PgWireFrontendMessage};
    use tokio::runtime::Runtime;

    use super::*;
    use crate::test_helpers::temp_path;

    const SEVERITY_FIELD: u8 = b'S';
    const CODE_FIELD: u8 = b'C';
    const MESSAGE_FIELD: u8 = b'M';

    struct TestServer {
        _runtime: Runtime,
        address: SocketAddr,
    }

    struct TestClient {
        stream: TcpStream,
        received: BytesMut,
    }

    #[derive(Debug, Default)]
    struct Reply {
        columns: Vec<(String, u32)>,
        rows: Vec<Vec<String>>,
        command_tag: Option<String>,

        notice: Option<Vec<(u8, String)>>,
        error: Option<Vec<(u8, String)>>,

        transaction_status: Option<TransactionStatus>,
    }

    #[test]
    fn select_should_send_columns_without_rows() {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        client.execute("CREATE TABLE users (name BYTEA PRIMARY KEY, age BIGINT)");

        let reply = client.execute("SELECT * FROM users");

        assert_eq!(
            reply.columns,
            [
                ("name".to_string(), Type::BYTEA.oid()),
                ("age".to_string(), Type::INT8.oid()),
            ]
        );
        assert!(reply.rows.is_empty());
        assert_eq!(reply.command_tag.as_deref(), Some("SELECT 0"));
    }

    #[test]
    fn select_should_send_int64_as_decimal() {
        assert_value_sent("age", Type::INT8, "30");
    }

    #[test]
    fn select_should_send_bytes_as_hex() {
        assert_value_sent("name", Type::BYTEA, "\\x616e61");
    }

    #[test]
    fn select_should_send_bool_as_letter() {
        assert_value_sent("age > 18", Type::BOOL, "t");
    }

    #[test]
    fn select_should_send_every_row() {
        let server = start_server_with_users();
        let mut client = TestClient::connect(&server);

        client.execute("INSERT INTO users VALUES ('bob', 25)");

        let reply = client.execute("SELECT name, age FROM users");

        assert_eq!(reply.rows, [["\\x616e61", "30"], ["\\x626f62", "25"]]);
        assert_eq!(reply.command_tag.as_deref(), Some("SELECT 2"));
    }

    #[test]
    fn create_table_should_send_command_tag() {
        assert_command_tag(
            "CREATE TABLE orders (id BIGINT PRIMARY KEY)",
            "CREATE TABLE",
        );
    }

    #[test]
    fn create_index_should_send_command_tag() {
        assert_command_tag("CREATE INDEX ON users (age)", "CREATE INDEX");
    }

    #[test]
    fn drop_table_should_send_command_tag() {
        assert_command_tag("DROP TABLE users", "DROP TABLE");
    }

    #[test]
    fn insert_should_send_row_count() {
        assert_command_tag(
            "INSERT INTO users VALUES ('bob', 25), ('eve', 41)",
            "INSERT 0 2",
        );
    }

    #[test]
    fn update_should_send_row_count() {
        assert_command_tag("UPDATE users SET age = 31", "UPDATE 1");
    }

    #[test]
    fn delete_should_send_row_count() {
        assert_command_tag("DELETE FROM users", "DELETE 1");
    }

    #[test]
    fn error_should_send_code_and_message() {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        let reply = client.execute("SELECT * FROM users");

        let error = reply.error.unwrap();

        assert_eq!(extract_field(&error, SEVERITY_FIELD), "ERROR");
        assert_eq!(extract_field(&error, CODE_FIELD), "42P01");
        assert_eq!(
            extract_field(&error, MESSAGE_FIELD),
            "table users does not exist"
        );
    }

    #[test]
    fn error_should_keep_connection_open() {
        let server = start_server_with_users();
        let mut client = TestClient::connect(&server);

        client.execute("SELECT * FROM orders");

        let reply = client.execute("SELECT age FROM users");

        assert_eq!(reply.rows, [["30"]]);
    }

    #[test]
    fn begin_should_open_transaction() {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        let reply = client.execute("BEGIN");

        assert_eq!(reply.command_tag.as_deref(), Some("BEGIN"));
        assert_eq!(
            reply.transaction_status,
            Some(TransactionStatus::Transaction)
        );
    }

    #[test]
    fn begin_should_leave_other_connections_idle() {
        let server = start_server();
        let mut ana_client = TestClient::connect(&server);
        let mut bob_client = TestClient::connect(&server);

        ana_client.execute("BEGIN");

        let reply = bob_client.execute("CREATE TABLE orders (id BIGINT PRIMARY KEY)");

        assert_eq!(reply.transaction_status, Some(TransactionStatus::Idle));
    }

    #[test]
    fn begin_should_send_warning_in_open_transaction() {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        client.execute("BEGIN");

        let reply = client.execute("BEGIN");

        let notice = reply.notice.unwrap();

        assert_eq!(extract_field(&notice, SEVERITY_FIELD), "WARNING");
        assert_eq!(extract_field(&notice, CODE_FIELD), "25001");
        assert_eq!(
            extract_field(&notice, MESSAGE_FIELD),
            "there is already a transaction in progress"
        );
        assert_eq!(reply.command_tag.as_deref(), Some("BEGIN"));
    }

    #[test]
    fn failed_statement_should_fail_transaction() {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        client.execute("BEGIN");

        let reply = client.execute("SELECT * FROM users");

        assert_eq!(reply.transaction_status, Some(TransactionStatus::Error));
    }

    #[test]
    fn commit_should_send_warning_without_transaction() {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        let reply = client.execute("COMMIT");

        let notice = reply.notice.unwrap();

        assert_eq!(extract_field(&notice, CODE_FIELD), "25P01");
        assert_eq!(
            extract_field(&notice, MESSAGE_FIELD),
            "there is no transaction in progress"
        );
    }

    #[test]
    fn commit_should_end_transaction() {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        client.execute("BEGIN");

        let reply = client.execute("COMMIT");

        assert_eq!(reply.command_tag.as_deref(), Some("COMMIT"));
        assert_eq!(reply.transaction_status, Some(TransactionStatus::Idle));
    }

    #[test]
    fn commit_should_end_transaction_after_conflict() {
        let server = start_server_with_users();
        let mut ana_client = TestClient::connect(&server);
        let mut bob_client = TestClient::connect(&server);

        ana_client.execute("BEGIN");
        ana_client.execute("UPDATE users SET age = 31");
        bob_client.execute("UPDATE users SET age = 32");

        let reply = ana_client.execute("COMMIT");

        assert_eq!(extract_field(&reply.error.unwrap(), CODE_FIELD), "40001");
        assert_eq!(reply.transaction_status, Some(TransactionStatus::Idle));
    }

    #[test]
    fn rollback_should_end_failed_transaction() {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        client.execute("BEGIN");
        client.execute("SELECT * FROM users");

        let reply = client.execute("ROLLBACK");

        assert_eq!(reply.command_tag.as_deref(), Some("ROLLBACK"));
        assert_eq!(reply.transaction_status, Some(TransactionStatus::Idle));
    }

    impl TestClient {
        fn connect(server: &TestServer) -> TestClient {
            let mut client = TestClient {
                stream: TcpStream::connect(server.address).unwrap(),
                received: BytesMut::new(),
            };

            client.send(PgWireFrontendMessage::Startup(Startup::new()));
            client.read_reply();

            client
        }

        fn execute(&mut self, sql: &str) -> Reply {
            self.send(PgWireFrontendMessage::Query(Query::new(sql.to_string())));
            self.read_reply()
        }

        fn send(&mut self, message: PgWireFrontendMessage) {
            let mut encoded_message = BytesMut::new();

            message.encode(&mut encoded_message).unwrap();
            self.stream.write_all(&encoded_message).unwrap();
        }

        fn read_reply(&mut self) -> Reply {
            let mut reply = Reply::default();

            while reply.transaction_status.is_none() {
                match self.read_message() {
                    PgWireBackendMessage::RowDescription(description) => {
                        reply.columns = description
                            .fields
                            .into_iter()
                            .map(|field| (field.name, field.type_id))
                            .collect();
                    }

                    PgWireBackendMessage::DataRow(row) => reply.rows.push(decode_row(row)),

                    PgWireBackendMessage::CommandComplete(completion) => {
                        reply.command_tag = Some(completion.tag);
                    }

                    PgWireBackendMessage::NoticeResponse(notice) => {
                        reply.notice = Some(notice.fields);
                    }

                    PgWireBackendMessage::ErrorResponse(error) => {
                        reply.error = Some(error.fields);
                    }

                    PgWireBackendMessage::ReadyForQuery(ready) => {
                        reply.transaction_status = Some(ready.status);
                    }

                    _ => {}
                }
            }

            reply
        }

        fn read_message(&mut self) -> PgWireBackendMessage {
            let context = DecodeContext::default();

            loop {
                if let Some(message) =
                    PgWireBackendMessage::decode(&mut self.received, &context).unwrap()
                {
                    return message;
                }

                let mut chunk = [0; 4096];
                let chunk_size = self.stream.read(&mut chunk).unwrap();

                assert!(chunk_size > 0, "server closed the connection");
                self.received.extend_from_slice(&chunk[..chunk_size]);
            }
        }
    }

    fn start_server() -> TestServer {
        let database = Box::leak(Box::new(Database::open(temp_path()).unwrap()));

        let runtime = Runtime::new().unwrap();
        let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = listener.local_addr().unwrap();

        runtime.spawn(async move { serve(listener, database).await });

        TestServer {
            _runtime: runtime,
            address,
        }
    }

    fn start_server_with_users() -> TestServer {
        let server = start_server();
        let mut client = TestClient::connect(&server);

        client.execute("CREATE TABLE users (name BYTEA PRIMARY KEY, age BIGINT)");
        client.execute("INSERT INTO users VALUES ('ana', 30)");

        server
    }

    fn decode_row(mut row: DataRow) -> Vec<String> {
        (0..row.field_count)
            .map(|_| {
                let text_size = row.data.get_i32() as usize;
                let text = row.data.split_to(text_size);

                String::from_utf8(text.to_vec()).unwrap()
            })
            .collect()
    }

    fn extract_field(fields: &[(u8, String)], field_code: u8) -> &str {
        fields
            .iter()
            .find(|(code, _)| *code == field_code)
            .map(|(_, text)| text.as_str())
            .unwrap()
    }

    fn assert_value_sent(expr: &str, expected_type: Type, expected_text: &str) {
        let server = start_server_with_users();
        let mut client = TestClient::connect(&server);

        let reply = client.execute(&format!("SELECT {expr} AS output FROM users"));

        assert_eq!(reply.columns, [("output".to_string(), expected_type.oid())]);
        assert_eq!(reply.rows, [[expected_text]]);
    }

    fn assert_command_tag(sql: &str, expected_tag: &str) {
        let server = start_server_with_users();
        let mut client = TestClient::connect(&server);

        let reply = client.execute(sql);

        assert_eq!(reply.command_tag.as_deref(), Some(expected_tag));
    }
}
