use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
};

use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, Response},
    routing::get,
};
use sqlx::SqlitePool;
use tokio::{net::TcpListener, sync::oneshot};
use tower_http::services::ServeDir;

use crate::api;

pub async fn serve(
    pool: SqlitePool,
    frontend: PathBuf,
    port: u16,
    parent_stdin: bool,
) -> io::Result<()> {
    let listener = match TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).await {
        Err(error) if port != 0 && error.kind() == io::ErrorKind::AddrInUse => {
            eprintln!("Port {port} is occupied. Binding another loopback port.");
            TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).await?
        }
        result => result?,
    };
    let address = listener.local_addr()?;
    let app = Router::new()
        .nest("/api", api::router(pool))
        .route("/api", get(api::not_found))
        .fallback_service(ServeDir::new(&frontend));

    let app = if frontend.join("index.html").is_file() {
        app
    } else {
        app.route("/", get(start_page))
    };
    let app = app.layer(middleware::from_fn_with_state(
        address.to_string(),
        loopback_host,
    ));

    let parent_exit = if parent_stdin {
        let (sender, receiver) = oneshot::channel();
        std::thread::Builder::new()
            .name("launcher-stdin".into())
            .spawn(move || {
                // The launcher keeps this pipe open for the lifetime of the app.
                let _ = io::stdin().read(&mut [0]);
                let _ = sender.send(());
            })?;
        Some(receiver)
    } else {
        None
    };

    {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "READY {}", address.port())?;
        stdout.flush()?;
    }
    eprintln!("HTTP listening on http://{address}/");

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            if let Some(parent_exit) = parent_exit {
                let _ = parent_exit.await;
            } else if let Err(error) = tokio::signal::ctrl_c().await {
                eprintln!("Cannot wait for Ctrl+C: {error}");
            }
        })
        .await
}

async fn loopback_host(State(authority): State<String>, request: Request, next: Next) -> Response {
    use axum::response::IntoResponse;

    let host = request.headers().get(header::HOST).and_then(|value| value.to_str().ok());
    let default_port = authority == "127.0.0.1:80" && host == Some("127.0.0.1");
    if host != Some(authority.as_str()) && !default_port {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    }
    next.run(request).await
}

async fn start_page() -> Html<&'static str> {
    Html(
        r#"<!doctype html>
<html lang="ru">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Timetabling</title>
<h1>Timetabling</h1>
<p>Сервер запущен. Для работы через интерфейс соберите frontend/dist.</p>
<ul>
  <li><a href="/api/health">Состояние сервера и SQLite</a></li>
  <li><a href="/api/projects">Проекты</a></li>
  <li><a href="/api/rooms">Аудитории корпуса 2</a></li>
</ul>
</html>"#,
    )
}
