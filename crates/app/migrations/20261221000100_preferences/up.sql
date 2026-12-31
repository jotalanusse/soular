PRAGMA application_id = 0x534F554C;

CREATE TABLE players (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    steam_id TEXT NOT NULL UNIQUE CHECK (
        steam_id NOT GLOB '*[^0-9]*' AND substr(steam_id, 1, 1) <> '0'
        AND (length(steam_id) BETWEEN 1 AND 19 OR (length(steam_id) = 20 AND steam_id <= '18446744073709551615'))
    ),
    created_at BIGINT NOT NULL CHECK (typeof(created_at) = 'integer'),
    updated_at BIGINT NOT NULL CHECK (typeof(updated_at) = 'integer'),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR typeof(deleted_at) = 'integer')
);

CREATE TABLE profiles (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    player_id TEXT REFERENCES players(id),
    label TEXT NOT NULL CHECK (length(trim(label)) > 0),
    created_at BIGINT NOT NULL CHECK (typeof(created_at) = 'integer'),
    updated_at BIGINT NOT NULL CHECK (typeof(updated_at) = 'integer'),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR typeof(deleted_at) = 'integer')
);

CREATE TABLE application_settings (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    singleton INTEGER NOT NULL UNIQUE CHECK (singleton = 1),
    active_profile_id TEXT NOT NULL REFERENCES profiles(id),
    sidebar_collapsed BOOLEAN NOT NULL CHECK (sidebar_collapsed IN (0, 1)),
    performance_range_seconds INTEGER NOT NULL CHECK (performance_range_seconds IN (60, 300, 600)),
    created_at BIGINT NOT NULL CHECK (typeof(created_at) = 'integer'),
    updated_at BIGINT NOT NULL CHECK (typeof(updated_at) = 'integer'),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR typeof(deleted_at) = 'integer')
);

CREATE TABLE profile_settings (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    profile_id TEXT NOT NULL UNIQUE REFERENCES profiles(id),
    remember_dashboard BOOLEAN NOT NULL CHECK (remember_dashboard IN (0, 1)),
    remember_recent_replays BOOLEAN NOT NULL CHECK (remember_recent_replays IN (0, 1)),
    save_match_history BOOLEAN NOT NULL CHECK (save_match_history IN (0, 1)),
    sample_interval_seconds INTEGER NOT NULL CHECK (sample_interval_seconds IN (1, 30, 60)),
    remember_statistic_usage BOOLEAN NOT NULL CHECK (remember_statistic_usage IN (0, 1)),
    dashboard_page TEXT NOT NULL CHECK (dashboard_page IN ('overview', 'comparison')),
    playback_speed_percent INTEGER NOT NULL CHECK (playback_speed_percent IN (50, 100, 200, 400, 800)),
    formation_window_seconds INTEGER NOT NULL CHECK (formation_window_seconds IN (15, 30, 45, 60)),
    formation_radius_meters INTEGER NOT NULL CHECK (formation_radius_meters IN (5, 15, 20, 25, 30)),
    created_at BIGINT NOT NULL CHECK (typeof(created_at) = 'integer'),
    updated_at BIGINT NOT NULL CHECK (typeof(updated_at) = 'integer'),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR typeof(deleted_at) = 'integer')
);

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
