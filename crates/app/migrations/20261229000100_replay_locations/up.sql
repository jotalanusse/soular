ALTER TABLE replays ADD COLUMN last_opened_at INTEGER;

UPDATE replays AS file
SET last_opened_at = recent.last_opened_at
FROM recent_replays AS recent
WHERE file.profile_id = recent.profile_id AND file.platform = recent.platform
    AND file.match_id = recent.match_id AND file.path = recent.path
    AND file.sha256 IS NOT NULL AND file.deleted_at IS NULL AND recent.deleted_at IS NULL;

DROP INDEX replays_by_match;
CREATE INDEX replays_by_match ON replays(match_id, profile_id, platform, last_opened_at DESC, updated_at DESC, id);

DROP TABLE recent_replays;
ALTER TABLE profile_settings DROP COLUMN remember_recent_replays;
