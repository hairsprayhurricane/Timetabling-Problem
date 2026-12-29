ALTER TABLE projects ADD COLUMN planning_revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE weekly_workload ADD COLUMN archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1));
ALTER TABLE schedule_versions ADD COLUMN planning_revision INTEGER;
ALTER TABLE schedule_versions ADD COLUMN search_limited INTEGER NOT NULL DEFAULT 0 CHECK (search_limited IN (0, 1));

CREATE TABLE schedule_unplaced (
    project_id INTEGER NOT NULL,
    version_id INTEGER NOT NULL,
    workload_id INTEGER NOT NULL,
    subject_title TEXT NOT NULL,
    teacher_name TEXT NOT NULL,
    pair_count INTEGER NOT NULL CHECK (pair_count > 0),
    reason TEXT NOT NULL,
    PRIMARY KEY (version_id, workload_id),
    FOREIGN KEY (project_id, version_id) REFERENCES schedule_versions(project_id, id) ON DELETE CASCADE,
    FOREIGN KEY (project_id, workload_id) REFERENCES weekly_workload(project_id, id)
) WITHOUT ROWID, STRICT;
