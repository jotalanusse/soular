ALTER TABLE profile_settings ADD COLUMN discover_replays INTEGER NOT NULL DEFAULT 1 CHECK (discover_replays IN (0, 1));
ALTER TABLE profile_settings ADD COLUMN imports_paused INTEGER NOT NULL DEFAULT 0 CHECK (imports_paused IN (0, 1));

CREATE TABLE watched_directories (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    profile_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    platform TEXT NOT NULL CHECK (platform IN ('linux', 'macos', 'windows')),
    path TEXT,
    path_key BLOB NOT NULL CHECK (length(path_key) = 32),
    automatic INTEGER NOT NULL CHECK (automatic IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    CHECK ((deleted_at IS NULL AND path IS NOT NULL AND length(path) > 0)
        OR (deleted_at IS NOT NULL AND path IS NULL)),
    UNIQUE (profile_id, platform, path_key)
) STRICT;

CREATE TABLE watched_files (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    directory_id TEXT NOT NULL REFERENCES watched_directories(id) ON DELETE CASCADE,
    path_key BLOB NOT NULL CHECK (length(path_key) = 32),
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    modified_ns INTEGER NOT NULL,
    match_id TEXT REFERENCES matches(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    UNIQUE (directory_id, path_key)
) STRICT;

CREATE INDEX watched_files_by_match ON watched_files(match_id) WHERE match_id IS NOT NULL;
