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

INSERT INTO watched_files(id, directory_id, path_key, size_bytes, modified_ns, match_id, created_at, updated_at, deleted_at)
SELECT id, directory_id, path_key, size_bytes, modified_ns, match_id, created_at, updated_at, deleted_at
FROM replays WHERE directory_id IS NOT NULL;
DROP TABLE replays;
