use soular_analysis::{GameTick, HeroLife, MatchTeam, Player, ReplayAnalysis};
use soular_game_data::METERS_PER_WORLD_UNIT;
use soular_test_support::TestResult;

use super::{PreparedReplay, Selection, Statistic};
use crate::replay::charts::Plot;
use crate::replay::model::statistics::COHESION_SCALE;

pub(super) struct Pair {
    players: [Player; 2],
    readings: [(GameTick, Option<u64>); 5],
}

impl Pair {
    pub(super) fn check_selection(self, prepared: &PreparedReplay) {
        let mut selection = Selection::default();
        for player in self.players {
            selection.toggle(player.lobby_player_slot);
        }
        let trend = Plot::trend(prepared, &selection, Statistic::TeamCohesion);
        for (tick, expected) in self.readings {
            assert_eq!(
                trend.trend_value_at(self.players[0].team, tick),
                expected.and_then(|value| i64::try_from(value).ok()),
                "selected pair at {tick:?}"
            );
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a cohesion score is between 0 and 100 and rounded to millionths"
)]
pub(super) fn reference(
    replay: &ReplayAnalysis,
    roster: &[Player],
    team: MatchTeam,
    tick: GameTick,
) -> Option<u64> {
    let map = replay.spatial()?.players_at(tick)?;
    let heroes = replay.hero_states()?;
    let mut points = Vec::new();
    for player in roster.iter().filter(|player| player.team == team) {
        let visible = map.iter().find(|entry| entry.player == *player);
        let frame = heroes.at(player.lobby_player_slot, tick);
        let alive = frame
            .and_then(|state| state.pawn)
            .map(|pawn| pawn.is_alive)
            .or_else(|| visible.map(|entry| entry.is_alive))
            .or_else(|| frame.map(|state| state.life == HeroLife::Alive))?;
        if alive {
            let position = visible?.position;
            points.push([position.x_units, position.y_units, position.z_units].map(f64::from));
        }
    }
    if points.len() < 2 {
        return None;
    }
    let count = f64::from(u32::try_from(points.len()).ok()?);
    let [x, y, z] = [0, 1, 2].map(|axis| points.iter().map(|p| p[axis]).sum::<f64>() / count);
    let radius = points
        .iter()
        .map(|p| (p[0] - x).hypot(p[1] - y).hypot(p[2] - z))
        .sum::<f64>()
        * METERS_PER_WORLD_UNIT
        / count;
    let score = 100.0 / (1.0 + (radius / 50.0).powf(1.5));
    Some((score * f64::from(COHESION_SCALE)).round() as u64)
}

pub(super) fn observed_pair(replay: &ReplayAnalysis) -> TestResult<Pair> {
    let roster = replay.roster().ok_or("missing roster")?;
    let subject = roster
        .iter()
        .map(|row| row.player)
        .find(|player| player.lobby_player_slot.0 == 3)
        .ok_or("missing slot 3")?;
    for teammate in roster
        .iter()
        .map(|row| row.player)
        .filter(|other| other.team == subject.team && *other != subject)
    {
        let players = [subject, teammate];
        let readings = [9962, 9963, 10219, 10478, 10479].map(|index| {
            let tick = GameTick(index);
            (tick, reference(replay, &players, subject.team, tick))
        });
        if matches!(
            readings.map(|(_, value)| value),
            [Some(_), None, None, None, Some(_)]
        ) {
            return Ok(Pair { players, readings });
        }
    }
    Err("missing living teammate across the recorded death, relocation and respawn".into())
}
