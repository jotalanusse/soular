use soular_analysis::{EntityIndex, MapPlayer, MatchClock, MatchTeam, ReplayMap, WorldPosition};
use soular_game_data::{METERS_PER_WORLD_UNIT, ReplayMapArtwork};

use super::NamedPlayer;
use crate::replay::lanes::group_by_lane;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Radius {
    Five,
    #[default]
    Fifteen,
    Twenty,
    TwentyFive,
    Thirty,
}

impl Radius {
    pub(crate) const ALL: [Self; 5] = [
        Self::Five,
        Self::Fifteen,
        Self::Twenty,
        Self::TwentyFive,
        Self::Thirty,
    ];

    pub(crate) const fn meters(self) -> u16 {
        match self {
            Self::Five => 5,
            Self::Fifteen => 15,
            Self::Twenty => 20,
            Self::TwentyFive => 25,
            Self::Thirty => 30,
        }
    }
}

pub(in crate::replay) struct Formation {
    pub(in crate::replay) members: Vec<usize>,
    pub(in crate::replay) links: Vec<Link>,
}

impl Formation {
    pub(in crate::replay) fn build(
        map: &ReplayMap,
        clock: &MatchClock,
        roster: &[NamedPlayer],
        artwork: Option<&ReplayMapArtwork>,
    ) -> [Self; 2] {
        let mut teams = MatchTeam::ALL.map(|team| {
            let lanes = group_by_lane(roster, artwork, team);
            Self::new(lanes.into_iter().flatten().collect())
        });
        let mut positions = vec![None; roster.len()];
        let mut tick = map.match_bounds().first_tick;
        for player in map.players_at(tick).unwrap_or_default() {
            update(
                &mut positions,
                roster,
                player.entity.entity_index,
                Some(&player),
            );
        }

        let thresholds = Radius::ALL.map(|radius| {
            let units = f64::from(radius.meters()) / METERS_PER_WORLD_UNIT;
            units * units
        });
        for (next, entity, player) in map.player_changes() {
            if next != tick {
                record(
                    &mut teams,
                    &positions,
                    clock.game_time_at(tick),
                    &thresholds,
                );
                tick = next;
            }
            update(&mut positions, roster, entity, player);
        }
        record(
            &mut teams,
            &positions,
            clock.game_time_at(tick),
            &thresholds,
        );
        teams
    }

    fn new(members: Vec<usize>) -> Self {
        let links = (0..members.len())
            .flat_map(|first| {
                (first + 1..members.len()).map(move |second| Link {
                    first,
                    second,
                    intervals: Default::default(),
                })
            })
            .collect();
        Self { members, links }
    }
}

pub(in crate::replay) struct Link {
    pub(in crate::replay) first: usize,
    pub(in crate::replay) second: usize,
    intervals: [Contacts; Radius::ALL.len()],
}

impl Link {
    pub(in crate::replay) fn seconds(&self, radius: Radius, now: f32, window_seconds: f32) -> f32 {
        let history = &self.intervals[radius as usize];
        history.total_at(now) - history.total_at(now - window_seconds)
    }
}

#[derive(Default)]
struct Contacts(Vec<Interval>);

impl Contacts {
    fn record(&mut self, now: f32, distance_squared: f64, threshold_squared: f64) {
        let previous = self.0.last_mut();
        if distance_squared <= threshold_squared {
            if previous
                .as_ref()
                .is_some_and(|interval| interval.end.is_none())
            {
                return;
            }
            let before = previous.map_or(0., |interval| interval.total_at(now));
            self.0.push(Interval {
                start: now,
                end: None,
                before,
            });
        } else if let Some(interval) = previous
            && interval.end.is_none()
        {
            interval.end = Some(now);
        }
    }

    fn total_at(&self, time: f32) -> f32 {
        let end = self.0.partition_point(|interval| interval.start < time);
        self.0[..end]
            .last()
            .map_or(0., |interval| interval.total_at(time))
    }
}

struct Interval {
    start: f32,
    end: Option<f32>,
    before: f32,
}

impl Interval {
    fn total_at(&self, time: f32) -> f32 {
        self.before + (self.end.map_or(time, |end| time.min(end)) - self.start)
    }
}

type Position = Option<(EntityIndex, WorldPosition)>;

fn update(
    positions: &mut [Position],
    roster: &[NamedPlayer],
    entity: EntityIndex,
    player: Option<&MapPlayer>,
) {
    if let Some(previous) = positions
        .iter_mut()
        .find(|entry| entry.is_some_and(|(index, _)| index == entity))
    {
        *previous = None;
    }
    if let Some(player) = player.filter(|player| player.is_alive)
        && let Some(index) = roster.iter().position(|row| row.player == player.player)
    {
        positions[index] = Some((entity, player.position));
    }
}

fn record(
    teams: &mut [Formation; 2],
    positions: &[Position],
    now: f32,
    thresholds: &[f64; Radius::ALL.len()],
) {
    for team in teams {
        for link in &mut team.links {
            let first = positions[team.members[link.first]];
            let second = positions[team.members[link.second]];
            let distance_squared = first
                .zip(second)
                .map_or(f64::INFINITY, |((_, a), (_, b))| a.distance_squared(b));
            for (intervals, &threshold) in link.intervals.iter_mut().zip(thresholds) {
                intervals.record(now, distance_squared, threshold);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_totals_include_the_radius_boundary_and_ignore_stopped_time() {
        let mut history = Contacts::default();
        for (time, distance_squared) in [
            (2., 25.),
            (4., 9.),
            (7., 26.),
            (7., 24.),
            (7., f64::INFINITY),
            (9., f64::NAN),
            (12., 5.),
        ] {
            history.record(time, distance_squared, 25.);
        }
        for (time, seconds) in [(20., 13_f32), (12., 5.), (7., 5.), (4., 2.), (0., 0.)] {
            assert_eq!(history.total_at(time).to_bits(), seconds.to_bits());
        }
    }
}
