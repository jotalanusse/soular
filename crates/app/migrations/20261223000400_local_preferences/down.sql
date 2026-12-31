ALTER TABLE profile_settings RENAME TO local_preferences;

CREATE TABLE profile_settings (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    profile_id TEXT NOT NULL UNIQUE REFERENCES profiles(id),
    remember_dashboard BOOLEAN NOT NULL CHECK (remember_dashboard IN (0, 1)),
    remember_recent_replays BOOLEAN NOT NULL CHECK (remember_recent_replays IN (0, 1)),
    save_match_history BOOLEAN NOT NULL CHECK (save_match_history IN (0, 1)),
    remember_statistic_usage BOOLEAN NOT NULL CHECK (remember_statistic_usage IN (0, 1)),
    dashboard_page TEXT NOT NULL CHECK (dashboard_page IN ('overview', 'comparison')),
    playback_speed_percent INTEGER NOT NULL CHECK (playback_speed_percent IN (50, 100, 200, 400, 800)),
    formation_window_seconds INTEGER NOT NULL CHECK (formation_window_seconds IN (15, 30, 45, 60)),
    formation_radius_meters INTEGER NOT NULL CHECK (formation_radius_meters IN (5, 15, 20, 25, 30)),
    created_at BIGINT NOT NULL CHECK (typeof(created_at) = 'integer'),
    updated_at BIGINT NOT NULL CHECK (typeof(updated_at) = 'integer'),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR typeof(deleted_at) = 'integer'),
    discover_replays INTEGER NOT NULL DEFAULT 1 CHECK (discover_replays IN (0, 1)),
    imports_paused INTEGER NOT NULL DEFAULT 0 CHECK (imports_paused IN (0, 1))
);

INSERT INTO profile_settings (
    id, profile_id, remember_dashboard, remember_recent_replays, save_match_history,
    remember_statistic_usage, dashboard_page, playback_speed_percent,
    formation_window_seconds, formation_radius_meters, created_at, updated_at, deleted_at,
    discover_replays, imports_paused
)
SELECT id, profile_id, 1, remember_recent_replays, save_match_history,
    0, 'overview', 100, 30, 15, created_at, updated_at, deleted_at, discover_replays, 0
FROM local_preferences;

DROP TABLE local_preferences;

CREATE TABLE statistic_selections (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    profile_id TEXT NOT NULL REFERENCES profiles(id),
    surface TEXT NOT NULL CHECK (surface IN ('trend', 'difference', 'lane_comparison')),
    statistic_key TEXT NOT NULL CHECK (length(statistic_key) > 0),
    window_seconds INTEGER CHECK (window_seconds IN (30, 60, 300)),
    created_at BIGINT NOT NULL CHECK (typeof(created_at) = 'integer'),
    updated_at BIGINT NOT NULL CHECK (typeof(updated_at) = 'integer'),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR typeof(deleted_at) = 'integer'),
    UNIQUE (profile_id, surface)
);

CREATE TABLE visibility_preferences (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    profile_id TEXT NOT NULL REFERENCES profiles(id),
    category TEXT NOT NULL CHECK (category IN ('map_layer', 'event_type')),
    entry_key TEXT NOT NULL CHECK (length(entry_key) > 0),
    visible BOOLEAN NOT NULL CHECK (visible IN (0, 1)),
    created_at BIGINT NOT NULL CHECK (typeof(created_at) = 'integer'),
    updated_at BIGINT NOT NULL CHECK (typeof(updated_at) = 'integer'),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR typeof(deleted_at) = 'integer'),
    UNIQUE (profile_id, category, entry_key)
);

CREATE TABLE statistic_usage (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    profile_id TEXT NOT NULL REFERENCES profiles(id),
    statistic_key TEXT NOT NULL CHECK (length(statistic_key) > 0),
    selection_count BIGINT NOT NULL CHECK (typeof(selection_count) = 'integer' AND selection_count > 0),
    last_selected_at BIGINT NOT NULL CHECK (typeof(last_selected_at) = 'integer'),
    created_at BIGINT NOT NULL CHECK (typeof(created_at) = 'integer'),
    updated_at BIGINT NOT NULL CHECK (typeof(updated_at) = 'integer'),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR typeof(deleted_at) = 'integer'),
    UNIQUE (profile_id, statistic_key)
);
