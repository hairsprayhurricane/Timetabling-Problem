mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use base64::Engine as _;
use common::*;
use http_body_util::BodyExt;
use import_backend::api::router;
use import_backend::repository::InMemoryRepository;
use import_backend::service::ImportService;
use std::sync::Arc;
use tower::ServiceExt;

fn app_with(service: ImportService) -> Router {
    router(Arc::new(service))
}

fn json_request(method: Method, uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn empty_request(method: Method, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, serde_json::Value) {
    let response = app.clone().oneshot(req).await.expect("ответ маршрутизатора");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("тело ответа")
        .to_bytes();
    let value: serde_json::Value = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            panic!(
                "ответ не является JSON ({}): {}",
                e,
                String::from_utf8_lossy(&bytes)
            )
        })
    };
    (status, value)
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn preview_json_body(main: &[u8], additional: &[u8]) -> serde_json::Value {
    serde_json::json!({
        "files": [
            { "name": "raspisanie_gpt.xlsx", "content_base64": b64(main) },
            { "name": "grafik_nagruzka_2026.xlsx", "content_base64": b64(additional) }
        ]
    })
}

fn multipart_body(boundary: &str, parts: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, filename, data) in parts {
        body.extend_from_slice(
            format!(
                "--{}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n",
                boundary, name, filename
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());
    body
}

fn multipart_request(body: Vec<u8>, boundary: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/import/preview")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={}", boundary),
        )
        .body(Body::from(body))
        .unwrap()
}

fn base_bytes() -> (Vec<u8>, Vec<u8>) {
    (
        main_xlsx(&base_main_sheets()),
        additional_xlsx(&base_additional_sheets()),
    )
}

#[tokio::test]
async fn health_returns_ok() {
    let app = app_with(new_service());
    let (status, body) = send(&app, empty_request(Method::GET, "/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], "import-backend");
    assert!(body["version"].is_string());
}

#[tokio::test]
async fn json_preview_status_data_confirm_flow() {
    let repo = Arc::new(InMemoryRepository::new());
    let app = app_with(service_with_repo(repo.clone()));
    let (main, add) = base_bytes();

    // Preview: 200 даже при наличии отчёта, ничего не сохраняется.
    let (status, preview) = send(
        &app,
        json_request(Method::POST, "/api/import/preview", preview_json_body(&main, &add)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ответ: {}", preview);
    assert_eq!(preview["status"], "pending_confirmation");
    assert_eq!(preview["report"]["summary"]["errors"], 0);
    assert_eq!(preview["report"]["summary"]["can_confirm"], true);
    assert!(preview["report"]["statistics"]["rows_read"]["Группы"].is_number());
    assert!(preview["files"].as_array().unwrap().len() == 2);
    assert_eq!(preview["files"][0]["name"], "raspisanie_gpt.xlsx");
    assert_eq!(preview["files"][0]["declared_role"], serde_json::Value::Null);
    let id = preview["import_id"].as_str().expect("import_id").to_string();
    assert!(uuid::Uuid::parse_str(&id).is_ok());
    assert!(repo.is_empty(), "preview не должен сохранять данные");

    // Статус и отчёт.
    let (status, state) = send(&app, empty_request(Method::GET, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["import_id"], id);
    assert_eq!(state["status"], "pending_confirmation");
    assert_eq!(state["confirmed_at"], serde_json::Value::Null);
    assert_eq!(state["report"]["summary"], preview["report"]["summary"]);
    assert_eq!(state["files"], preview["files"]);

    // Подготовленные данные доступны до подтверждения.
    let (status, data) = send(&app, empty_request(Method::GET, &format!("/api/import/{}/data", id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["status"], "pending_confirmation");
    assert_eq!(data["summary"]["groups"], 1);
    assert_eq!(data["summary"]["teachers"], 1);
    assert_eq!(data["summary"]["rooms"], 2);
    assert_eq!(data["dataset"]["groups"][0]["name"], "П-11");
    assert_eq!(data["dataset"]["assignments"][0]["subject_raw"], "Математика");
    assert!(data["dataset"]["assignments"][0]["offering_id"].is_string());

    // Подтверждение.
    let (status, confirmed) = send(
        &app,
        empty_request(Method::POST, &format!("/api/import/{}/confirm", id)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ответ: {}", confirmed);
    assert_eq!(confirmed["import_id"], id);
    assert_eq!(confirmed["status"], "confirmed");
    assert_eq!(confirmed["saved"], true);
    assert!(confirmed["confirmed_at"].is_string());
    assert_eq!(confirmed["dataset"]["groups"], 1);
    let saved = repo.snapshot().expect("импорт сохранён");
    assert_eq!(saved.import_id.to_string(), id);
    assert_eq!(saved.dataset.summary().groups, 1);
    assert_eq!(saved.dataset.summary().rooms, 2);

    // Статус после подтверждения.
    let (status, state) = send(&app, empty_request(Method::GET, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["status"], "confirmed");
    assert_eq!(state["confirmed_at"], confirmed["confirmed_at"]);

    // Повторное подтверждение -> 409 already_confirmed.
    let (status, err) = send(
        &app,
        empty_request(Method::POST, &format!("/api/import/{}/confirm", id)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["error"], "already_confirmed");
    assert_eq!(err["status"], "confirmed");
    assert_eq!(err["confirmed_at"], confirmed["confirmed_at"]);
    assert!(err["message"].as_str().unwrap().contains("уже подтверждён"));
    assert_eq!(repo.snapshot().unwrap(), saved);

    // Отмена подтверждённого импорта -> 409 cannot_cancel_confirmed.
    let (status, err) = send(&app, empty_request(Method::DELETE, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["error"], "cannot_cancel_confirmed");
    assert_eq!(err["status"], "confirmed");
    assert_eq!(repo.snapshot().unwrap(), saved);
}

#[tokio::test]
async fn multipart_with_explicit_roles_and_auto_detection() {
    let repo = Arc::new(InMemoryRepository::new());
    let app = app_with(service_with_repo(repo.clone()));
    let (main, add) = base_bytes();

    // Явные поля main/additional задают роли.
    let boundary = "----test-boundary-1";
    let body = multipart_body(
        boundary,
        &[
            ("main", "raspisanie.xlsx", &main),
            ("additional", "nagruzka.xlsx", &add),
        ],
    );
    let (status, preview) = send(&app, multipart_request(body, boundary)).await;
    assert_eq!(status, StatusCode::OK, "ответ: {}", preview);
    assert_eq!(preview["report"]["summary"]["errors"], 0);
    assert_eq!(preview["files"][0]["name"], "raspisanie.xlsx");
    assert_eq!(preview["files"][0]["declared_role"], "main");
    assert_eq!(preview["files"][1]["name"], "nagruzka.xlsx");
    assert_eq!(preview["files"][1]["declared_role"], "additional");
    assert_eq!(preview["files"][0]["size_bytes"], main.len());
    let id = preview["import_id"].as_str().unwrap().to_string();

    // Отмена удаляет временный набор.
    let (status, cancelled) = send(&app, empty_request(Method::DELETE, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["cancelled"], true);
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["import_id"], id);
    assert!(repo.is_empty());
    let (status, err) = send(&app, empty_request(Method::GET, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(err["error"], "not_found");
    let (status, _) = send(&app, empty_request(Method::GET, &format!("/api/import/{}/data", id))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &app,
        empty_request(Method::POST, &format!("/api/import/{}/confirm", id)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&app, empty_request(Method::DELETE, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Произвольные имена полей: роли определяются по содержимому файлов.
    let boundary2 = "----test-boundary-2";
    let body2 = multipart_body(
        boundary2,
        &[("file1", "a.xlsx", &main), ("file2", "b.xlsx", &add)],
    );
    let (status, preview2) = send(&app, multipart_request(body2, boundary2)).await;
    assert_eq!(status, StatusCode::OK, "ответ: {}", preview2);
    assert_eq!(preview2["report"]["summary"]["errors"], 0);
    assert_eq!(preview2["files"][0]["name"], "a.xlsx");
    assert_eq!(preview2["files"][0]["declared_role"], serde_json::Value::Null);
    // Порядок файлов в ответе сохраняется, даже если роли поменялись местами.
    let boundary3 = "----test-boundary-3";
    let body3 = multipart_body(
        boundary3,
        &[("first", "additional.xlsx", &add), ("second", "main.xlsx", &main)],
    );
    let (status, preview3) = send(&app, multipart_request(body3, boundary3)).await;
    assert_eq!(status, StatusCode::OK, "ответ: {}", preview3);
    assert_eq!(preview3["report"]["summary"]["errors"], 0);
    assert!(repo.is_empty());
}

#[tokio::test]
async fn preview_json_short_form_and_explicit_roles() {
    let app = app_with(new_service());
    let (main, add) = base_bytes();
    let body = serde_json::json!({
        "main": b64(&main),
        "additional": b64(&add)
    });
    let (status, preview) = send(&app, json_request(Method::POST, "/api/import/preview", body)).await;
    assert_eq!(status, StatusCode::OK, "ответ: {}", preview);
    assert_eq!(preview["report"]["summary"]["errors"], 0);
    assert_eq!(preview["files"][0]["declared_role"], "main");

    // Роль можно задать по-русски и через поле filename.
    let body2 = serde_json::json!({
        "files": [
            { "filename": "основной.xlsx", "role": "основной", "content_base64": b64(&main) },
            { "filename": "доп.xlsx", "role": "дополнительный", "content_base64": b64(&add) }
        ]
    });
    let (status, preview2) = send(&app, json_request(Method::POST, "/api/import/preview", body2)).await;
    assert_eq!(status, StatusCode::OK, "ответ: {}", preview2);
    assert_eq!(preview2["report"]["summary"]["errors"], 0);
}

#[tokio::test]
async fn preview_with_critical_errors_is_200_but_confirm_is_409_blocked() {
    let repo = Arc::new(InMemoryRepository::new());
    let app = app_with(service_with_repo(repo.clone()));
    let mut additional = base_additional_sheets();
    additional.retain(|(name, _)| name != "Группы");
    let main = main_xlsx(&base_main_sheets());
    let add = additional_xlsx(&additional);

    let (status, preview) = send(
        &app,
        json_request(Method::POST, "/api/import/preview", preview_json_body(&main, &add)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "предварительная проверка возвращает отчёт: {}", preview);
    assert_eq!(preview["status"], "pending_confirmation");
    assert_eq!(preview["report"]["summary"]["can_confirm"], false);
    assert!(preview["report"]["summary"]["errors"].as_u64().unwrap() >= 1);
    let errors = preview["report"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["severity"] == "error")
        .collect::<Vec<_>>();
    assert!(errors.iter().any(|i| i["code"] == "missing_sheet"
        && i["sheet"] == "Группы"
        && i["file"] == "grafik_nagruzka_2026.xlsx"
        && i["type"] == "Отсутствует обязательный лист"));
    for issue in &errors {
        // У каждой ошибки есть человекочитаемые поля.
        for field in ["code", "type", "file", "message"] {
            assert!(!issue[field].as_str().unwrap_or("").is_empty(), "поле {} пустое: {}", field, issue);
        }
    }
    let id = preview["import_id"].as_str().unwrap().to_string();

    let (status, err) = send(
        &app,
        empty_request(Method::POST, &format!("/api/import/{}/confirm", id)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["error"], "confirmation_blocked");
    assert_eq!(err["import_id"], id);
    assert_eq!(err["status"], "pending_confirmation");
    assert_eq!(err["summary"]["can_confirm"], false);
    assert!(err["summary"]["errors"].as_u64().unwrap() >= 1);
    assert!(!err["errors"].as_array().unwrap().is_empty());
    assert!(err["message"].as_str().unwrap().contains("Подтверждение невозможно"));
    assert!(err["errors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["code"] == "missing_sheet"));
    assert!(repo.is_empty(), "при блокировке ничего не сохраняется");

    // Набор остаётся в ожидании; его можно отменить.
    let (status, state) = send(&app, empty_request(Method::GET, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["status"], "pending_confirmation");
    let (status, _) = send(&app, empty_request(Method::DELETE, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(repo.is_empty());
}

#[tokio::test]
async fn invalid_requests_return_clear_4xx_errors() {
    let app = app_with(new_service());
    let (main, add) = base_bytes();

    // Некорректный UUID.
    let (status, err) = send(&app, empty_request(Method::GET, "/api/import/not-a-uuid")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "invalid_id");
    assert!(err["message"].as_str().unwrap().contains("not-a-uuid"));
    let (status, err) = send(
        &app,
        empty_request(Method::POST, "/api/import/xxx/confirm"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "invalid_id");
    let (status, err) = send(&app, empty_request(Method::DELETE, "/api/import/xxx")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "invalid_id");

    // Несуществующий импорт.
    let unknown = uuid::Uuid::new_v4();
    for (method, uri) in [
        (Method::GET, format!("/api/import/{}", unknown)),
        (Method::GET, format!("/api/import/{}/data", unknown)),
        (Method::POST, format!("/api/import/{}/confirm", unknown)),
        (Method::DELETE, format!("/api/import/{}", unknown)),
    ] {
        let (status, err) = send(&app, empty_request(method, &uri)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "uri {}", uri);
        assert_eq!(err["error"], "not_found");
    }

    // Неподдерживаемый Content-Type.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/import/preview")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("привет"))
        .unwrap();
    let (status, err) = send(&app, req).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(err["error"], "unsupported_content_type");

    // Пустой JSON.
    let (status, err) = send(
        &app,
        json_request(Method::POST, "/api/import/preview", serde_json::json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "empty_request");

    // Некорректный JSON.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/import/preview")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{ не json"))
        .unwrap();
    let (status, err) = send(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "invalid_json");

    // Неверный base64.
    let bad64 = serde_json::json!({
        "files": [{ "name": "main.xlsx", "content_base64": "!!!не-base64!!!" }]
    });
    let (status, err) = send(&app, json_request(Method::POST, "/api/import/preview", bad64)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "invalid_request");
    assert!(err["message"].as_str().unwrap().contains("base64"));

    // Неизвестная роль.
    let bad_role = serde_json::json!({
        "files": [
            { "name": "main.xlsx", "role": "непонятная", "content_base64": b64(&main) },
            { "name": "add.xlsx", "role": "additional", "content_base64": b64(&add) }
        ]
    });
    let (status, err) = send(&app, json_request(Method::POST, "/api/import/preview", bad_role)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "invalid_request");
    assert!(err["message"].as_str().unwrap().contains("непонятная"));

    // Элемент files без содержимого.
    let no_content = serde_json::json!({
        "files": [{ "name": "main.xlsx" }]
    });
    let (status, err) = send(&app, json_request(Method::POST, "/api/import/preview", no_content)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "invalid_request");

    // Пустой multipart (без файлов).
    let boundary = "----empty";
    let req = multipart_request(format!("--{}--\r\n", boundary).into_bytes(), boundary);
    let (status, err) = send(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "empty_request");

    // Повреждённый multipart.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/import/preview")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----x")
        .body(Body::from("не multipart"))
        .unwrap();
    let (status, err) = send(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(err["error"] == "invalid_multipart" || err["error"] == "empty_request");
}

#[tokio::test]
async fn save_failure_returns_500_and_keeps_pending_state() {
    let repo = Arc::new(InMemoryRepository::with_save_failure("нет места на диске"));
    let app = app_with(service_with_repo(repo.clone()));
    let (main, add) = base_bytes();

    let (status, preview) = send(
        &app,
        json_request(Method::POST, "/api/import/preview", preview_json_body(&main, &add)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = preview["import_id"].as_str().unwrap().to_string();

    let (status, err) = send(
        &app,
        empty_request(Method::POST, &format!("/api/import/{}/confirm", id)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(err["error"], "save_failed");
    assert_eq!(err["import_id"], id);
    assert_eq!(err["status"], "pending_confirmation");
    let message = err["message"].as_str().unwrap();
    assert!(message.contains("нет места на диске"), "сообщение: {}", message);
    assert!(message.contains("Основное хранилище не изменено"));
    assert!(repo.is_empty(), "частичного сохранения быть не должно");

    let (status, state) = send(&app, empty_request(Method::GET, &format!("/api/import/{}", id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["status"], "pending_confirmation");
    assert_eq!(state["confirmed_at"], serde_json::Value::Null);

    // После устранения причины подтверждение проходит.
    repo.set_save_failure(None);
    let (status, confirmed) = send(
        &app,
        empty_request(Method::POST, &format!("/api/import/{}/confirm", id)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(confirmed["saved"], true);
    assert_eq!(repo.snapshot().unwrap().import_id.to_string(), id);
}
