//! Точка входа HTTP-сервиса импорта.
//!
//! Запуск: `cargo run --release` (адрес по умолчанию `127.0.0.1:3000`,
//! переопределяется переменной окружения `IMPORT_BIND`).

use import_backend::api;
use import_backend::repository::InMemoryRepository;
use import_backend::service::ImportService;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = std::env::var("IMPORT_BIND").unwrap_or_else(|_| "127.0.0.1:3000".to_string());
    let repository = Arc::new(InMemoryRepository::new());
    let service = Arc::new(ImportService::new(repository));
    let app = api::router(service);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!(
        "import-backend слушает http://{}",
        listener.local_addr()?
    );
    println!("GET  /health");
    println!("POST /api/import/preview");
    println!("GET  /api/import/{{id}}");
    println!("GET  /api/import/{{id}}/data");
    println!("POST /api/import/{{id}}/confirm");
    println!("DELETE /api/import/{{id}}");
    axum::serve(listener, app).await?;
    Ok(())
}
