pub(super) mod events;
pub(super) mod health;
mod positions;
pub(super) mod proximity;
mod record;
pub(super) mod statistics;
pub(super) mod step_history;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use soular_analysis::{
    GameTick, GameVersion, HeroFrame, HeroStates, Inventories, Lane, LobbyPlayerSlot, MatchClock,
    MatchTeam, Player, ReplayAnalysis, ReplayParts, RosterPlayer,
};
use soular_demo::DemoInfo;
use soular_game_data::{Gameplay, Hero, ReplayMapArtwork};
use soular_ids::StringToken;

use crate::library::model::MatchRecord;

use super::lineup::CardReading;
use super::map::MatchMap;
use super::player_portrait::PlayerPortraits;
use events::{ReplayEvent, TranscriptEvent};
use statistics::{Scope, Statistic, Statistics, WindowClock};

pub(super) const CLOCK_MARK_MINUTES: u64 = 5;
const CLOCK_MARK_INTERVAL: u64 = CLOCK_MARK_MINUTES * 60;

pub(super) struct PreparedMatch {
    clock: MatchClock,
    hero_states: HeroStates,
    roster: Vec<NamedPlayer>,
    statistics: Statistics,
    pub(super) record: Option<MatchRecord>,
}

impl PreparedMatch {
    pub(super) fn new(replay: &mut ReplayParts, capture: Option<DemoInfo>) -> Self {
        let (Some(clock), Some(hero_states), Some(rows)) = (
            replay.match_clock.take(),
            replay.hero_states.take(),
            &replay.roster,
        ) else {
            unreachable!("match statistics require the clock, hero states and roster");
        };
        let gameplay = Gameplay::from_game_version(replay.game_version);
        let roster = rows
            .iter()
            .map(|row| NamedPlayer::new(row, gameplay, &hero_states))
            .collect::<Vec<_>>();
        let statistics = Statistics::from_replay(replay, &roster, &hero_states);
        let record =
            capture.map(|info| record::project(info, replay, &clock, &hero_states, &statistics));
        Self {
            clock,
            hero_states,
            roster,
            statistics,
            record,
        }
    }
}

pub(super) struct PreparedReplay {
    pub(super) game_version: GameVersion,
    #[cfg(test)]
    pub(super) match_id: Option<soular_analysis::MatchId>,
    pub(super) winner: Option<MatchTeam>,
    pub(super) roster: Vec<NamedPlayer>,
    pub(super) time: MatchTime,
    pub(super) time_marks: Arc<[(GameTick, u64)]>,
    pub(super) statistics: Statistics,
    pub(super) formations: Option<[proximity::Formation; 2]>,
    pub(super) map: Option<MatchMap>,
    pub(super) events: Vec<ReplayEvent>,
    pub(super) transcript: Vec<TranscriptEvent>,
    pub(super) artwork: Option<&'static ReplayMapArtwork>,
    clock: MatchClock,
    window_clock: WindowClock,
    hero_states: Arc<HeroStates>,
    inventories: Inventories,
}

impl PreparedReplay {
    #[cfg(test)]
    pub(super) fn from_replay(
        replay: ReplayAnalysis,
        artwork: Option<&'static ReplayMapArtwork>,
    ) -> Self {
        Self::prepare(replay, artwork, None).0
    }

    pub(super) fn prepare(
        replay: ReplayAnalysis,
        artwork: Option<&'static ReplayMapArtwork>,
        capture: Option<DemoInfo>,
    ) -> (Self, Option<MatchRecord>) {
        let mut replay = replay.into_parts();
        let mut prepared = PreparedMatch::new(&mut replay, capture);
        let clock = prepared.clock;
        let roster = prepared.roster;
        let Some(mut inventories) = replay.inventories.take() else {
            unreachable!("the dashboard plan requests inventories");
        };
        let bounds = replay.bounds;
        if let Some(gameplay) = Gameplay::from_game_version(replay.game_version) {
            order_shop_items(&mut inventories, gameplay);
        }
        let time = MatchTime {
            start: bounds.first_tick,
            victory: bounds.victory_tick,
            tick_interval_seconds: clock.interval_seconds(),
        };
        let (events, transcript) = events::collect(
            bounds,
            replay.world_objectives.as_ref(),
            artwork,
            replay.transcript.unwrap_or_default(),
        );
        let formations = replay
            .spatial
            .as_ref()
            .map(|map| proximity::Formation::build(map, &clock, &roster, artwork));
        let hero_states = Arc::new(prepared.hero_states);
        let spatial = replay.spatial.map(Arc::new);
        if let Some(map) = &spatial {
            prepared.statistics.attach_positions(
                Arc::clone(map),
                Arc::clone(&hero_states),
                &roster,
            );
        }
        let map = spatial.zip(artwork).and_then(|(map, artwork)| {
            MatchMap::new(map, replay.world_objectives, artwork, &clock)
        });
        let viewer = Self {
            game_version: replay.game_version,
            #[cfg(test)]
            match_id: replay.match_id,
            winner: bounds.winner,
            time,
            time_marks: clock_marks(&clock, time),
            statistics: prepared.statistics,
            formations,
            map,
            events,
            transcript,
            artwork,
            window_clock: WindowClock::new(time, clock.pauses()),
            clock,
            hero_states,
            inventories,
            roster,
        };
        (viewer, prepared.record)
    }

    pub(super) fn player_name(&self, slot: LobbyPlayerSlot) -> std::borrow::Cow<'_, str> {
        self.named_player(slot).map_or_else(
            || unnamed_player(slot).into(),
            |entry| entry.name.as_str().into(),
        )
    }

    pub(super) fn named_player(&self, slot: LobbyPlayerSlot) -> Option<&NamedPlayer> {
        self.roster
            .binary_search_by_key(&slot, |row| row.player.lobby_player_slot)
            .ok()
            .map(|index| &self.roster[index])
    }

    pub(super) fn elapsed_seconds(&self, tick: GameTick) -> u64 {
        clock_seconds(&self.clock, tick)
    }

    pub(super) fn is_paused_at(&self, tick: GameTick) -> bool {
        self.clock.is_paused_at(tick)
    }

    pub(super) fn clock(&self) -> &MatchClock {
        &self.clock
    }

    pub(super) fn hero_at(&self, slot: LobbyPlayerSlot, tick: GameTick) -> Option<HeroFrame> {
        self.hero_states.at(slot, tick)
    }

    #[cfg(test)]
    pub(super) fn hero_states(&self) -> &HeroStates {
        &self.hero_states
    }

    pub(super) fn snapshot(&self, tick: GameTick) -> Snapshot {
        let tick = self.time.clamp(tick);
        let score = |scope| Score {
            hero_damage: self
                .statistics
                .series(scope, Statistic::HeroDamage)
                .value_at(tick),
            hero_healing: self
                .statistics
                .series(scope, Statistic::HeroHealing)
                .value_at(tick),
            kills: self
                .statistics
                .series(scope, Statistic::Kills)
                .value_at(tick),
            deaths: self
                .statistics
                .series(scope, Statistic::Deaths)
                .value_at(tick),
            assists: self
                .statistics
                .series(scope, Statistic::Assists)
                .value_at(tick),
            net_worth: self
                .statistics
                .series(scope, Statistic::NetWorth)
                .value_at(tick),
        };
        let game_time = self.clock.game_time_at(tick);
        Snapshot {
            tick,
            teams: MatchTeam::ALL.map(|team| score(Scope::Team(team))),
            players: self
                .roster
                .iter()
                .map(|entry| {
                    let slot = entry.player.lobby_player_slot;
                    PlayerSnapshot {
                        score: score(Scope::Player(slot)),
                        card: CardReading::new(
                            entry.portraits,
                            self.hero_at(slot, tick),
                            self.hero_states.cooldowns(slot, tick),
                            self.inventories.slots_at(entry.player, tick),
                            game_time,
                        ),
                    }
                })
                .collect(),
        }
    }
}

pub(super) struct NamedPlayer {
    pub(super) player: Player,
    pub(super) name: String,
    pub(super) hero: Option<&'static Hero>,
    pub(super) original_lane: Option<Lane>,
    pub(super) portraits: PlayerPortraits,
}

impl NamedPlayer {
    fn new(row: &RosterPlayer, gameplay: Option<&Gameplay>, hero_states: &HeroStates) -> Self {
        let hero = row.hero_id.and_then(|id| gameplay?.hero(id));
        let name = row
            .display_name
            .clone()
            .unwrap_or_else(|| unnamed_player(row.player.lobby_player_slot));
        Self {
            player: row.player,
            name,
            hero,
            portraits: hero.zip(gameplay).map_or_default(|(hero, game)| {
                PlayerPortraits::new(hero.id(), game.low_health_rule(hero.id()))
            }),
            original_lane: hero_states.original_lane(row.player.lobby_player_slot),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ReplayPosition {
    pub(super) tick: GameTick,
    pub(super) subtick: f64,
}

impl From<GameTick> for ReplayPosition {
    fn from(tick: GameTick) -> Self {
        Self { tick, subtick: 0.0 }
    }
}

#[derive(Clone, Copy)]
pub(super) struct MatchTime {
    pub(super) start: GameTick,
    pub(super) victory: GameTick,
    tick_interval_seconds: f32,
}

impl MatchTime {
    pub(super) fn from_millis(duration_ms: u32) -> Self {
        Self {
            start: GameTick(0),
            victory: GameTick(duration_ms),
            tick_interval_seconds: 0.001,
        }
    }

    pub(super) fn tick_seconds(self) -> f64 {
        f64::from(self.tick_interval_seconds)
    }

    #[cfg(test)]
    pub(super) const fn test_span(victory: GameTick) -> Self {
        Self {
            start: GameTick(0),
            victory,
            tick_interval_seconds: 0.015_625,
        }
    }

    pub(super) fn clamp(self, tick: GameTick) -> GameTick {
        tick.clamp(self.start, self.victory)
    }

    pub(super) fn fraction(self, tick: GameTick) -> f64 {
        let offset = self.clamp(tick).0 - self.start.0;
        f64::from(offset) / f64::from((self.victory.0 - self.start.0).max(1))
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "elapsed ticks are clamped to the unsigned match span"
    )]
    pub(super) fn elapsed_position(
        self,
        start: ReplayPosition,
        elapsed: Duration,
    ) -> ReplayPosition {
        let limit = f64::from(self.victory.0 - start.tick.0);
        let offset = (start.subtick
            + elapsed.as_secs_f64() / f64::from(self.tick_interval_seconds))
        .clamp(0., limit);
        let ticks = offset.floor();
        ReplayPosition {
            tick: GameTick(start.tick.0 + ticks as u32),
            subtick: offset - ticks,
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the clamped fraction maps into the unsigned tick interval"
    )]
    pub(super) fn tick_at_fraction(self, fraction: f64) -> GameTick {
        let span = f64::from(self.victory.0 - self.start.0);
        GameTick(self.start.0 + (fraction.clamp(0.0, 1.0) * span).round() as u32)
    }

    pub(super) fn step(self, tick: GameTick, offset_ticks: i64) -> GameTick {
        let stepped = i64::from(tick.0)
            .saturating_add(offset_ticks)
            .clamp(i64::from(self.start.0), i64::from(self.victory.0));
        u32::try_from(stepped).map_or(self.start, GameTick)
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the positive recorded interval gives a whole-tick offset"
    )]
    pub(super) fn ticks_for_seconds(self, seconds: u32) -> u32 {
        (f64::from(seconds) / self.tick_seconds()).round() as u32
    }
}

pub(super) struct Snapshot {
    pub(super) tick: GameTick,
    pub(super) teams: [Score; 2],
    pub(super) players: Vec<PlayerSnapshot>,
}

pub(super) struct PlayerSnapshot {
    pub(super) score: Score,
    pub(super) card: CardReading,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Score {
    pub(super) kills: Option<u64>,
    pub(super) deaths: Option<u64>,
    pub(super) assists: Option<u64>,
    pub(super) net_worth: Option<u64>,
    pub(super) hero_damage: Option<u64>,
    pub(super) hero_healing: Option<u64>,
}

impl Score {
    pub(super) fn sum(scores: impl Iterator<Item = Self>) -> Self {
        let add = |a: Option<u64>, b| a.zip(b).map(|(a, b)| a + b);
        scores
            .reduce(|a, b| Self {
                kills: add(a.kills, b.kills),
                deaths: add(a.deaths, b.deaths),
                assists: add(a.assists, b.assists),
                net_worth: add(a.net_worth, b.net_worth),
                hero_damage: add(a.hero_damage, b.hero_damage),
                hero_healing: add(a.hero_healing, b.hero_healing),
            })
            .unwrap_or_default()
    }
}

pub(crate) const fn team_name(team: MatchTeam) -> &'static str {
    match team {
        MatchTeam::Amber => "Amber Hand",
        MatchTeam::Sapphire => "Sapphire Flame",
    }
}

pub(super) fn countdown_seconds(remaining: f32) -> f32 {
    remaining.ceil()
}

fn order_shop_items(inventories: &mut Inventories, gameplay: &Gameplay) {
    let tiers: HashMap<_, _> = gameplay
        .definitions()
        .filter_map(|item| {
            Some((
                StringToken::from_name(item.name().source_name()),
                item.item_tier()?.level()?,
            ))
        })
        .collect();
    inventories.order_by_tier(|id| tiers.get(&id).copied());
}

fn clock_marks(clock: &MatchClock, time: MatchTime) -> Arc<[(GameTick, u64)]> {
    clock_ticks(clock, time.start, time.victory, CLOCK_MARK_INTERVAL)
        .map(|(tick, seconds)| (tick, seconds / 60))
        .collect()
}

fn clock_ticks(
    clock: &MatchClock,
    start: GameTick,
    victory: GameTick,
    interval: u64,
) -> impl Iterator<Item = (GameTick, u64)> {
    let first = clock_seconds(clock, start).div_ceil(interval);
    let last = clock_seconds(clock, victory) / interval;
    (first..=last).map(move |index| {
        let seconds = index * interval;
        let mut low = start.0;
        let mut high = victory.0;
        while low < high {
            let mid = low.midpoint(high);
            if clock_seconds(clock, GameTick(mid)) < seconds {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        (GameTick(low), seconds)
    })
}

fn clock_seconds(clock: &MatchClock, tick: GameTick) -> u64 {
    Duration::try_from_secs_f32(clock.seconds_at(tick).max(0.0))
        .map_or(0, |duration| duration.as_secs())
}

fn unnamed_player(slot: LobbyPlayerSlot) -> String {
    format!("Slot {slot}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_fraction_preserves_the_absolute_match_bounds() {
        let time = MatchTime {
            start: GameTick(15_357),
            victory: GameTick(256_485),
            tick_interval_seconds: 0.015_625,
        };
        assert_eq!(time.tick_at_fraction(-0.5), time.start);
        assert_eq!(time.tick_at_fraction(1.5), time.victory);
        let tick = GameTick(88_817);
        assert_eq!(time.tick_at_fraction(time.fraction(tick)), tick);
        assert_eq!(time.ticks_for_seconds(1), 64);
        assert_eq!(time.step(GameTick(20_000), -64_000), time.start);
        assert_eq!(time.step(time.victory, 1), time.victory);
        assert_eq!(time.step(GameTick(20_000), i64::MAX), time.victory);
        assert_eq!(time.step(GameTick(20_000), -5), GameTick(19_995));
        assert_eq!(time.ticks_for_seconds(10), 640);
    }
}
