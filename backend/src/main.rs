mod api;
mod college;
mod college_solver;
mod db;
mod planning;
mod schedule_api;
mod scheduler;
mod server;

use std::{env, ffi::OsString, path::PathBuf, process::ExitCode};

const USAGE: &str = "timetabling-backend init-db <database>\n\
                     timetabling-backend serve <database> <frontend-dir> <port> [--parent-stdin]";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let (database, serving) = match args.as_slice() {
        [help] if help == "--help" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        [command, database] if command == "init-db" => (database, None),
        [command, database, frontend, port, extra @ ..]
            if command == "serve" && (extra.is_empty() || extra == ["--parent-stdin"]) =>
        {
            let Some(port) = port.to_str().and_then(|value| value.parse::<u16>().ok()) else {
                eprintln!("Port must be 0..65535.");
                return ExitCode::from(2);
            };
            (
                database,
                Some((PathBuf::from(frontend), port, !extra.is_empty())),
            )
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    if database.is_empty() {
        eprintln!("Database path is required.");
        return ExitCode::from(2);
    }

    let database = PathBuf::from(database);
    let pool = match db::open(&database).await {
        Ok(pool) => pool,
        Err(error) => {
            eprintln!(
                "Cannot initialize SQLite at {}: {error}",
                database.display()
            );
            return ExitCode::FAILURE;
        }
    };

    if let Some((frontend, port, parent_stdin)) = serving {
        if let Err(error) = college::seed(&pool, &database).await {
            eprintln!("Cannot load the college template: {error}");
            return ExitCode::FAILURE;
        }
        let result = server::serve(pool.clone(), frontend, port, parent_stdin).await;
        pool.close().await;
        if let Err(error) = result {
            eprintln!("HTTP server failed: {error}");
            return ExitCode::FAILURE;
        }
        eprintln!("HTTP server stopped");
    } else {
        pool.close().await;
        println!("SQLite ready: {}", database.display());
    }

    ExitCode::SUCCESS
}
