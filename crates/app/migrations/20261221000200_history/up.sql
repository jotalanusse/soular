CREATE TABLE matches (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    valve_match_id TEXT NOT NULL UNIQUE CHECK (
        valve_match_id NOT GLOB '*[^0-9]*' AND substr(valve_match_id, 1, 1) <> '0'
        AND (length(valve_match_id) BETWEEN 1 AND 19 OR (length(valve_match_id) = 20 AND valve_match_id <= '18446744073709551615'))
    ),
    game_version INTEGER NOT NULL CHECK (game_version BETWEEN 0 AND 4294967295),
    map_name TEXT,
    server_name TEXT,
    build_number INTEGER,
    patch_version INTEGER,
    demo_version TEXT,
    replay_tick_count INTEGER CHECK (replay_tick_count >= 0),
    first_tick INTEGER NOT NULL CHECK (first_tick BETWEEN 0 AND 4294967295),
    victory_tick INTEGER NOT NULL CHECK (victory_tick BETWEEN first_tick AND 4294967295),
    tick_interval_seconds REAL NOT NULL CHECK (tick_interval_seconds > 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    winner INTEGER CHECK (winner IN (2, 3)),
    sample_interval_seconds INTEGER NOT NULL CHECK (sample_interval_seconds IN (1, 30, 60)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
) STRICT;

CREATE TABLE profile_matches (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    profile_id TEXT NOT NULL REFERENCES profiles(id),
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    UNIQUE (profile_id, match_id)
) STRICT;

CREATE INDEX profile_matches_by_game ON profile_matches(match_id);
CREATE INDEX profile_matches_by_open ON profile_matches(profile_id, updated_at DESC, id)
    WHERE deleted_at IS NULL;

CREATE TABLE replay_views (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    profile_id TEXT NOT NULL REFERENCES profiles(id),
    match_id TEXT REFERENCES matches(id) ON DELETE CASCADE,
    opened_at INTEGER NOT NULL,
    tick_count INTEGER NOT NULL CHECK (tick_count >= 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
) STRICT;

CREATE INDEX replay_views_by_profile ON replay_views(profile_id, match_id, opened_at DESC)
    WHERE deleted_at IS NULL;
CREATE INDEX replay_views_by_game ON replay_views(match_id);

CREATE TABLE match_teams (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    team INTEGER NOT NULL CHECK (team IN (2, 3)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    UNIQUE (match_id, team)
) STRICT;

CREATE TABLE match_players (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    player_id TEXT REFERENCES players(id),
    lobby_player_slot INTEGER NOT NULL CHECK (lobby_player_slot BETWEEN 0 AND 4294967295),
    team INTEGER NOT NULL,
    hero_id INTEGER CHECK (hero_id BETWEEN 0 AND 4294967295),
    original_lane INTEGER CHECK (original_lane BETWEEN -32768 AND 32767),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    UNIQUE (match_id, lobby_player_slot),
    FOREIGN KEY (match_id, team) REFERENCES match_teams(match_id, team) ON DELETE CASCADE
) STRICT;

CREATE UNIQUE INDEX match_players_by_identity ON match_players(player_id, match_id)
    WHERE player_id IS NOT NULL AND deleted_at IS NULL;

CREATE TABLE player_names (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    match_player_id TEXT NOT NULL REFERENCES match_players(id) ON DELETE CASCADE,
    tick INTEGER NOT NULL CHECK (tick BETWEEN 0 AND 4294967295),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    UNIQUE (match_player_id, tick)
) STRICT;

CREATE TABLE player_samples (
    id BLOB NOT NULL PRIMARY KEY CHECK (length(id) = 16),
    match_player_id TEXT NOT NULL REFERENCES match_players(id) ON DELETE CASCADE,
    tick INTEGER NOT NULL CHECK (tick BETWEEN 0 AND 4294967295),
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms >= 0),
    is_final INTEGER NOT NULL CHECK (is_final IN (0, 1)),
    kills INTEGER CHECK (kills >= 0),
    deaths INTEGER CHECK (deaths >= 0),
    assists INTEGER CHECK (assists >= 0),
    hero_damage INTEGER CHECK (hero_damage >= 0),
    hero_healing INTEGER CHECK (hero_healing >= 0),
    objective_damage INTEGER CHECK (objective_damage >= 0),
    last_hits INTEGER CHECK (last_hits >= 0),
    net_worth INTEGER CHECK (net_worth >= 0),
    distance_mm INTEGER CHECK (distance_mm >= 0),
    light_melee_hits INTEGER CHECK (light_melee_hits >= 0),
    heavy_melee_hits INTEGER CHECK (heavy_melee_hits >= 0),
    melee_parries INTEGER CHECK (melee_parries >= 0),
    incoming_melee_attacks INTEGER CHECK (incoming_melee_attacks >= 0),
    times_parried INTEGER CHECK (times_parried >= 0),
    bag_souls INTEGER CHECK (bag_souls >= 0),
    current_health INTEGER CHECK (current_health >= 0),
    max_health INTEGER CHECK (max_health >= 0),
    golden_statue_buffs INTEGER CHECK (golden_statue_buffs >= 0),
    bridge_buffs INTEGER CHECK (bridge_buffs >= 0),
    rejuvenators INTEGER CHECK (rejuvenators >= 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    UNIQUE (match_player_id, elapsed_ms, is_final)
) STRICT;

CREATE UNIQUE INDEX player_samples_final ON player_samples(match_player_id)
    WHERE is_final = 1 AND deleted_at IS NULL;

CREATE TABLE team_samples (
    id BLOB NOT NULL PRIMARY KEY CHECK (length(id) = 16),
    match_team_id TEXT NOT NULL REFERENCES match_teams(id) ON DELETE CASCADE,
    tick INTEGER NOT NULL CHECK (tick BETWEEN 0 AND 4294967295),
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms >= 0),
    is_final INTEGER NOT NULL CHECK (is_final IN (0, 1)),
    rifts_won INTEGER CHECK (rifts_won >= 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    UNIQUE (match_team_id, elapsed_ms, is_final)
) STRICT;

CREATE UNIQUE INDEX team_samples_final ON team_samples(match_team_id)
    WHERE is_final = 1 AND deleted_at IS NULL;

CREATE INDEX match_players_by_game ON match_players(match_id, player_id, team, id)
    WHERE player_id IS NOT NULL AND deleted_at IS NULL;

CREATE INDEX deleted_players ON players(id) WHERE deleted_at IS NOT NULL;
CREATE INDEX deleted_teams ON match_teams(match_id, team) WHERE deleted_at IS NOT NULL;

CREATE VIEW player_appearances AS
SELECT pm.profile_id, pm.created_at AS first_seen, mp.id AS match_player_id, mp.player_id,
    mp.match_id, mp.team, m.winner
FROM profile_matches pm
JOIN matches m ON m.id = pm.match_id AND m.deleted_at IS NULL
JOIN match_players mp ON mp.match_id = m.id AND mp.deleted_at IS NULL
WHERE pm.deleted_at IS NULL AND mp.player_id IS NOT NULL
    AND pm.profile_id IN (SELECT id FROM profiles WHERE deleted_at IS NULL)
    AND mp.player_id NOT IN (SELECT id FROM players WHERE deleted_at IS NOT NULL)
    AND (mp.match_id, mp.team) NOT IN (SELECT match_id, team FROM match_teams WHERE deleted_at IS NOT NULL);
