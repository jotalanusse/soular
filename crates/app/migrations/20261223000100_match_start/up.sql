ALTER TABLE matches ADD COLUMN started_at INTEGER
    CHECK (started_at BETWEEN 1000 AND 4294967294000 AND started_at % 1000 = 0);

DROP VIEW player_appearances;
CREATE VIEW player_appearances AS
SELECT pm.profile_id, m.started_at, mp.id AS match_player_id, mp.player_id,
    mp.match_id, mp.team, m.winner
FROM profile_matches pm
JOIN matches m ON m.id = pm.match_id AND m.deleted_at IS NULL
JOIN match_players mp ON mp.match_id = m.id AND mp.deleted_at IS NULL
WHERE pm.deleted_at IS NULL AND mp.player_id IS NOT NULL
    AND pm.profile_id IN (SELECT id FROM profiles WHERE deleted_at IS NULL)
    AND mp.player_id NOT IN (SELECT id FROM players WHERE deleted_at IS NOT NULL)
    AND (mp.match_id, mp.team) NOT IN (SELECT match_id, team FROM match_teams WHERE deleted_at IS NOT NULL);
