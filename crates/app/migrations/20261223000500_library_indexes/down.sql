DROP INDEX matches_by_start;
CREATE INDEX profile_matches_by_open ON profile_matches(profile_id, updated_at DESC, id)
    WHERE deleted_at IS NULL;

DROP INDEX match_players_by_hero;
CREATE INDEX match_players_by_game ON match_players(match_id, player_id, team, id)
    WHERE player_id IS NOT NULL AND deleted_at IS NULL;

DROP INDEX replays_by_match;
DROP INDEX replays_by_digest;
CREATE INDEX replays_by_match ON replays(match_id, profile_id, platform);
CREATE INDEX replays_by_digest ON replays(profile_id, sha256) WHERE match_id IS NOT NULL;
CREATE INDEX replays_by_date ON replays(profile_id, platform, updated_at DESC, id) WHERE deleted_at IS NULL;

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
