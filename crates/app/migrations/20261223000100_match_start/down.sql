DROP VIEW player_appearances;
ALTER TABLE matches DROP COLUMN started_at;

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
