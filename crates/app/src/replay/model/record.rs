mod events;

use std::time::Duration;

use soular_analysis::{
    GameTick, HeroStates, MapPlayer, MatchClock, MatchTeam, Player, ReplayParts, WorldObjectives,
};
use soular_demo::DemoInfo;

use crate::library::model::{
    HISTORY_INTERVAL_SECONDS, MatchRecord, PlayerRecord, PlayerValues, ReplayMap, Sample,
    TeamRecord, TeamValues,
};
use crate::replay::load::map_artwork;

use super::{Scope, Statistic, Statistics, clock_ticks, positions};

struct Frame {
    tick: GameTick,
    elapsed_ms: u64,
    players: Vec<MapPlayer>,
}

impl Statistics {
    fn player_values(&self, player: Player, frame: &Frame, heroes: &HeroStates) -> PlayerValues {
        let slot = player.lobby_player_slot;
        let tick = frame.tick;
        let pawn = frame.players.iter().find(|pawn| pawn.player == player);
        let value = |statistic| self.series(Scope::Player(slot), statistic).value_at(tick);
        PlayerValues {
            kills: value(Statistic::Kills),
            deaths: value(Statistic::Deaths),
            assists: value(Statistic::Assists),
            hero_damage: value(Statistic::HeroDamage),
            hero_healing: value(Statistic::HeroHealing),
            objective_damage: value(Statistic::ObjectiveDamage),
            last_hits: value(Statistic::LastHits),
            net_worth: value(Statistic::NetWorth),
            distance_mm: value(Statistic::DistanceTraveled),
            light_melee_hits: value(Statistic::LightMeleeHits),
            heavy_melee_hits: value(Statistic::HeavyMeleeHits),
            melee_parries: value(Statistic::MeleeParries),
            incoming_melee_attacks: self.incoming_melee_attacks(slot, tick),
            times_parried: value(Statistic::TimesParried),
            bag_souls: value(Statistic::BagSouls),
            current_health: value(Statistic::CurrentHealth),
            max_health: value(Statistic::MaximumHealth),
            golden_statue_buffs: value(Statistic::GoldenStatueBuffs),
            bridge_buffs: value(Statistic::BridgeBuffs),
            rejuvenators: value(Statistic::Rejuvenators),
            position: pawn.map(|pawn| pawn.position),
            is_alive: positions::is_alive(heroes.at(slot, tick), pawn),
        }
    }
}

pub(super) fn project(
    info: DemoInfo,
    replay: &mut ReplayParts,
    clock: &MatchClock,
    heroes: &HeroStates,
    statistics: &Statistics,
) -> MatchRecord {
    let (Some(roster), Some(mut identities)) = (&replay.roster, replay.player_identities.take())
    else {
        unreachable!("recording requests the roster and controller identities");
    };
    let first_tick = replay.bounds.first_tick;
    let victory_tick = replay.bounds.victory_tick;
    let (frames, victory) = sample_frames(replay, clock);
    let players = roster
        .iter()
        .map(|row| {
            let slot = row.player.lobby_player_slot;
            let identity = identities.remove(&slot).unwrap_or_default();
            let values = |frame: &Frame| statistics.player_values(row.player, frame, heroes);
            PlayerRecord {
                lobby_player_slot: slot,
                team: row.player.team,
                steam_id: identity.steam_id(),
                hero_id: row.hero_id,
                original_lane: heroes.original_lane(slot),
                names: identity.names,
                values: values(&victory),
                samples: samples(&frames, values),
            }
        })
        .collect();
    let teams = MatchTeam::ALL.map(|team| {
        let values = |frame: &Frame| TeamValues {
            rifts_won: statistics
                .series(Scope::Team(team), Statistic::RiftsWon)
                .value_at(frame.tick),
        };
        TeamRecord {
            team,
            values: values(&victory),
            samples: samples(&frames, values),
        }
    });
    let map = ReplayMap::from_name(
        info.map_name
            .as_deref()
            .or_else(|| info.server_info.as_ref()?.map_name.as_deref()),
    );
    if matches!(map, ReplayMap::Unknown(_)) {
        tracing::warn!(
            event = "replay.unknown_map",
            game_version = replay.game_version.0,
            "unrecognized replay map"
        );
    }
    let duration_ms = victory.elapsed_ms;
    let world = replay.world_objectives.as_ref();
    let events = events::project(
        replay.bounds,
        world.map_or(&[], WorldObjectives::events),
        world.map_or(&[], WorldObjectives::structure_losses),
        replay.transcript.as_deref().unwrap_or_default(),
        map_artwork(&info),
        |tick| elapsed_ms(clock, tick).min(duration_ms),
    );
    MatchRecord {
        match_id: replay.match_id,
        started_at: replay.start_time.map(crate::library::model::match_start_ms),
        game_version: replay.game_version,
        map,
        server_name: info.server_name.or_else(|| info.server_info?.server_name),
        build_number: info.build_number,
        patch_version: info.patch_version,
        demo_version: info.demo_version_name,
        replay_tick_count: info.playback.and_then(|playback| playback.tick_count),
        first_tick,
        victory_tick,
        winner: replay.bounds.winner,
        tick_interval_seconds: clock.interval_seconds(),
        duration_ms,
        events,
        players,
        teams,
    }
}

fn elapsed_ms(clock: &MatchClock, tick: GameTick) -> u64 {
    Duration::try_from_secs_f32(clock.seconds_at(tick).max(0.)).map_or(0, |duration| {
        duration
            .as_secs()
            .saturating_mul(1000)
            .saturating_add(u64::from(duration.subsec_millis()))
    })
}

fn sample_frames(replay: &ReplayParts, clock: &MatchClock) -> (Vec<Frame>, Frame) {
    let first_tick = replay.bounds.first_tick;
    let victory_tick = replay.bounds.victory_tick;
    let frame = |tick, elapsed_ms| Frame {
        tick,
        elapsed_ms,
        players: replay
            .spatial
            .as_ref()
            .and_then(|map| map.observed_players_at(tick))
            .unwrap_or_default(),
    };
    let frames = clock_ticks(
        clock,
        first_tick,
        victory_tick,
        u64::from(HISTORY_INTERVAL_SECONDS),
    )
    .map(|(tick, seconds)| {
        let tick = if clock.is_paused_at(tick) {
            clock
                .pauses()
                .find(|pause| {
                    pause.start <= tick && pause.resume.is_none_or(|resume| tick < resume)
                })
                .and_then(|pause| pause.resume)
                .unwrap_or(victory_tick)
        } else {
            tick
        };
        (tick, seconds.saturating_mul(1000))
    })
    .take_while(|&(tick, _)| tick < victory_tick)
    .map(|(tick, elapsed_ms)| frame(tick, elapsed_ms))
    .collect();
    (frames, frame(victory_tick, elapsed_ms(clock, victory_tick)))
}

fn samples<T>(frames: &[Frame], values: impl Fn(&Frame) -> T) -> Vec<Sample<T>> {
    frames
        .iter()
        .map(|frame| Sample {
            tick: frame.tick,
            elapsed_ms: frame.elapsed_ms,
            values: values(frame),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use soular_analysis::{BridgeBuffKind, Lane, LobbyPlayerSlot, ReplayAnalysis, SpatialDetail};
    use soular_corpus::Corpus;
    use soular_demo::Demo;
    use soular_test_support::TestResult;

    use super::*;
    use crate::library::model::{SavedEventKind, StructureKind};
    use crate::replay::load::replay_plan;
    use crate::replay::model::PreparedReplay;

    #[test]
    fn unobserved_fields_stay_missing_in_a_player_record() {
        let statistics = Statistics::default();
        let player = Player {
            lobby_player_slot: LobbyPlayerSlot(1),
            team: MatchTeam::Amber,
        };
        let frame = Frame {
            tick: GameTick(100),
            elapsed_ms: 0,
            players: Vec::new(),
        };
        let row = statistics.player_values(player, &frame, &HeroStates::default());
        assert_eq!(row, PlayerValues::default());
    }

    #[test]
    fn recording_uses_active_seconds_and_does_not_backdate_the_last_counter_update() -> TestResult {
        let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
            return Ok(());
        };
        let demo = Demo::open(&recording.path)?;
        let info = demo.info().clone();
        let replay = replay_plan(map_artwork(&info))
            .with_spatial(SpatialDetail::Core)
            .with_player_identities()
            .with_match_start_time()
            .analyze_demo(demo, |_| ControlFlow::Continue(()))?;
        let (tick, pawn) = hidden_dead_pawn(&replay)?;
        let (prepared, record) = PreparedReplay::prepare(replay, None, Some(info));
        let record = record.ok_or("no record at victory")?;
        assert_eq!(record.started_at, Some(1_794_433_697_000));
        check_recorded_events(&prepared, &record)?;
        let dead = record
            .players
            .iter()
            .find(|player| player.lobby_player_slot == pawn.player.lobby_player_slot)
            .and_then(|player| player.samples.iter().find(|sample| sample.tick == tick))
            .ok_or("dead player missing at the recorded tick")?;
        assert_eq!(dead.values.is_alive, Some(false));
        assert_eq!(dead.values.position, Some(pawn.position));
        let slot = LobbyPlayerSlot(9);
        let player = record
            .players
            .iter()
            .find(|row| row.lobby_player_slot == slot)
            .ok_or("test player missing")?;
        assert_eq!(player.values.hero_damage, Some(112_009));
        assert_eq!(player.values.hero_healing, Some(73_998));
        assert_eq!(
            prepared
                .statistics
                .series(Scope::Player(slot), Statistic::HeroDamage)
                .value_at(GameTick(record.victory_tick.0 + 3)),
            Some(112_026)
        );
        let initial = player.samples.first().ok_or("no opening sample")?;
        assert_eq!((initial.tick, initial.elapsed_ms), (record.first_tick, 0));
        assert_eq!(initial.values.kills, Some(0));
        assert_eq!(initial.values.incoming_melee_attacks, Some(0));
        assert_eq!(
            u64::try_from(player.samples.len())?,
            record.duration_ms.div_ceil(10_000)
        );
        for (index, sample) in player.samples.iter().enumerate() {
            assert_eq!(sample.elapsed_ms, u64::try_from(index)? * 10_000);
            assert!(!prepared.is_paused_at(sample.tick));
            assert_eq!(
                prepared.elapsed_seconds(sample.tick) * 1000,
                sample.elapsed_ms
            );
            assert!(sample.tick < record.victory_tick);
        }
        Ok(())
    }

    fn hidden_dead_pawn(replay: &ReplayAnalysis) -> TestResult<(GameTick, MapPlayer)> {
        let map = replay.spatial().ok_or("no map")?;
        let clock = replay.match_clock().ok_or("no match clock")?;
        let bounds = replay.bounds();
        for (tick, _) in clock_ticks(
            clock,
            bounds.first_tick,
            bounds.victory_tick,
            u64::from(HISTORY_INTERVAL_SECONDS),
        ) {
            if clock.is_paused_at(tick) || tick == bounds.victory_tick {
                continue;
            }
            let observed = map
                .observed_players_at(tick)
                .ok_or("no player observations")?;
            if let Some(dead) = observed.into_iter().find(|pawn| !pawn.is_alive) {
                let visible = map.players_at(tick).ok_or("no map frame")?;
                if visible.iter().all(|pawn| pawn.player != dead.player) {
                    return Ok((tick, dead));
                }
            }
        }
        Err("no recorded tick with a dead player hidden from the map".into())
    }

    fn check_recorded_events(prepared: &PreparedReplay, record: &MatchRecord) -> TestResult {
        let events = &record.events;
        assert!(events.is_sorted_by_key(|event| event.tick));
        for event in events {
            assert!((record.first_tick..=record.victory_tick).contains(&event.tick));
            let seconds = prepared.clock().seconds_at(event.tick).max(0.);
            let elapsed = Duration::try_from_secs_f32(seconds)?;
            assert_eq!(u128::from(event.elapsed_ms), elapsed.as_millis());
        }
        for (tick, kind) in [
            (
                19_202,
                SavedEventKind::BridgeBuffArrived(BridgeBuffKind::Survival),
            ),
            (
                19_202,
                SavedEventKind::BridgeBuffArrived(BridgeBuffKind::Casting),
            ),
            (
                19_284,
                SavedEventKind::BridgeBuffCollected {
                    buff: BridgeBuffKind::Survival,
                    slot: LobbyPlayerSlot(12),
                },
            ),
            (
                22_349,
                SavedEventKind::Structure {
                    owner: MatchTeam::Sapphire,
                    kind: StructureKind::Guardian,
                    lane: Some(Lane(1)),
                },
            ),
            (49_034, SavedEventKind::RiftOpened),
            (109_256, SavedEventKind::RejuvenatorDescending),
            (
                205_760,
                SavedEventKind::Structure {
                    owner: MatchTeam::Amber,
                    kind: StructureKind::PatronPhaseOne,
                    lane: None,
                },
            ),
        ] {
            assert!(
                events
                    .iter()
                    .any(|event| event.tick == GameTick(tick) && event.kind == kind),
                "missing {kind:?} at {tick}"
            );
        }
        let victory = events.last().ok_or("missing victory")?;
        assert_eq!(
            (victory.tick, victory.elapsed_ms),
            (record.victory_tick, record.duration_ms)
        );
        assert_eq!(
            victory.kind,
            SavedEventKind::Structure {
                owner: record.winner.ok_or("missing winner")?.opponent(),
                kind: StructureKind::PatronPhaseTwo,
                lane: None,
            }
        );
        Ok(())
    }
}
