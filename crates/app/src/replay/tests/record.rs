use std::collections::BTreeMap;

use soular_analysis::{
    GameTick, HeroLife, LobbyPlayerSlot, MapPlayer, MatchTeam, PlayerMetric, PlayerTotals,
    ReplayAnalysis,
};
use soular_match_summary::{AccountKey, FIRST_ENTITY_TEAM, MatchSummary};
use soular_test_support::TestResult;

use super::summary::assert_passed;
use crate::library::model::{PlayerRecord, PlayerValues, ReplayMap, SavedHistory, server_region};
use crate::replay::load::OpenedReplay;
use crate::replay::model::statistics::{Measurement, Scope, Statistic};
use crate::replay::model::{MatchTime, PreparedReplay};

pub(super) struct Expectations {
    counters: BTreeMap<LobbyPlayerSlot, Option<PlayerTotals>>,
    incoming: BTreeMap<LobbyPlayerSlot, u64>,
    frames: BTreeMap<GameTick, Vec<MapPlayer>>,
}

impl Expectations {
    pub(super) fn read(analysis: &ReplayAnalysis) -> TestResult<Self> {
        let totals = analysis.player_counters().ok_or("no published counters")?;
        let victory = analysis.bounds().victory_tick;
        let counters = analysis
            .roster()
            .ok_or("no roster")?
            .iter()
            .map(|row| {
                let slot = row.player.lobby_player_slot;
                (slot, totals.at(slot, victory))
            })
            .collect();
        let mut incoming = BTreeMap::new();
        for event in analysis
            .player_series(PlayerMetric::IncomingMeleeAttacks)
            .ok_or("no melee contacts")?
        {
            if event.tick <= victory {
                *incoming.entry(event.subject.lobby_player_slot).or_default() +=
                    u64::from(event.amount);
            }
        }
        let clock = analysis.match_clock().ok_or("no match clock")?;
        let map = analysis.spatial().ok_or("no player positions")?;
        let mut next_seconds = 0.;
        let mut frames = BTreeMap::new();
        for tick in (analysis.bounds().first_tick.0..=victory.0).map(GameTick) {
            if tick != victory
                && (clock.seconds_at(tick).max(0.) < next_seconds || clock.is_paused_at(tick))
            {
                continue;
            }
            frames.insert(
                tick,
                map.observed_players_at(tick)
                    .ok_or("missing player observations")?,
            );
            next_seconds += 10.;
        }
        Ok(Self {
            counters,
            incoming,
            frames,
        })
    }

    pub(super) fn check(&self, loaded: &OpenedReplay, summary: &MatchSummary) -> TestResult {
        let prepared = &loaded.replay;
        let record = loaded.record.as_deref().ok_or("no match record")?;
        assert_eq!(record.match_id, Some(summary.match_id));
        assert_eq!(record.game_version, prepared.game_version);
        assert_eq!(
            record.started_at,
            summary.start_time.map(|seconds| i64::from(seconds) * 1_000)
        );
        assert_eq!(record.first_tick, prepared.time.start);
        assert_eq!(record.victory_tick, summary.victory.tick);
        assert_eq!(record.winner, prepared.winner);
        assert_eq!(
            record.duration_ms / 1000,
            prepared.elapsed_seconds(record.victory_tick)
        );
        assert!(matches!(record.map, ReplayMap::Start));
        assert!(
            record
                .server_name
                .as_deref()
                .and_then(server_region)
                .is_some()
        );
        assert!(
            record.replay_tick_count.ok_or("missing replay length")?
                >= usize::try_from(record.victory_tick.0)?
        );
        assert_eq!(record.players.len(), summary.players.len());
        let interval_ms = 10_000;
        let count = usize::try_from(record.duration_ms.div_ceil(interval_ms))?;
        for player in &record.players {
            self.check_player(player, prepared, summary)?;
            self.check_observation(player, prepared, record.victory_tick, &player.values);
            let slot = player.lobby_player_slot;
            assert_eq!(player.samples.len(), count);
            for (index, sample) in player.samples.iter().enumerate() {
                assert_eq!(sample.elapsed_ms, u64::try_from(index)? * interval_ms);
                assert_eq!(
                    sample.elapsed_ms,
                    prepared.elapsed_seconds(sample.tick) * 1000
                );
                assert!((record.first_tick..record.victory_tick).contains(&sample.tick));
                assert!(!prepared.is_paused_at(sample.tick));
                self.check_observation(player, prepared, sample.tick, &sample.values);
                let at = |statistic| {
                    prepared
                        .statistics
                        .series(Scope::Player(slot), statistic)
                        .value_at(sample.tick)
                };
                assert_eq!(sample.values.net_worth, at(Statistic::NetWorth));
                assert_eq!(sample.values.hero_damage, at(Statistic::HeroDamage));
                assert_eq!(sample.values.kills, at(Statistic::Kills));
                assert_eq!(sample.values.distance_mm, at(Statistic::DistanceTraveled));
                assert_eq!(sample.values.current_health, at(Statistic::CurrentHealth));
            }
        }
        for team in MatchTeam::ALL {
            let row = &record.teams[team.index()];
            assert_eq!(row.team, team);
            assert_eq!(row.samples.len(), count);
            let at = |statistic, tick| {
                prepared
                    .statistics
                    .series(Scope::Team(team), statistic)
                    .value_at(tick)
            };
            assert_eq!(
                row.values.rifts_won,
                at(Statistic::RiftsWon, record.victory_tick)
            );
            for (index, sample) in row.samples.iter().enumerate() {
                assert_eq!(sample.elapsed_ms, u64::try_from(index)? * interval_ms);
                assert_eq!(
                    sample.values.rifts_won,
                    at(Statistic::RiftsWon, sample.tick)
                );
            }
        }
        let saved = crate::database::tests::roundtrip(record)?.ok_or("missing recorded match")?;
        check_saved_cohesion(prepared, &saved, record.duration_ms)
    }

    fn check_observation(
        &self,
        player: &PlayerRecord,
        prepared: &PreparedReplay,
        tick: GameTick,
        values: &PlayerValues,
    ) {
        let slot = player.lobby_player_slot;
        let observed = self.frames[&tick]
            .iter()
            .find(|pawn| pawn.player.lobby_player_slot == slot);
        if let Some(pawn) = observed {
            assert_eq!(pawn.player.team, player.team);
        }
        assert_eq!(
            values.position,
            observed.map(|pawn| pawn.position),
            "position on slot {slot} at {tick:?}"
        );
        let hero = prepared.hero_at(slot, tick);
        let is_alive = if let Some(pawn) = hero.and_then(|hero| hero.pawn) {
            Some(pawn.is_alive)
        } else if let Some(pawn) = observed {
            Some(pawn.is_alive)
        } else {
            hero.map(|hero| hero.life == HeroLife::Alive)
        };
        assert_eq!(values.is_alive, is_alive, "life on slot {slot} at {tick:?}");
    }

    fn check_player(
        &self,
        player: &PlayerRecord,
        prepared: &PreparedReplay,
        summary: &MatchSummary,
    ) -> TestResult {
        let slot = player.lobby_player_slot;
        let reference = summary
            .player_by_slot(slot)
            .ok_or("roster slot missing from summary")?;
        let id = player.steam_id.ok_or("controller account unavailable")?;
        assert_eq!(
            AccountKey::from(id.account_id()),
            reference.account_id,
            "account mismatch on slot {slot}"
        );
        assert_eq!(player.hero_id, Some(reference.hero_id));
        assert_eq!(
            i32::try_from(player.team.team().0)?,
            reference.team + FIRST_ENTITY_TEAM
        );
        assert_eq!(
            player.original_lane,
            prepared
                .named_player(slot)
                .ok_or("missing hero")?
                .original_lane
        );
        assert!(
            player
                .names
                .last()
                .is_some_and(|last| last.name == prepared.player_name(slot)),
            "unexpected name on slot {slot}"
        );
        let expected = self.counters[&slot];
        let values = player.values;
        assert_eq!(
            values.hero_damage,
            expected
                .and_then(|totals| totals.hero_damage)
                .map(u64::from)
        );
        assert_eq!(
            values.hero_healing,
            expected
                .and_then(|totals| totals.hero_healing)
                .map(u64::from)
        );
        assert_eq!(
            values.objective_damage,
            expected
                .and_then(|totals| totals.objective_damage)
                .map(u64::from)
        );
        assert_eq!(
            values.last_hits,
            expected.and_then(|totals| totals.last_hits).map(u64::from)
        );
        assert_eq!(
            values.incoming_melee_attacks,
            Some(self.incoming.get(&slot).copied().unwrap_or_default())
        );
        assert_eq!(values.kills, Some(u64::from(reference.kills)));
        assert_eq!(values.deaths, Some(u64::from(reference.deaths)));
        assert_eq!(values.assists, Some(u64::from(reference.assists)));
        Ok(())
    }
}

#[test]
fn recorded_matches_preserve_controller_accounts_and_exact_tick_values() -> TestResult {
    assert_passed("saved match history", |report| &report.record)
}

fn check_saved_cohesion(
    prepared: &PreparedReplay,
    saved: &SavedHistory,
    duration_ms: u64,
) -> TestResult {
    let time = MatchTime::from_millis(u32::try_from(duration_ms)?);
    let measurement = Measurement::from(Statistic::TeamCohesion);
    for team in MatchTeam::ALL {
        let scores = measurement.saved_team_history(saved, time, team);
        let mut observed = false;
        for sample in &saved.teams[team.index()] {
            let tick = GameTick(u32::try_from(sample.elapsed_ms)?);
            let expected = measurement.value_at(prepared, Scope::Team(team), sample.tick);
            assert_eq!(
                scores.value_at(tick),
                expected,
                "{team:?} at {:?}",
                sample.tick
            );
            observed |= expected.is_some();
        }
        assert!(observed, "no recorded cohesion readings for {team:?}");
    }
    Ok(())
}
