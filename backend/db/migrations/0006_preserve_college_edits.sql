ALTER TABLE college_assignments
ADD COLUMN manual INTEGER NOT NULL DEFAULT 0 CHECK (manual IN (0, 1));

-- Older databases did not record which assignments had been changed by hand.
UPDATE college_assignments SET manual = 1
WHERE (SELECT revision FROM college_template WHERE id = 1) > 0;
