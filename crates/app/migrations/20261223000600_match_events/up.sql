CREATE TABLE match_events (
    id TEXT NOT NULL PRIMARY KEY CHECK (length(id) = 36),
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    tick INTEGER NOT NULL CHECK (tick BETWEEN 0 AND 4294967295),
    ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms >= 0),
    kind TEXT NOT NULL,
    owner_team INTEGER,
    lane INTEGER CHECK (lane BETWEEN -32768 AND 32767),
    bridge_buff TEXT CHECK (bridge_buff IN ('casting', 'gun', 'movement', 'survival')),
    lobby_player_slot INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    FOREIGN KEY (match_id, owner_team) REFERENCES match_teams(match_id, team) ON DELETE CASCADE,
    FOREIGN KEY (match_id, lobby_player_slot) REFERENCES match_players(match_id, lobby_player_slot) ON DELETE CASCADE,
    UNIQUE (match_id, tick, ordinal),
    CHECK (
        (kind IN ('guardian', 'walker', 'shrine', 'base_guardian', 'patron_phase_one', 'patron_phase_two')
            AND owner_team IS NOT NULL AND bridge_buff IS NULL AND lobby_player_slot IS NULL)
        OR (kind IN ('mid_boss_arrived', 'rejuvenator_descending', 'rift_opened')
            AND owner_team IS NULL AND lane IS NULL AND bridge_buff IS NULL AND lobby_player_slot IS NULL)
        OR (kind IN ('bridge_buff_arrived', 'bridge_buff_collected')
            AND owner_team IS NULL AND lane IS NULL AND bridge_buff IS NOT NULL
            AND (kind = 'bridge_buff_collected') = (lobby_player_slot IS NOT NULL))
    )
) STRICT;
