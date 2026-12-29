use std::process::ExitCode;

use sandrodb::database::Database;
use sandrodb::error::Result;
use sandrodb::server::serve;
use tokio::net::TcpListener;

const DATABASE_PATH: &str = "sandrodb.db";
const LISTEN_ADDRESS: &str = "127.0.0.1:5432";

#[tokio::main]
async fn main() -> ExitCode {
    match run_server().await {
        Ok(()) => ExitCode::SUCCESS,

        Err(error) => {
            eprintln!("sandrodb: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run_server() -> Result<()> {
    let database = Box::leak(Box::new(Database::open(DATABASE_PATH)?));
    let listener = TcpListener::bind(LISTEN_ADDRESS).await?;

    println!("serving {DATABASE_PATH} on {LISTEN_ADDRESS}");
    serve(listener, database).await
}
