ALTER TABLE application_settings ADD COLUMN mute_update_dialog INTEGER NOT NULL DEFAULT 0
    CHECK (mute_update_dialog IN (0, 1));
ALTER TABLE application_settings ADD COLUMN skipped_update_version TEXT;
