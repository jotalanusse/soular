CREATE TABLE replays (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    profile_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    platform TEXT NOT NULL CHECK (platform IN ('linux', 'macos', 'windows')),
    directory_id TEXT REFERENCES watched_directories(id) ON DELETE CASCADE,
    path TEXT,
    path_key BLOB NOT NULL CHECK (length(path_key) = 32),
    sha256 BLOB CHECK (sha256 IS NULL OR length(sha256) = 32),
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    modified_ns INTEGER NOT NULL,
    match_id TEXT REFERENCES matches(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    UNIQUE (profile_id, platform, path_key)
) STRICT;

INSERT INTO replays(id, profile_id, platform, directory_id, path_key, size_bytes, modified_ns, match_id, created_at, updated_at, deleted_at)
SELECT f.id, d.profile_id, d.platform, f.directory_id, f.path_key, f.size_bytes, f.modified_ns, f.match_id, f.created_at, f.updated_at, f.deleted_at
FROM watched_files f JOIN watched_directories d ON d.id = f.directory_id
WHERE d.deleted_at IS NULL
ORDER BY f.updated_at DESC, f.id
ON CONFLICT(profile_id, platform, path_key) DO NOTHING;

DROP TABLE watched_files;
CREATE INDEX replays_by_match ON replays(match_id, profile_id, platform);
CREATE INDEX replays_by_directory ON replays(directory_id, path_key);
CREATE INDEX replays_by_digest ON replays(profile_id, sha256) WHERE match_id IS NOT NULL;
CREATE INDEX replays_by_date ON replays(profile_id, platform, updated_at DESC, id) WHERE deleted_at IS NULL;
