use crate::{
    api::{ApiError, PROJECT_NOT_FOUND, payload},
    scheduler::{SLOT_COUNT, SlotMask, bit},
};
use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use std::collections::BTreeMap;

pub fn routes() -> Router<SqlitePool> {
    Router::new()
        .route("/projects/{id}/planning", get(get_planning))
        .route("/projects/{id}/teachers", post(create_teacher))
        .route("/projects/{id}/teachers/{teacher}", put(update_teacher))
        .route("/projects/{id}/workload", post(create_workload))
        .route("/projects/{id}/workload/{work}", put(update_workload).delete(remove_workload))
        .route("/projects/{id}/rooms/{room}/availability", put(update_room_availability))
}

#[derive(FromRow, Serialize)]
pub struct Teacher {
    pub id: i64,
    pub name: String,
    notes: Option<String>,
    #[sqlx(skip)]
    pub available_slots: Vec<u8>,
}

#[derive(FromRow, Serialize)]
pub struct Workload {
    pub id: i64,
    pub subject_id: i64,
    pub subject_title: String,
    pub teacher_id: i64,
    pub teacher_name: String,
    pub lesson_type: String,
    pub format: String,
    pub required_pairs: i64,
    pub min_computer_seats: i64,
    pub avoid_consecutive: bool,
    #[serde(skip)]
    restrict_slots: bool,
    #[sqlx(skip)]
    pub allowed_slots: Option<Vec<u8>>,
}

#[derive(Serialize)]
pub struct Planning {
    pub teachers: Vec<Teacher>,
    pub workload: Vec<Workload>,
    pub room_availability: BTreeMap<i64, Vec<u8>>,
}

async fn get_planning(State(pool): State<SqlitePool>, Path(id): Path<i64>) -> Result<Json<Planning>, ApiError> {
    let mut transaction = pool.begin().await?;
    require_project(&mut transaction, id).await?;
    let planning = read_planning(&mut transaction, id).await?;
    transaction.commit().await?;
    Ok(Json(planning))
}

pub async fn read_planning(connection: &mut SqliteConnection, project: i64) -> Result<Planning, ApiError> {
    let mut teachers: Vec<Teacher> = sqlx::query_as(
        "SELECT id, name, notes FROM teachers WHERE project_id = ? ORDER BY name, id",
    )
    .bind(project).fetch_all(&mut *connection).await?;
    let mut workload: Vec<Workload> = sqlx::query_as(
        "SELECT w.id, w.subject_id, s.title AS subject_title, w.teacher_id, t.name AS teacher_name,
                w.lesson_type, w.format, w.required_pairs, w.min_computer_seats,
                s.avoid_consecutive, w.restrict_slots
         FROM weekly_workload w
         JOIN subjects s ON s.project_id = w.project_id AND s.id = w.subject_id
         JOIN teachers t ON t.project_id = w.project_id AND t.id = w.teacher_id
         WHERE w.project_id = ? AND NOT w.archived ORDER BY w.id",
    )
    .bind(project).fetch_all(&mut *connection).await?;

    let mut teacher_slots = read_availability(
        connection, project,
        "SELECT teacher_id, (weekday - 1) * 7 + period - 1 FROM teacher_availability
         WHERE project_id = ? AND available ORDER BY teacher_id, weekday, period",
    ).await?;
    let mut work_slots = read_availability(
        connection, project,
        "SELECT workload_id, (weekday - 1) * 7 + period - 1 FROM workload_allowed_slots
         WHERE project_id = ? ORDER BY workload_id, weekday, period",
    ).await?;
    let room_availability = read_availability(
        connection, project,
        "SELECT room_id, (weekday - 1) * 7 + period - 1 FROM room_availability
         WHERE project_id = ? AND available ORDER BY room_id, weekday, period",
    ).await?;
    for teacher in &mut teachers {
        teacher.available_slots = teacher_slots.remove(&teacher.id).unwrap_or_default();
    }
    for work in &mut workload {
        if work.restrict_slots {
            work.allowed_slots = Some(work_slots.remove(&work.id).unwrap_or_default());
        }
    }
    Ok(Planning { teachers, workload, room_availability })
}

async fn read_availability(
    connection: &mut SqliteConnection, project: i64, select: &str,
) -> Result<BTreeMap<i64, Vec<u8>>, sqlx::Error> {
    let rows: Vec<(i64, u8)> = sqlx::query_as(select).bind(project).fetch_all(connection).await?;
    let mut availability = BTreeMap::<i64, Vec<u8>>::new();
    for (id, slot) in rows {
        availability.entry(id).or_default().push(slot);
    }
    Ok(availability)
}

pub fn mask(slots: &[u8]) -> SlotMask {
    slots.iter().fold(0, |mask, slot| mask | bit(*slot as usize))
}

fn validate_slots(slots: &[u8]) -> Result<SlotMask, ApiError> {
    if slots.len() > SLOT_COUNT || slots.iter().any(|slot| *slot as usize >= SLOT_COUNT) {
        return Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "invalid_slots", "Expected slot indexes from 0 to 48."));
    }
    Ok(mask(slots))
}

async fn replace_slots(
    connection: &mut SqliteConnection, project: i64, id: i64, slots: SlotMask,
    delete: &str, insert: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(delete).bind(project).bind(id).execute(&mut *connection).await?;
    for slot in 0..SLOT_COUNT {
        if slots & bit(slot) != 0 {
            sqlx::query(insert).bind(project).bind(id)
                .bind((slot / 7 + 1) as i64).bind((slot % 7 + 1) as i64)
                .execute(&mut *connection).await?;
        }
    }
    Ok(())
}

async fn require_project(connection: &mut SqliteConnection, id: i64) -> Result<(), ApiError> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
        .bind(id).fetch_one(connection).await?;
    if !exists {
        return Err(PROJECT_NOT_FOUND);
    }
    Ok(())
}

pub async fn mark_changed(connection: &mut SqliteConnection, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE projects SET planning_revision = planning_revision + 1 WHERE id = ?")
        .bind(id).execute(connection).await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeacherInput {
    name: String,
    notes: Option<String>,
    available_slots: Vec<u8>,
}

async fn create_teacher(
    State(pool): State<SqlitePool>, Path(project): Path<i64>,
    body: Result<Json<TeacherInput>, JsonRejection>,
) -> Result<(StatusCode, Json<i64>), ApiError> {
    Ok((StatusCode::CREATED, Json(save_teacher(&pool, project, None, payload(body)?).await?)))
}

async fn update_teacher(
    State(pool): State<SqlitePool>, Path((project, teacher)): Path<(i64, i64)>,
    body: Result<Json<TeacherInput>, JsonRejection>,
) -> Result<Json<i64>, ApiError> {
    Ok(Json(save_teacher(&pool, project, Some(teacher), payload(body)?).await?))
}

async fn save_teacher(
    pool: &SqlitePool, project: i64, teacher: Option<i64>, input: TeacherInput,
) -> Result<i64, ApiError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "invalid_teacher", "A teacher name is required."));
    }
    let slots = validate_slots(&input.available_slots)?;
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    require_project(&mut transaction, project).await?;
    let teacher = if let Some(id) = teacher {
        sqlx::query_scalar("UPDATE teachers SET name = ?, notes = ? WHERE project_id = ? AND id = ? RETURNING id")
            .bind(name).bind(&input.notes).bind(project).bind(id)
            .fetch_optional(&mut *transaction).await?
            .ok_or(ApiError(StatusCode::NOT_FOUND, "teacher_not_found", "Teacher not found."))?
    } else {
        sqlx::query_scalar("INSERT INTO teachers (project_id, name, notes) VALUES (?, ?, ?) RETURNING id")
            .bind(project).bind(name).bind(&input.notes).fetch_one(&mut *transaction).await?
    };
    replace_slots(
        &mut transaction, project, teacher, slots,
        "DELETE FROM teacher_availability WHERE project_id = ? AND teacher_id = ?",
        "INSERT INTO teacher_availability (project_id, teacher_id, weekday, period, available) VALUES (?, ?, ?, ?, 1)",
    ).await?;
    mark_changed(&mut transaction, project).await?;
    transaction.commit().await?;
    Ok(teacher)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoomAvailability {
    available_slots: Vec<u8>,
}

async fn update_room_availability(
    State(pool): State<SqlitePool>, Path((project, room)): Path<(i64, i64)>,
    body: Result<Json<RoomAvailability>, JsonRejection>,
) -> Result<Json<Vec<u8>>, ApiError> {
    let input = payload(body)?;
    let slots = validate_slots(&input.available_slots)?;
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    require_project(&mut transaction, project).await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM rooms WHERE id = ? AND building = 2)")
        .bind(room).fetch_one(&mut *transaction).await?;
    if !exists {
        return Err(ApiError(StatusCode::NOT_FOUND, "room_not_found", "Room not found."));
    }
    replace_slots(
        &mut transaction, project, room, slots,
        "DELETE FROM room_availability WHERE project_id = ? AND room_id = ?",
        "INSERT INTO room_availability (project_id, room_id, weekday, period, available) VALUES (?, ?, ?, ?, 1)",
    ).await?;
    mark_changed(&mut transaction, project).await?;
    transaction.commit().await?;
    Ok(Json(input.available_slots))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkloadInput {
    subject_title: String,
    teacher_id: i64,
    lesson_type: String,
    format: String,
    required_pairs: i64,
    min_computer_seats: i64,
    avoid_consecutive: bool,
    allowed_slots: Option<Vec<u8>>,
}

async fn create_workload(
    State(pool): State<SqlitePool>, Path(project): Path<i64>,
    body: Result<Json<WorkloadInput>, JsonRejection>,
) -> Result<(StatusCode, Json<i64>), ApiError> {
    Ok((StatusCode::CREATED, Json(save_workload(&pool, project, None, payload(body)?).await?)))
}

async fn update_workload(
    State(pool): State<SqlitePool>, Path((project, work)): Path<(i64, i64)>,
    body: Result<Json<WorkloadInput>, JsonRejection>,
) -> Result<Json<i64>, ApiError> {
    Ok(Json(save_workload(&pool, project, Some(work), payload(body)?).await?))
}

async fn save_workload(
    pool: &SqlitePool, project: i64, work: Option<i64>, input: WorkloadInput,
) -> Result<i64, ApiError> {
    let title = input.subject_title.trim();
    if title.is_empty() || input.required_pairs < 1 || input.min_computer_seats < 0
        || !matches!(input.lesson_type.as_str(), "lecture" | "practice" | "lab")
        || !matches!(input.format.as_str(), "in_person" | "online")
        || (input.format == "online" && input.min_computer_seats != 0)
    {
        return Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "invalid_workload", "Invalid subject, lesson type, format, or pair count."));
    }
    let slots = input.allowed_slots.as_deref().map(validate_slots).transpose()?;
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    require_project(&mut transaction, project).await?;
    let teacher_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM teachers WHERE project_id = ? AND id = ?)",
    ).bind(project).bind(input.teacher_id).fetch_one(&mut *transaction).await?;
    if !teacher_exists {
        return Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "invalid_teacher", "Select a teacher from this project."));
    }

    let subject: i64 = sqlx::query_scalar(
        "INSERT INTO subjects (project_id, title, avoid_consecutive) VALUES (?, ?, ?)
         ON CONFLICT(project_id, title) DO UPDATE SET avoid_consecutive = excluded.avoid_consecutive
         RETURNING id",
    ).bind(project).bind(title).bind(input.avoid_consecutive).fetch_one(&mut *transaction).await?;
    let work = if let Some(id) = work {
        sqlx::query_scalar(
            "UPDATE weekly_workload SET subject_id = ?, teacher_id = ?, lesson_type = ?, format = ?,
                required_pairs = ?, min_computer_seats = ?, restrict_slots = ?
             WHERE project_id = ? AND id = ? AND NOT archived RETURNING id",
        )
        .bind(subject).bind(input.teacher_id).bind(&input.lesson_type).bind(&input.format)
        .bind(input.required_pairs).bind(input.min_computer_seats).bind(slots.is_some())
        .bind(project).bind(id).fetch_optional(&mut *transaction).await?
        .ok_or(WORKLOAD_NOT_FOUND)?
    } else {
        sqlx::query_scalar(
            "INSERT INTO weekly_workload (project_id, subject_id, teacher_id, lesson_type, format,
                required_pairs, min_computer_seats, restrict_slots) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(project).bind(subject).bind(input.teacher_id).bind(&input.lesson_type).bind(&input.format)
        .bind(input.required_pairs).bind(input.min_computer_seats).bind(slots.is_some())
        .fetch_one(&mut *transaction).await?
    };
    replace_slots(
        &mut transaction, project, work, slots.unwrap_or(0),
        "DELETE FROM workload_allowed_slots WHERE project_id = ? AND workload_id = ?",
        "INSERT INTO workload_allowed_slots (project_id, workload_id, weekday, period) VALUES (?, ?, ?, ?)",
    ).await?;
    mark_changed(&mut transaction, project).await?;
    transaction.commit().await?;
    Ok(work)
}

const WORKLOAD_NOT_FOUND: ApiError = ApiError(StatusCode::NOT_FOUND, "workload_not_found", "Workload not found.");

async fn remove_workload(
    State(pool): State<SqlitePool>, Path((project, id)): Path<(i64, i64)>,
) -> Result<Json<i64>, ApiError> {
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let changed = sqlx::query("UPDATE weekly_workload SET archived = 1 WHERE project_id = ? AND id = ? AND NOT archived")
        .bind(project).bind(id).execute(&mut *transaction).await?.rows_affected();
    if changed == 0 {
        return Err(WORKLOAD_NOT_FOUND);
    }
    mark_changed(&mut transaction, project).await?;
    transaction.commit().await?;
    Ok(Json(id))
}
