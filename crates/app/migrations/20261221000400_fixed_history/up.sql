ALTER TABLE profile_settings DROP COLUMN sample_interval_seconds;

ALTER TABLE matches RENAME COLUMN sample_interval_seconds TO previous_interval_seconds;
ALTER TABLE matches ADD COLUMN sample_interval_seconds INTEGER NOT NULL DEFAULT 10
    CHECK (sample_interval_seconds IN (1, 10, 30, 60));
UPDATE matches SET sample_interval_seconds = previous_interval_seconds;
ALTER TABLE matches DROP COLUMN previous_interval_seconds;
