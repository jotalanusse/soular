DROP INDEX replays_by_match;
CREATE INDEX replays_by_match ON replays(match_id, profile_id, platform, updated_at DESC, id);
ALTER TABLE replays DROP COLUMN last_opened_at;

ALTER TABLE profile_settings ADD COLUMN remember_recent_replays BOOLEAN NOT NULL DEFAULT 1
    CHECK (remember_recent_replays IN (0, 1));

CREATE TABLE recent_replays (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    profile_id TEXT NOT NULL REFERENCES profiles(id),
    match_id TEXT REFERENCES matches(id) ON DELETE SET NULL,
    platform TEXT NOT NULL CHECK (platform IN ('linux', 'macos', 'windows')),
    path TEXT NOT NULL CHECK (length(path) > 0),
    last_opened_at BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    deleted_at BIGINT,
    UNIQUE (profile_id, platform, path)
);

CREATE INDEX recent_replays_by_open ON recent_replays(profile_id, platform, last_opened_at DESC, id)
    WHERE deleted_at IS NULL;
