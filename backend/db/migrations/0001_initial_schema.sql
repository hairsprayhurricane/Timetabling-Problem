CREATE TABLE projects (
    id INTEGER PRIMARY KEY,
    group_code TEXT NOT NULL CHECK (length(trim(group_code)) > 0),
    student_count INTEGER NOT NULL CHECK (student_count > 0),
    study_year INTEGER NOT NULL CHECK (study_year IN (1, 2)),
    week_start TEXT NOT NULL CHECK (
        length(week_start) = 10
        AND date(week_start, '+0 days') IS week_start
        AND strftime('%w', week_start) = '1'
    ),
    specialty TEXT,
    institution TEXT,
    building INTEGER NOT NULL DEFAULT 2 CHECK (building = 2)
) STRICT;

CREATE TABLE app_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    last_project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL
) STRICT;

INSERT INTO app_state (id) VALUES (1);

CREATE TABLE project_days (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    weekday INTEGER NOT NULL CHECK (weekday BETWEEN 1 AND 7),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    PRIMARY KEY (project_id, weekday)
) WITHOUT ROWID, STRICT;

CREATE TABLE project_slots (
    project_id INTEGER NOT NULL,
    weekday INTEGER NOT NULL,
    period INTEGER NOT NULL CHECK (period BETWEEN 1 AND 7),
    -- Minutes since midnight. Periods 3–7 follow the longer break.
    start_minute INTEGER GENERATED ALWAYS AS (
        510 + (period - 1) * 90 + CASE WHEN period >= 3 THEN 20 ELSE 0 END
    ) STORED,
    end_minute INTEGER GENERATED ALWAYS AS (start_minute + 80) STORED,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    PRIMARY KEY (project_id, weekday, period),
    FOREIGN KEY (project_id, weekday) REFERENCES project_days(project_id, weekday) ON DELETE CASCADE
) WITHOUT ROWID, STRICT;

CREATE TRIGGER initialize_project_slots AFTER INSERT ON projects
BEGIN
    INSERT INTO project_days (project_id, weekday, enabled) VALUES
        (NEW.id, 1, 1), (NEW.id, 2, 1), (NEW.id, 3, 1), (NEW.id, 4, 1),
        (NEW.id, 5, 1), (NEW.id, 6, 0), (NEW.id, 7, 0);

    INSERT INTO project_slots (project_id, weekday, period)
    SELECT NEW.id, day.weekday, periods.period
    FROM project_days AS day
    CROSS JOIN (SELECT 1 AS period UNION ALL SELECT 2 UNION ALL SELECT 3
                UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7) AS periods
    WHERE day.project_id = NEW.id;
END;

CREATE TABLE teachers (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    notes TEXT,
    UNIQUE (project_id, id)
) STRICT;

CREATE TABLE subjects (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL CHECK (length(trim(title)) > 0),
    avoid_consecutive INTEGER NOT NULL DEFAULT 0 CHECK (avoid_consecutive IN (0, 1)),
    UNIQUE (project_id, id),
    UNIQUE (project_id, title)
) STRICT;

CREATE TABLE rooms (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL UNIQUE CHECK (length(trim(title)) > 0),
    building INTEGER NOT NULL DEFAULT 2 CHECK (building = 2),
    capacity INTEGER CHECK (capacity >= 0),
    computer_seats INTEGER CHECK (computer_seats >= 0),
    floor INTEGER,
    notes TEXT
) STRICT;

CREATE TABLE teacher_availability (
    project_id INTEGER NOT NULL,
    teacher_id INTEGER NOT NULL,
    weekday INTEGER NOT NULL,
    period INTEGER NOT NULL,
    available INTEGER NOT NULL CHECK (available IN (0, 1)),
    PRIMARY KEY (project_id, teacher_id, weekday, period),
    FOREIGN KEY (project_id, teacher_id) REFERENCES teachers(project_id, id) ON DELETE CASCADE,
    FOREIGN KEY (project_id, weekday, period) REFERENCES project_slots(project_id, weekday, period)
        ON DELETE CASCADE
) WITHOUT ROWID, STRICT;

CREATE TABLE room_availability (
    project_id INTEGER NOT NULL,
    room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    weekday INTEGER NOT NULL,
    period INTEGER NOT NULL,
    available INTEGER NOT NULL CHECK (available IN (0, 1)),
    PRIMARY KEY (project_id, room_id, weekday, period),
    FOREIGN KEY (project_id, weekday, period) REFERENCES project_slots(project_id, weekday, period)
        ON DELETE CASCADE
) WITHOUT ROWID, STRICT;

CREATE TABLE weekly_workload (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    subject_id INTEGER NOT NULL,
    teacher_id INTEGER NOT NULL,
    lesson_type TEXT NOT NULL CHECK (lesson_type IN ('lecture', 'practice', 'lab')),
    format TEXT NOT NULL CHECK (format IN ('in_person', 'online')),
    required_pairs INTEGER NOT NULL CHECK (required_pairs > 0),
    min_computer_seats INTEGER NOT NULL DEFAULT 0 CHECK (
        min_computer_seats >= 0 AND (format = 'in_person' OR min_computer_seats = 0)
    ),
    restrict_slots INTEGER NOT NULL DEFAULT 0 CHECK (restrict_slots IN (0, 1)),
    UNIQUE (project_id, id),
    FOREIGN KEY (project_id, subject_id) REFERENCES subjects(project_id, id),
    FOREIGN KEY (project_id, teacher_id) REFERENCES teachers(project_id, id)
) STRICT;

CREATE TABLE workload_allowed_slots (
    project_id INTEGER NOT NULL,
    workload_id INTEGER NOT NULL,
    weekday INTEGER NOT NULL,
    period INTEGER NOT NULL,
    PRIMARY KEY (project_id, workload_id, weekday, period),
    FOREIGN KEY (project_id, workload_id) REFERENCES weekly_workload(project_id, id) ON DELETE CASCADE,
    FOREIGN KEY (project_id, weekday, period) REFERENCES project_slots(project_id, weekday, period)
        ON DELETE CASCADE
) WITHOUT ROWID, STRICT;

CREATE TABLE schedule_versions (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    status TEXT NOT NULL CHECK (status IN ('draft', 'ready')),
    required_pairs INTEGER NOT NULL CHECK (required_pairs > 0),
    group_code TEXT NOT NULL CHECK (length(trim(group_code)) > 0),
    week_start TEXT NOT NULL CHECK (
        length(week_start) = 10
        AND date(week_start, '+0 days') IS week_start
        AND strftime('%w', week_start) = '1'
    ),
    UNIQUE (project_id, id),
    UNIQUE (project_id, id, status)
) STRICT;

CREATE TABLE active_schedules (
    project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    version_id INTEGER NOT NULL,
    version_status TEXT GENERATED ALWAYS AS ('ready') VIRTUAL,
    FOREIGN KEY (project_id, version_id, version_status) REFERENCES schedule_versions(project_id, id, status)
) STRICT;

CREATE TABLE scheduled_lessons (
    project_id INTEGER NOT NULL,
    version_id INTEGER NOT NULL,
    weekday INTEGER NOT NULL,
    period INTEGER NOT NULL,
    workload_id INTEGER NOT NULL,
    subject_id INTEGER NOT NULL,
    teacher_id INTEGER NOT NULL,
    room_id INTEGER REFERENCES rooms(id),
    lesson_type TEXT NOT NULL CHECK (lesson_type IN ('lecture', 'practice', 'lab')),
    format TEXT NOT NULL CHECK (format IN ('in_person', 'online')),
    subject_title TEXT NOT NULL CHECK (length(trim(subject_title)) > 0),
    teacher_name TEXT NOT NULL CHECK (length(trim(teacher_name)) > 0),
    room_title TEXT,
    CHECK (
        (format = 'online' AND room_id IS NULL AND room_title IS NULL)
        OR (format = 'in_person' AND room_id IS NOT NULL AND room_title IS NOT NULL
            AND length(trim(room_title)) > 0)
    ),
    PRIMARY KEY (version_id, weekday, period),
    FOREIGN KEY (project_id, version_id) REFERENCES schedule_versions(project_id, id) ON DELETE CASCADE,
    FOREIGN KEY (project_id, weekday, period) REFERENCES project_slots(project_id, weekday, period),
    FOREIGN KEY (project_id, workload_id) REFERENCES weekly_workload(project_id, id),
    FOREIGN KEY (project_id, subject_id) REFERENCES subjects(project_id, id),
    FOREIGN KEY (project_id, teacher_id) REFERENCES teachers(project_id, id)
) WITHOUT ROWID, STRICT;

CREATE INDEX weekly_workload_by_subject ON weekly_workload(project_id, subject_id);
CREATE INDEX weekly_workload_by_teacher ON weekly_workload(project_id, teacher_id);
CREATE INDEX room_availability_by_room ON room_availability(room_id);
CREATE INDEX scheduled_lessons_by_workload ON scheduled_lessons(project_id, workload_id);
CREATE INDEX scheduled_lessons_by_subject ON scheduled_lessons(project_id, subject_id);
CREATE INDEX scheduled_lessons_by_teacher ON scheduled_lessons(project_id, teacher_id);
CREATE INDEX scheduled_lessons_by_room ON scheduled_lessons(room_id);
