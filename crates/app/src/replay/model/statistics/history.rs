use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use soular_analysis::{
    GameTick, HeroStates, LobbyPlayerSlot, MatchEvent, MatchEventKind, MatchTeam, Player,
    PlayerMetric, ReplayMap, ReplayParts,
};
use soular_game_data::METERS_PER_WORLD_UNIT;

use super::cohesion::Cohesion;
use super::{MILLIMETERS_PER_METER, Rate, Scope, Source, Statistic};
use crate::replay::model::NamedPlayer;
use crate::replay::model::step_history::StepHistory;

static EMPTY: StepHistory<u64> = StepHistory::new();

#[derive(Default)]
pub(in crate::replay) struct Statistics {
    cohesion: Option<Cohesion>,
    histories: BTreeMap<Statistic, BySubject<u64>>,
    rates: BTreeMap<Statistic, BySubject<Rate>>,
}

impl Statistics {
    pub(in crate::replay) fn from_replay(
        replay: &ReplayParts,
        roster: &[NamedPlayer],
        heroes: &HeroStates,
    ) -> Self {
        let (Some(team_net_worth), Some(player_net_worth)) =
            (&replay.team_net_worth, &replay.player_net_worth)
        else {
            unreachable!("the replay plan asks for team and player souls");
        };
        let mut statistics = Self::default();
        let start = replay.bounds.first_tick;
        let worth = statistics.history(Statistic::NetWorth);
        for change in team_net_worth {
            for team in MatchTeam::ALL {
                worth.teams[team.index()].record(change.tick, change.total(team));
            }
        }
        for change in player_net_worth {
            worth
                .player(change.player.lobby_player_slot)
                .record(change.tick, change.net_worth.map(u64::from));
        }
        for &statistic in Statistic::ALL {
            let Source::PlayerMetric(metric) = statistic.definition().source else {
                continue;
            };
            let history = statistics.history(statistic);
            history.start_counting(start, roster);
            for change in &replay.player_series[&metric] {
                history.add(change.tick, change.subject, change.amount);
            }
        }
        if let Some(map) = &replay.spatial {
            let distance = statistics.history(Statistic::DistanceTraveled);
            distance.start_counting(start, roster);
            for travel in map.player_travel() {
                distance
                    .player(travel.player.lobby_player_slot)
                    .record(travel.tick, Some(millimeters(travel.distance_units)));
            }
        }
        statistics.record_counters(replay, roster, heroes);
        if let Some(events) = &replay.transcript {
            statistics.record_transcript(start, roster, events);
        }
        for &statistic in Statistic::ALL {
            if matches!(
                statistic.definition().source,
                Source::Movement
                    | Source::PublishedTotal
                    | Source::PlayerMetric(_)
                    | Source::Gauge
                    | Source::Pickup
            ) {
                statistics.history(statistic).sum_teams(roster);
            }
        }
        statistics.record_parry_rate(replay, roster);
        for history in statistics.histories.values_mut() {
            for series in history.teams.iter_mut().chain(history.players.values_mut()) {
                series.samples.shrink_to_fit();
            }
        }
        statistics
    }

    pub(in crate::replay::model) fn attach_positions(
        &mut self,
        map: Arc<ReplayMap>,
        heroes: Arc<HeroStates>,
        roster: &[NamedPlayer],
    ) {
        self.cohesion = Some(Cohesion::new(map, heroes, roster));
    }

    pub(in crate::replay) fn series(
        &self,
        scope: Scope,
        statistic: Statistic,
    ) -> &StepHistory<u64> {
        if let (Statistic::TeamCohesion, Scope::Team(team), Some(source)) =
            (statistic, scope, &self.cohesion)
        {
            return source.team(team);
        }
        let Some(history) = self.histories.get(&statistic) else {
            return &EMPTY;
        };
        match scope {
            Scope::Team(team) => &history.teams[team.index()],
            Scope::Player(slot) => history.players.get(&slot).unwrap_or(&EMPTY),
        }
    }

    pub(in crate::replay::model) fn incoming_melee_attacks(
        &self,
        slot: LobbyPlayerSlot,
        tick: GameTick,
    ) -> Option<u64> {
        self.rates(Scope::Player(slot), Statistic::ParryRate)?
            .value_at(tick)
            .map(|rate| rate.attempts)
    }

    pub(super) fn rates(&self, scope: Scope, statistic: Statistic) -> Option<&StepHistory<Rate>> {
        let rates = self.rates.get(&statistic)?;
        match scope {
            Scope::Player(slot) => rates.players.get(&slot),
            Scope::Team(team) => Some(&rates.teams[team.index()]),
        }
    }

    pub(super) fn selected_rates(
        &self,
        team: MatchTeam,
        statistic: Statistic,
        players: Option<&[LobbyPlayerSlot]>,
    ) -> Option<Cow<'_, StepHistory<Rate>>> {
        let rates = self.rates.get(&statistic)?;
        Some(match players {
            None => Cow::Borrowed(&rates.teams[team.index()]),
            Some([slot]) => Cow::Borrowed(rates.players.get(slot)?),
            Some(slots) => Cow::Owned(rates.combined(slots.iter().copied())),
        })
    }

    fn record_counters(
        &mut self,
        replay: &ReplayParts,
        roster: &[NamedPlayer],
        heroes: &HeroStates,
    ) {
        if let Some(counters) = &replay.player_counters {
            for player in roster {
                let slot = player.player.lobby_player_slot;
                for &(tick, totals) in counters.changes(slot) {
                    for (statistic, value) in [
                        (Statistic::HeroDamage, totals.hero_damage),
                        (Statistic::HeroHealing, totals.hero_healing),
                        (Statistic::ObjectiveDamage, totals.objective_damage),
                        (Statistic::LastHits, totals.last_hits),
                    ] {
                        self.history(statistic)
                            .player(slot)
                            .record(tick, value.map(u64::from));
                    }
                }
            }
        }
        for player in roster {
            let slot = player.player.lobby_player_slot;
            for &(tick, frame) in heroes.changes(slot) {
                let health = frame.map(|frame| frame.spectator_health);
                for (statistic, value) in [
                    (
                        Statistic::CurrentHealth,
                        health.map(|health| u64::from(health.current)),
                    ),
                    (
                        Statistic::MaximumHealth,
                        health
                            .and_then(|health| health.maximum)
                            .map(|maximum| u64::from(maximum.get())),
                    ),
                ] {
                    self.history(statistic).player(slot).record(tick, value);
                }
            }
        }
    }

    fn record_parry_rate(&mut self, replay: &ReplayParts, roster: &[NamedPlayer]) {
        let mut incoming = BySubject::default();
        incoming.start_counting(replay.bounds.first_tick, roster);
        for contact in &replay.player_series[&PlayerMetric::IncomingMeleeAttacks] {
            incoming.add(contact.tick, contact.subject, contact.amount);
        }
        let mut parries = BySubject::default();
        for (slot, contacts) in incoming.players {
            let successes = self.series(Scope::Player(slot), Statistic::MeleeParries);
            parries.players.insert(
                slot,
                StepHistory::combine(
                    Some(&successes.samples),
                    Some(&contacts.samples),
                    |successes, attempts| {
                        Some(Rate {
                            successes,
                            attempts,
                        })
                    },
                ),
            );
        }
        self.record_rate(Statistic::ParryRate, parries, roster);
    }

    fn record_rate(
        &mut self,
        statistic: Statistic,
        mut rates: BySubject<Rate>,
        roster: &[NamedPlayer],
    ) {
        rates.sum_teams(roster);
        self.histories.insert(
            statistic,
            BySubject {
                teams: rates.teams.each_ref().map(StepHistory::percentages),
                players: rates
                    .players
                    .iter()
                    .map(|(&slot, series)| (slot, series.percentages()))
                    .collect(),
            },
        );
        self.rates.insert(statistic, rates);
    }

    pub(super) fn combined(
        &self,
        slots: &[LobbyPlayerSlot],
        statistic: Statistic,
    ) -> StepHistory<u64> {
        if statistic == Statistic::TeamCohesion {
            return self
                .cohesion
                .as_ref()
                .map_or_else(StepHistory::new, |source| source.selected(slots));
        }
        if let Some(rates) = self.rates.get(&statistic) {
            return rates.combined(slots.iter().copied()).percentages();
        }
        StepHistory::sum(
            slots
                .iter()
                .map(|&slot| self.series(Scope::Player(slot), statistic)),
        )
    }

    fn history(&mut self, statistic: Statistic) -> &mut BySubject<u64> {
        self.histories.entry(statistic).or_default()
    }

    fn record_transcript(
        &mut self,
        start: GameTick,
        roster: &[NamedPlayer],
        events: &[MatchEvent],
    ) {
        for &statistic in Statistic::ALL {
            if matches!(statistic.definition().source, Source::Pickup) {
                self.history(statistic).start_counting(start, roster);
            }
        }
        self.history(Statistic::RiftsWon).start_counting(start, &[]);
        for event in events {
            let tick = event.tick;
            match event.kind {
                MatchEventKind::SoulBagPickedUp {
                    player: Some(player),
                    souls: Some(amount),
                } => self.history(Statistic::BagSouls).add(tick, player, amount),
                MatchEventKind::BridgeBuffPickedUp { player, .. } => {
                    self.history(Statistic::BridgeBuffs).add(tick, player, 1);
                }
                MatchEventKind::RejuvenatorClaimed {
                    player: Some(player),
                } => self.history(Statistic::Rejuvenators).add(tick, player, 1),
                MatchEventKind::RiftWon { team } => {
                    self.history(Statistic::RiftsWon).teams[team.index()].increment(tick, 1);
                }
                MatchEventKind::HeroKilled { .. }
                | MatchEventKind::RejuvenatorClaimed { player: None }
                | MatchEventKind::SoulBagPickedUp { player: None, .. }
                | MatchEventKind::SoulBagPickedUp { souls: None, .. } => {}
            }
        }
    }
}

#[derive(Default)]
struct BySubject<T: Copy + PartialEq> {
    teams: [StepHistory<T>; 2],
    players: BTreeMap<LobbyPlayerSlot, StepHistory<T>>,
}

impl<T: Copy + PartialEq + std::iter::Sum> BySubject<T> {
    fn player(&mut self, slot: LobbyPlayerSlot) -> &mut StepHistory<T> {
        self.players.entry(slot).or_default()
    }

    fn combined(&self, slots: impl Iterator<Item = LobbyPlayerSlot>) -> StepHistory<T> {
        let empty = StepHistory::new();
        StepHistory::sum(slots.map(|slot| self.players.get(&slot).unwrap_or(&empty)))
    }

    fn sum_teams(&mut self, roster: &[NamedPlayer]) {
        for team in MatchTeam::ALL {
            self.teams[team.index()] = self.combined(
                roster
                    .iter()
                    .filter(|row| row.player.team == team)
                    .map(|row| row.player.lobby_player_slot),
            );
        }
    }
}

impl BySubject<u64> {
    fn start_counting(&mut self, start: GameTick, roster: &[NamedPlayer]) {
        for team in &mut self.teams {
            team.record(start, Some(0));
        }
        for row in roster {
            self.player(row.player.lobby_player_slot)
                .record(start, Some(0));
        }
    }

    fn add(&mut self, tick: GameTick, player: Player, amount: u32) {
        self.player(player.lobby_player_slot)
            .increment(tick, amount);
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "cumulative path lengths are nonnegative and rounded once to the nearest millimeter"
)]
pub(super) fn millimeters(units: f64) -> u64 {
    (units * METERS_PER_WORLD_UNIT * f64::from(MILLIMETERS_PER_METER)).round() as u64
}
