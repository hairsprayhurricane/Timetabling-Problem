use crate::{
    api::{ApiError, PROJECT_NOT_FOUND, read_slots},
    planning::{mask, read_planning},
    scheduler::{self, ALL_SLOTS, Problem, bit, slot_index},
};
use axum::{Json, Router, extract::{Path, State}, http::StatusCode, routing::get};
use serde::Serialize;
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use std::collections::BTreeMap;

pub fn routes() -> Router<SqlitePool> {
    Router::new().route("/projects/{id}/schedule", get(get_schedule).post(generate))
}

#[derive(Serialize)]
struct Versions {
    latest: Option<Schedule>,
    previous_complete: Option<Schedule>,
}

#[derive(Serialize)]
struct Schedule {
    #[serde(flatten)]
    version: Version,
    placed_pairs: usize,
    unplaced_pairs: i64,
    lessons: Vec<Lesson>,
    unplaced: Vec<Shortage>,
}

#[derive(FromRow, Serialize)]
struct Version {
    id: i64,
    status: String,
    created_at: String,
    required_pairs: i64,
    search_limited: bool,
    stale: bool,
}

#[derive(FromRow, Serialize)]
struct Lesson {
    weekday: i64,
    period: i64,
    subject_title: String,
    teacher_id: i64,
    teacher_name: String,
    lesson_type: String,
    format: String,
    room_title: Option<String>,
}

#[derive(FromRow, Serialize)]
struct Shortage {
    workload_id: i64,
    subject_title: String,
    teacher_name: String,
    pair_count: i64,
    reason: String,
}

#[derive(FromRow)]
struct Project {
    group_code: String,
    student_count: i64,
    week_start: String,
    planning_revision: i64,
}

async fn get_schedule(State(pool): State<SqlitePool>, Path(id): Path<i64>) -> Result<Json<Versions>, ApiError> {
    let mut transaction = pool.begin().await?;
    let project = read_project(&mut transaction, id).await?;
    let versions = read_versions(&mut transaction, id, project.planning_revision).await?;
    transaction.commit().await?;
    Ok(Json(versions))
}

async fn read_project(connection: &mut SqliteConnection, id: i64) -> Result<Project, ApiError> {
    sqlx::query_as("SELECT group_code, student_count, week_start, planning_revision FROM projects WHERE id = ?")
        .bind(id).fetch_optional(connection).await?.ok_or(PROJECT_NOT_FOUND)
}

async fn read_versions(connection: &mut SqliteConnection, id: i64, revision: i64) -> Result<Versions, ApiError> {
    let row: (Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT (SELECT MAX(id) FROM schedule_versions WHERE project_id = ?),
                (SELECT version_id FROM active_schedules WHERE project_id = ?)",
    ).bind(id).bind(id).fetch_one(&mut *connection).await?;
    let latest = if let Some(version) = row.0 {
        Some(read_schedule(connection, id, version, revision).await?)
    } else {
        None
    };
    let previous_complete = match row.1 {
        Some(version) if Some(version) != row.0 => Some(read_schedule(connection, id, version, revision).await?),
        _ => None,
    };
    Ok(Versions { latest, previous_complete })
}

async fn read_schedule(
    connection: &mut SqliteConnection, project: i64, id: i64, revision: i64,
) -> Result<Schedule, ApiError> {
    let version: Version = sqlx::query_as(
        "SELECT id, status, created_at, required_pairs, search_limited, planning_revision IS NOT ? AS stale
         FROM schedule_versions WHERE project_id = ? AND id = ?",
    ).bind(revision).bind(project).bind(id).fetch_one(&mut *connection).await?;
    let lessons: Vec<Lesson> = sqlx::query_as(
        "SELECT weekday, period, subject_title, teacher_id, teacher_name, lesson_type, format, room_title
         FROM scheduled_lessons WHERE project_id = ? AND version_id = ? ORDER BY weekday, period",
    ).bind(project).bind(id).fetch_all(&mut *connection).await?;
    let unplaced = sqlx::query_as(
        "SELECT workload_id, subject_title, teacher_name, pair_count, reason
         FROM schedule_unplaced WHERE project_id = ? AND version_id = ? ORDER BY workload_id",
    ).bind(project).bind(id).fetch_all(connection).await?;
    Ok(Schedule {
        placed_pairs: lessons.len(),
        unplaced_pairs: version.required_pairs - lessons.len() as i64,
        version, lessons, unplaced,
    })
}

#[derive(FromRow)]
struct RoomRecord {
    id: i64,
    title: String,
    capacity: Option<i64>,
    computer_seats: Option<i64>,
}

async fn generate(
    State(pool): State<SqlitePool>, Path(id): Path<i64>,
) -> Result<(StatusCode, Json<Versions>), ApiError> {
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let project = read_project(&mut transaction, id).await?;
    let planning = read_planning(&mut transaction, id).await?;
    if planning.workload.is_empty() {
        return Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "empty_workload", "Add workload before generating a schedule."));
    }
    let required = planning.workload.iter().try_fold(0i64, |total, work| total.checked_add(work.required_pairs))
        .ok_or(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "invalid_workload", "The total pair count is too large."))?;
    let slots = read_slots(&mut transaction, id).await?;
    let enabled = slots.iter().filter(|slot| slot.enabled)
        .fold(0, |mask, slot| mask | bit(slot_index(slot.weekday, slot.period)));
    let rooms: Vec<RoomRecord> = sqlx::query_as(
        "SELECT id, title, capacity, computer_seats FROM rooms WHERE building = 2 ORDER BY id",
    ).fetch_all(&mut *transaction).await?;
    let teacher_slots: BTreeMap<_, _> = planning.teachers.iter()
        .map(|teacher| (teacher.id, mask(&teacher.available_slots))).collect();
    let problem = Problem {
        students: project.student_count,
        enabled,
        rooms: rooms.iter().map(|room| scheduler::Room {
            id: room.id, capacity: room.capacity, computer_seats: room.computer_seats,
            available: planning.room_availability.get(&room.id).map_or(0, |slots| mask(slots)),
        }).collect(),
        workload: planning.workload.iter().map(|work| scheduler::Workload {
            subject_id: work.subject_id,
            teacher_id: work.teacher_id,
            pairs: work.required_pairs as usize,
            in_person: work.format == "in_person",
            computers: work.min_computer_seats,
            teacher_available: teacher_slots.get(&work.teacher_id).copied().unwrap_or(0),
            allowed: work.allowed_slots.as_deref().map_or(ALL_SLOTS, mask),
            avoid_consecutive: work.avoid_consecutive,
        }).collect(),
    };
    let result = tokio::task::spawn_blocking(move || scheduler::solve(&problem)).await.map_err(|error| {
        eprintln!("Schedule generation failed: {error}");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "schedule_failed", "Schedule generation failed.")
    })?;
    let ready = result.unplaced.is_empty();
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO schedule_versions (project_id, status, required_pairs, group_code, week_start, planning_revision, search_limited)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    ).bind(id).bind(if ready { "ready" } else { "draft" }).bind(required).bind(&project.group_code)
        .bind(&project.week_start).bind(project.planning_revision).bind(result.search_limited)
        .fetch_one(&mut *transaction).await?;

    let room_titles: BTreeMap<_, _> = rooms.iter().map(|room| (room.id, room.title.as_str())).collect();
    for (slot, lesson) in result.lessons.into_iter().enumerate() {
        if let Some(lesson) = lesson {
            let work = &planning.workload[lesson.workload];
            let room_title = lesson.room_id.map(|room| room_titles[&room]);
            sqlx::query(
                "INSERT INTO scheduled_lessons (project_id, version_id, weekday, period, workload_id, subject_id, teacher_id,
                     room_id, lesson_type, format, subject_title, teacher_name, room_title)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            ).bind(id).bind(version).bind((slot / scheduler::PERIODS + 1) as i64)
                .bind((slot % scheduler::PERIODS + 1) as i64).bind(work.id).bind(work.subject_id)
                .bind(work.teacher_id).bind(lesson.room_id).bind(&work.lesson_type).bind(&work.format)
                .bind(&work.subject_title).bind(&work.teacher_name).bind(room_title)
                .execute(&mut *transaction).await?;
        }
    }
    for missing in result.unplaced {
        let work = &planning.workload[missing.workload];
        sqlx::query(
            "INSERT INTO schedule_unplaced (project_id, version_id, workload_id, subject_title, teacher_name, pair_count, reason)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        ).bind(id).bind(version).bind(work.id).bind(&work.subject_title).bind(&work.teacher_name)
            .bind(missing.count as i64).bind(missing.reason.code()).execute(&mut *transaction).await?;
    }
    if ready {
        sqlx::query(
            "INSERT INTO active_schedules (project_id, version_id) VALUES (?, ?)
             ON CONFLICT(project_id) DO UPDATE SET version_id = excluded.version_id",
        ).bind(id).bind(version).execute(&mut *transaction).await?;
    }
    let versions = read_versions(&mut transaction, id, project.planning_revision).await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(versions)))
}
