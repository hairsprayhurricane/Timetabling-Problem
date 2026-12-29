use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, put},
};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

pub fn router(pool: SqlitePool) -> Router {
    Router::new()
        .merge(crate::planning::routes())
        .merge(crate::college::routes())
        .merge(crate::schedule_api::routes())
        .route("/health", get(health))
        .route("/rooms", get(rooms))
        .route("/rooms/{id}", put(update_room))
        .route("/projects", get(projects).post(create_project))
        .route("/projects/current", get(current_project))
        .route("/projects/{id}/select", put(select_project))
        .route("/projects/{id}/slots", get(project_slots).put(update_project_slots))
        .fallback(not_found)
        .with_state(pool)
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    schema_version: i64,
}

async fn health(State(pool): State<SqlitePool>) -> Result<Json<Health>, ApiError> {
    let schema_version = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .map_err(|error| {
            eprintln!("SQLite health check failed: {error}");
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "db_unavailable",
                "SQLite is unavailable.",
            )
        })?;
    Ok(Json(Health {
        status: "ok",
        schema_version,
    }))
}

#[derive(FromRow, Serialize)]
struct Room {
    id: i64,
    title: String,
    building: i64,
    capacity: Option<i64>,
    computer_seats: Option<i64>,
    floor: Option<i64>,
    notes: Option<String>,
}

async fn rooms(State(pool): State<SqlitePool>) -> Result<Json<Vec<Room>>, ApiError> {
    let rooms = sqlx::query_as(
        "SELECT id, title, building, capacity, computer_seats, floor, notes FROM rooms ORDER BY id",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rooms))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoomSettings {
    capacity: Option<i64>,
    computer_seats: Option<i64>,
    floor: Option<i64>,
    notes: Option<String>,
}

async fn update_room(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    body: Result<Json<RoomSettings>, JsonRejection>,
) -> Result<Json<Room>, ApiError> {
    let input = payload(body)?;
    if input.capacity.is_some_and(|value| value < 0)
        || input.computer_seats.is_some_and(|value| value < 0)
    {
        return Err(ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_room",
            "Capacity and computer seats must be non-negative.",
        ));
    }

    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let room = sqlx::query_as(
        "UPDATE rooms SET capacity = ?, computer_seats = ?, floor = ?, notes = ?
         WHERE id = ?
         RETURNING id, title, building, capacity, computer_seats, floor, notes",
    )
    .bind(input.capacity)
    .bind(input.computer_seats)
    .bind(input.floor)
    .bind(input.notes)
    .bind(id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(ApiError(StatusCode::NOT_FOUND, "room_not_found", "Room not found."))?;
    sqlx::query("UPDATE projects SET planning_revision = planning_revision + 1")
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(Json(room))
}

#[derive(FromRow, Serialize)]
struct Project {
    id: i64,
    group_code: String,
    student_count: i64,
    study_year: i64,
    week_start: String,
    specialty: Option<String>,
    institution: Option<String>,
    building: i64,
}

async fn projects(State(pool): State<SqlitePool>) -> Result<Json<Vec<Project>>, ApiError> {
    let projects = sqlx::query_as(
        "SELECT id, group_code, student_count, study_year, week_start, specialty, institution, building
         FROM projects ORDER BY id DESC",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(projects))
}

async fn current_project(State(pool): State<SqlitePool>) -> Result<Json<Option<Project>>, ApiError> {
    let project = sqlx::query_as(
        "SELECT id, group_code, student_count, study_year, week_start, specialty, institution, building
         FROM projects WHERE id = (SELECT last_project_id FROM app_state WHERE id = 1)",
    )
    .fetch_optional(&pool)
    .await?;
    Ok(Json(project))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewProject {
    group_code: String,
    student_count: i64,
    study_year: i64,
    week_start: String,
    specialty: Option<String>,
    institution: Option<String>,
}

async fn create_project(
    State(pool): State<SqlitePool>,
    body: Result<Json<NewProject>, JsonRejection>,
) -> Result<(StatusCode, Json<Project>), ApiError> {
    let Json(input) = body.map_err(|error| {
        ApiError(
            error.status(),
            "invalid_json",
            "Expected a project JSON object.",
        )
    })?;
    let group_code = input.group_code.trim();
    if group_code.is_empty() || input.student_count < 1 || !(1..=2).contains(&input.study_year) {
        return Err(ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_project",
            "A group code, positive student count and study year 1 or 2 are required.",
        ));
    }

    let mut transaction = pool.begin().await?;
    let project: Project = sqlx::query_as(
        "INSERT INTO projects (group_code, student_count, study_year, week_start, specialty, institution)
         VALUES (?, ?, ?, ?, ?, ?)
         RETURNING id, group_code, student_count, study_year, week_start, specialty, institution, building",
    )
    .bind(group_code)
    .bind(input.student_count)
    .bind(input.study_year)
    .bind(input.week_start)
    .bind(input.specialty)
    .bind(input.institution)
    .fetch_one(&mut *transaction)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("275") => ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_week",
            "The week must start on a Monday in YYYY-MM-DD format.",
        ),
        _ => error.into(),
    })?;

    save_selection(&mut transaction, project.id).await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(project)))
}

pub(crate) const PROJECT_NOT_FOUND: ApiError =
    ApiError(StatusCode::NOT_FOUND, "project_not_found", "Project not found.");

async fn select_project(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Project>, ApiError> {
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let project = sqlx::query_as(
        "SELECT id, group_code, student_count, study_year, week_start, specialty, institution, building
         FROM projects WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(PROJECT_NOT_FOUND)?;

    save_selection(&mut transaction, id).await?;
    transaction.commit().await?;
    Ok(Json(project))
}

async fn save_selection(connection: &mut sqlx::SqliteConnection, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO app_state (id, last_project_id) VALUES (1, ?)
         ON CONFLICT(id) DO UPDATE SET last_project_id = excluded.last_project_id",
    )
    .bind(id)
    .execute(connection)
    .await?;
    Ok(())
}

#[derive(FromRow, Serialize)]
pub(crate) struct Slot {
    pub weekday: i64,
    pub period: i64,
    start_minute: i64,
    end_minute: i64,
    day_enabled: bool,
    slot_enabled: bool,
    pub enabled: bool,
}

async fn project_slots(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Slot>>, ApiError> {
    let mut connection = pool.acquire().await?;
    Ok(Json(read_slots(&mut connection, id).await?))
}

pub(crate) async fn read_slots(connection: &mut sqlx::SqliteConnection, id: i64) -> Result<Vec<Slot>, ApiError> {
    let slots: Vec<Slot> = sqlx::query_as(
        "SELECT s.weekday, s.period, s.start_minute, s.end_minute,
                d.enabled AS day_enabled, s.enabled AS slot_enabled,
                (d.enabled AND s.enabled) AS enabled
         FROM project_slots AS s
         JOIN project_days AS d ON d.project_id = s.project_id AND d.weekday = s.weekday
         WHERE s.project_id = ?
         ORDER BY s.weekday, s.period",
    )
    .bind(id)
    .fetch_all(connection)
    .await?;
    if slots.is_empty() {
        return Err(PROJECT_NOT_FOUND);
    }
    Ok(slots)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WeekSettings {
    days: [bool; 7],
    slots: [[bool; 7]; 7],
}

async fn update_project_slots(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    body: Result<Json<WeekSettings>, JsonRejection>,
) -> Result<Json<Vec<Slot>>, ApiError> {
    let input = payload(body)?;
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let previous = read_slots(&mut transaction, id).await?;
    for (index, enabled) in input.days.into_iter().enumerate() {
        let weekday = index as i64 + 1;
        sqlx::query("UPDATE project_days SET enabled = ? WHERE project_id = ? AND weekday = ? AND enabled <> ?")
            .bind(enabled)
            .bind(id)
            .bind(weekday)
            .bind(enabled)
            .execute(&mut *transaction)
            .await?;
    }
    for slot in previous {
        let enabled = input.slots[slot.weekday as usize - 1][slot.period as usize - 1];
        if enabled != slot.slot_enabled {
            sqlx::query("UPDATE project_slots SET enabled = ? WHERE project_id = ? AND weekday = ? AND period = ?")
                .bind(enabled)
                .bind(id)
                .bind(slot.weekday)
                .bind(slot.period)
                .execute(&mut *transaction)
                .await?;
        }
    }

    let active_conflict: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM active_schedules a
            JOIN scheduled_lessons l ON l.project_id = a.project_id AND l.version_id = a.version_id
            JOIN project_slots s ON s.project_id = l.project_id AND s.weekday = l.weekday AND s.period = l.period
            JOIN project_days d ON d.project_id = s.project_id AND d.weekday = s.weekday
            WHERE a.project_id = ? AND (NOT d.enabled OR NOT s.enabled)
        )",
    )
    .bind(id)
    .fetch_one(&mut *transaction)
    .await?;
    if active_conflict {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "slot_in_use",
            "A lesson in the active schedule occupies a disabled slot.",
        ));
    }

    let slots = read_slots(&mut transaction, id).await?;
    crate::planning::mark_changed(&mut transaction, id).await?;
    transaction.commit().await?;
    Ok(Json(slots))
}

pub(crate) fn payload<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    body.map(|Json(input)| input).map_err(|error| {
        ApiError(error.status(), "invalid_json", "The JSON body has an invalid shape.")
    })
}

pub async fn not_found() -> impl IntoResponse {
    ApiError(StatusCode::NOT_FOUND, "not_found", "API route not found.")
}

#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
    message: &'static str,
}

pub(crate) struct ApiError(pub StatusCode, pub &'static str, pub &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(ErrorBody {
                error: self.1,
                message: self.2,
            }),
        )
            .into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        eprintln!("SQLite request failed: {error}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "db_error",
            "SQLite request failed.",
        )
    }
}
