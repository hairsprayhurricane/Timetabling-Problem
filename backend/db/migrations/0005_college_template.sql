CREATE TABLE college_template (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    source TEXT NOT NULL CHECK (json_valid(source)),
    revision INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE college_assignments (
    lesson INTEGER PRIMARY KEY CHECK (lesson >= 0),
    slot INTEGER NOT NULL CHECK (slot BETWEEN 0 AND 39),
    teacher INTEGER NOT NULL CHECK (teacher >= 0),
    room INTEGER CHECK (room >= 0)
) STRICT;
