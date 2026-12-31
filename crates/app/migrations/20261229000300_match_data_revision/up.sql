ALTER TABLE matches ADD COLUMN data_revision INTEGER NOT NULL DEFAULT 1 CHECK (data_revision > 0);

UPDATE matches SET data_revision = 2
WHERE deleted_at IS NULL AND EXISTS (
    SELECT 1 FROM match_players p
    JOIN player_samples s ON s.match_player_id = p.id AND s.deleted_at IS NULL
    WHERE p.match_id = matches.id AND p.deleted_at IS NULL
        AND (s.position_x_units IS NOT NULL OR s.is_alive IS NOT NULL)
);

CREATE INDEX matches_by_revision ON matches(data_revision, id) WHERE deleted_at IS NULL;
