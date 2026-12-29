use std::{collections::{HashMap, HashSet}, error::Error, fs, io, path::Path};

use axum::{Json, Router, extract::State, extract::rejection::JsonRejection, http::StatusCode, routing::get};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};

use crate::{api::{ApiError, payload}, college_solver::{Assignment, Catalog, Teacher, complete, generate}};

pub fn routes() -> Router<SqlitePool> {
    Router::new()
        .route("/college/template", get(read).put(edit))
        .route("/college/template/complete", axum::routing::post(fill))
        .route("/college/template/staffing", axum::routing::post(update_staffing))
}

pub async fn seed(pool: &SqlitePool, database: &Path) -> Result<(), Box<dyn Error + Send + Sync>> {
    let adjacent = database.with_file_name("college-input.json");
    let bundled = std::env::current_exe()?.with_file_name("college-input.json");
    let path = if adjacent.is_file() { adjacent } else { bundled };
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut data: Catalog = serde_json::from_str(&source)?;
    if !data.valid() { return Err(io::Error::other("Invalid college input references").into()); }
    let mut tx = pool.begin().await?;
    let previous: Option<(i64, String)> = sqlx::query_as("SELECT revision, source FROM college_template WHERE id = 1")
        .fetch_optional(&mut *tx).await?;
    let existing = if let Some((revision, original)) = previous {
        let old: Catalog = serde_json::from_str(&original)?;
        if old.version.max(1) >= data.version { return Ok(()); }
        let campuses_only = old.version == 2 && data.version == 3;
        if !campuses_only && !compatible(&old, &data) { return Ok(()); }
        let assignments = read_assignments(&mut tx).await?;
        if campuses_only {
            data = add_campuses(old, data);
            if !data.valid() { return Err(io::Error::other("Invalid college campus metadata").into()); }
        } else {
            for &a in &assignments {
                let index = a.lesson as usize;
                let newer = &data.lessons[index];
                if newer.online != a.room.is_none() || !newer.slots.contains(&(a.slot as usize))
                    || !newer.teachers.contains(&(a.teacher as usize)) {
                    data.lessons[index] = old.lessons[index].clone();
                }
            }
        }
        let locked = locked_assignments(&mut tx, data.lessons.len()).await?;
        Some((revision, assignments, locked))
    } else { None };
    tx.commit().await?;
    if let Some((revision, current, locked)) = existing {
        let source = serde_json::to_string(&data)?;
        let new = tokio::task::spawn_blocking(move || complete(&data, &current, &locked)).await?;
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let updated = sqlx::query("UPDATE college_template SET source = ?, revision = revision + 1 WHERE id = 1 AND revision = ?")
            .bind(source).bind(revision).execute(&mut *tx).await?.rows_affected();
        if updated == 1 {
            for assignment in new { save_assignment(&mut tx, assignment, false).await?; }
        }
        tx.commit().await?;
        return Ok(());
    }
    let assignments = tokio::task::spawn_blocking(move || generate(&data)).await?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let inserted = sqlx::query("INSERT OR IGNORE INTO college_template (id, source) VALUES (1, ?)")
        .bind(source).execute(&mut *tx).await?.rows_affected();
    if inserted != 0 {
        for assignment in assignments { save_assignment(&mut tx, assignment, false).await?; }
    }
    tx.commit().await?;
    Ok(())
}

fn add_campuses(mut saved: Catalog, imported: Catalog) -> Catalog {
    // Merge the campus data by identity even when a CSV upload changed which
    // teachers are in the saved catalog. Existing resource IDs stay stable.
    for group in &mut saved.groups {
        if let Some(source) = imported.groups.iter().find(|source| source.code == group.code) {
            group.building = source.building;
        }
    }
    for teacher in &mut saved.teachers {
        if let Some(source) = imported.teachers.iter().find(|source| source.name == teacher.name) {
            teacher.building_slots.clone_from(&source.building_slots);
        }
    }
    for mut room in imported.rooms {
        if let Some(existing) = saved.rooms.iter_mut().find(|existing| existing.name == room.name) {
            existing.building = room.building;
        } else {
            room.preferred = room.preferred.map(|preferred| preferred.and_then(|id| {
                saved.groups.iter().position(|group| group.code == imported.groups[id].code)
            }));
            saved.rooms.push(room);
        }
    }
    for warning in imported.warnings {
        if !saved.warnings.contains(&warning) { saved.warnings.push(warning); }
    }
    saved.version = imported.version;
    saved
}

fn compatible(old: &Catalog, new: &Catalog) -> bool {
    old.groups.len() == new.groups.len() && old.rooms.len() <= new.rooms.len()
        && old.lessons.len() == new.lessons.len() && old.teachers.len() <= new.teachers.len()
        && old.groups.iter().zip(&new.groups).all(|(a, b)| a.code == b.code && a.students == b.students)
        && old.rooms.iter().zip(&new.rooms).all(|(a, b)| a.name == b.name && a.capacity == b.capacity
            && a.kind == b.kind && a.slots == b.slots && a.computer_seats == b.computer_seats)
        && old.teachers.iter().zip(&new.teachers).all(|(a, b)| a.name == b.name && a.slots == b.slots)
        && old.lessons.iter().zip(&new.lessons).all(|(a, b)| a.subject == b.subject && a.source == b.source
            && a.groups == b.groups && a.kind == b.kind && a.minimum_computers == b.minimum_computers)
}

#[derive(Serialize)]
struct Template {
    revision: i64,
    catalog: Catalog,
    assignments: Vec<Assignment>,
    remaining: Vec<Remaining>,
}

#[derive(Serialize)]
struct Remaining {
    lesson: usize,
    reason: &'static str,
}

async fn load(connection: &mut SqliteConnection) -> Result<Option<(i64, Catalog)>, ApiError> {
    let value: Option<(i64, String)> = sqlx::query_as("SELECT revision, source FROM college_template WHERE id = 1")
        .fetch_optional(connection).await?;
    value.map(|(revision, source)| serde_json::from_str(&source).map(|catalog| (revision, catalog))
        .map_err(|error| {
            eprintln!("Invalid saved college template: {error}");
            ApiError(StatusCode::INTERNAL_SERVER_ERROR, "college_input", "Invalid saved college template.")
        })).transpose()
}

async fn read_assignments(connection: &mut SqliteConnection) -> Result<Vec<Assignment>, sqlx::Error> {
    sqlx::query_as("SELECT lesson, slot, teacher, room FROM college_assignments ORDER BY lesson")
        .fetch_all(connection).await
}

async fn locked_assignments(connection: &mut SqliteConnection, count: usize) -> Result<Vec<bool>, sqlx::Error> {
    let mut locked = vec![false; count];
    for lesson in sqlx::query_scalar::<_, i64>("SELECT lesson FROM college_assignments WHERE manual = 1")
        .fetch_all(connection).await? {
        locked[lesson as usize] = true;
    }
    Ok(locked)
}

async fn read(State(pool): State<SqlitePool>) -> Result<Json<Option<Template>>, ApiError> {
    let mut tx = pool.begin().await?;
    let Some((revision, catalog)) = load(&mut tx).await? else { return Ok(Json(None)); };
    let assignments = read_assignments(&mut tx).await?;
    tx.commit().await?;
    let mut placed = vec![false; catalog.lessons.len()];
    for assignment in &assignments { placed[assignment.lesson as usize] = true; }
    let remaining = placed.iter().enumerate().filter(|&(_, done)| !done)
        .map(|(lesson, _)| Remaining { lesson, reason: catalog.why_unplaced(lesson) }).collect();
    Ok(Json(Some(Template { revision, catalog, assignments, remaining })))
}

#[derive(Deserialize)]
struct Edit {
    revision: i64,
    assignment: Assignment,
    #[serde(default)]
    confirm_teacher: bool,
}

#[derive(Deserialize)]
struct CompleteRequest { revision: i64 }

#[derive(Serialize)]
struct Changes { added: usize, moved: usize }

fn missing() -> ApiError { ApiError(StatusCode::NOT_FOUND, "college_input", "No college template.") }
fn stale() -> ApiError { ApiError(StatusCode::CONFLICT, "college_stale", "The template has changed.") }

#[derive(Deserialize)]
struct StaffingRequest {
    revision: i64,
    rows: Vec<StaffingRow>,
}

#[derive(Deserialize)]
struct StaffingRow {
    lesson: usize,
    teachers: Vec<String>,
    slots: Option<Vec<usize>>,
}

fn invalid_staffing() -> ApiError {
    ApiError(StatusCode::UNPROCESSABLE_ENTITY, "college_staffing", "Invalid staffing rows.")
}

fn apply_staffing(catalog: &mut Catalog, rows: Vec<StaffingRow>) -> Result<bool, ApiError> {
    let mut changes = false;
    let mut edited = HashSet::new();
    let mut availability = HashMap::new();
    for row in rows {
        let representative = catalog.lessons.get(row.lesson).cloned().ok_or_else(invalid_staffing)?;
        let key = (representative.groups, representative.subject, representative.source);
        if !edited.insert(key.clone()) || row.teachers.len() > 20 {
            return Err(invalid_staffing());
        }
        let mut teachers = Vec::new();
        for name in row.teachers {
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            if name.is_empty() || name.len() > 240 || name.to_lowercase().contains(" или ") {
                return Err(invalid_staffing());
            }
            let normalized = name.to_lowercase();
            let id = catalog.teachers.iter().position(|teacher| teacher.name.to_lowercase() == normalized)
                .unwrap_or_else(|| {
                    let id = catalog.teachers.len();
                    catalog.teachers.push(Teacher { name, note: String::new(), slots: Vec::new(), building_slots: Default::default() });
                    id
                });
            teachers.push(id);
        }
        teachers.sort_unstable();
        teachers.dedup();
        if let Some(mut slots) = row.slots {
            if teachers.len() != 1 || slots.len() > 40 || slots.iter().any(|&slot| slot >= 40) {
                return Err(invalid_staffing());
            }
            slots.sort_unstable();
            slots.dedup();
            if availability.insert(teachers[0], slots.clone()).is_some_and(|previous| previous != slots) {
                return Err(invalid_staffing());
            }
            let teacher = &mut catalog.teachers[teachers[0]];
            if teacher.slots != slots {
                teacher.slots = slots;
                teacher.note = "Доступность обновлена через таблицу назначений.".into();
                changes = true;
            }
        }
        for lesson in catalog.lessons.iter_mut().filter(|lesson| {
            lesson.groups == key.0 && lesson.subject == key.1 && lesson.source == key.2
        }) {
            if lesson.teachers != teachers || !lesson.clarification.is_empty() {
                lesson.teachers.clone_from(&teachers);
                lesson.clarification.clear();
                lesson.teacher_source = "Таблица назначений преподавателей".into();
                changes = true;
            }
        }
    }
    Ok(changes)
}

async fn update_staffing(
    State(pool): State<SqlitePool>, body: Result<Json<StaffingRequest>, JsonRejection>,
) -> Result<Json<bool>, ApiError> {
    let input = payload(body)?;
    let mut tx = pool.begin().await?;
    let (revision, mut catalog) = load(&mut tx).await?.ok_or_else(missing)?;
    if input.revision != revision { return Err(stale()); }
    tx.commit().await?;
    if input.rows.len() > catalog.lessons.len() { return Err(invalid_staffing()); }
    if !apply_staffing(&mut catalog, input.rows)? { return Ok(Json(false)); }
    if !catalog.valid() { return Err(invalid_staffing()); }
    let source = serde_json::to_string(&catalog).map_err(|error| {
        eprintln!("Cannot encode college staffing: {error}");
        invalid_staffing()
    })?;
    let assignments = tokio::task::spawn_blocking(move || generate(&catalog)).await
        .map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "schedule_failed", "Planning failed."))?;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let updated = sqlx::query("UPDATE college_template SET source = ?, revision = revision + 1 WHERE id = 1 AND revision = ?")
        .bind(source).bind(revision).execute(&mut *tx).await?.rows_affected();
    if updated != 1 { return Err(stale()); }
    sqlx::query("DELETE FROM college_assignments").execute(&mut *tx).await?;
    for assignment in assignments { save_assignment(&mut tx, assignment, false).await?; }
    tx.commit().await?;
    Ok(Json(true))
}

async fn fill(State(pool): State<SqlitePool>, body: Result<Json<CompleteRequest>, JsonRejection>) -> Result<Json<Changes>, ApiError> {
    let input = payload(body)?;
    let mut tx = pool.begin().await?;
    let (revision, catalog) = load(&mut tx).await?.ok_or_else(missing)?;
    if input.revision != revision { return Err(stale()); }
    let current = read_assignments(&mut tx).await?;
    let locked = locked_assignments(&mut tx, catalog.lessons.len()).await?;
    tx.commit().await?;

    let (before, after) = tokio::task::spawn_blocking(move || {
        let mut before = vec![None; catalog.lessons.len()];
        for &a in &current { before[a.lesson as usize] = Some(a); }
        let after = complete(&catalog, &current, &locked);
        (before, after)
    }).await.map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "schedule_failed", "Planning failed."))?;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current_revision: i64 = sqlx::query_scalar("SELECT revision FROM college_template WHERE id = 1")
        .fetch_one(&mut *tx).await?;
    if current_revision != revision { return Err(stale()); }
    let mut changes = Changes { added: 0, moved: 0 };
    for a in after {
        match before[a.lesson as usize] {
            Some(old) if old == a => continue,
            Some(_) => changes.moved += 1,
            None => changes.added += 1,
        }
        save_assignment(&mut tx, a, false).await?;
    }
    if changes.added + changes.moved > 0 {
        sqlx::query("UPDATE college_template SET revision = revision + 1 WHERE id = 1")
            .execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(changes))
}

async fn edit(State(pool): State<SqlitePool>, body: Result<Json<Edit>, JsonRejection>) -> Result<Json<i64>, ApiError> {
    let input = payload(body)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let (revision, catalog) = load(&mut tx).await?.ok_or_else(missing)?;
    if input.revision != revision {
        return Err(stale());
    }
    let assignments = read_assignments(&mut tx).await?;
    catalog.verify_edit(&assignments, input.assignment, input.confirm_teacher)
        .map_err(|code| ApiError(StatusCode::CONFLICT, code, "The placement violates the schedule requirements."))?;
    save_assignment(&mut tx, input.assignment, true).await?;
    let revision = sqlx::query_scalar("UPDATE college_template SET revision = revision + 1 WHERE id = 1 RETURNING revision")
        .fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(revision))
}

async fn save_assignment(connection: &mut SqliteConnection, a: Assignment, manual: bool) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO college_assignments (lesson, slot, teacher, room, manual) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(lesson) DO UPDATE SET slot = excluded.slot, teacher = excluded.teacher,
                     room = excluded.room, manual = MAX(college_assignments.manual, excluded.manual)")
        .bind(a.lesson).bind(a.slot).bind(a.teacher).bind(a.room).bind(manual).execute(connection).await?;
    Ok(())
}
