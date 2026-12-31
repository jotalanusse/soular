ALTER TABLE profile_settings ADD COLUMN process_directories INTEGER NOT NULL DEFAULT 1
    CHECK (process_directories IN (0, 1));
ALTER TABLE profile_settings ADD COLUMN backfill_matches INTEGER NOT NULL DEFAULT 1
    CHECK (backfill_matches IN (0, 1));
