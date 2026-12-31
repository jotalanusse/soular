use super::controls::HistoryLimit;
use crate::library::records::Appearance;
use crate::replay::Statistic;

pub(super) const METRICS: &[Statistic] = &[
    Statistic::Kills,
    Statistic::Deaths,
    Statistic::Assists,
    Statistic::HeroHealing,
    Statistic::HeroDamage,
    Statistic::NetWorth,
    Statistic::ObjectiveDamage,
    Statistic::LastHits,
    Statistic::DistanceTraveled,
    Statistic::LightMeleeHits,
    Statistic::HeavyMeleeHits,
    Statistic::MeleeParries,
    Statistic::TimesParried,
    Statistic::BagSouls,
    Statistic::GoldenStatueBuffs,
    Statistic::BridgeBuffs,
    Statistic::Rejuvenators,
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Reference {
    #[default]
    SameHero,
    AllHeroes,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Pace {
    #[default]
    TenMinutes,
    Match,
}

impl Pace {
    fn factor(self, elapsed_ms: u32) -> Option<f64> {
        const TEN_MINUTES_MS: f64 = 600_000.;
        match self {
            Self::TenMinutes if elapsed_ms == 0 => None,
            Self::TenMinutes => Some(TEN_MINUTES_MS / f64::from(elapsed_ms)),
            Self::Match => Some(1.),
        }
    }
}

impl Statistic {
    pub(super) fn improved(self, change: f64) -> bool {
        if matches!(self, Self::Deaths | Self::TimesParried) {
            change < 0.
        } else {
            change > 0.
        }
    }

    fn measure(self, game: &Appearance, pace: Pace) -> Option<f64> {
        Some(self.saved_player_amount(&game.score.values)? * pace.factor(game.game.duration_ms)?)
    }
}

pub(super) struct Comparison {
    pub(super) selected: Option<f64>,
    pub(super) mean: Option<f64>,
    pub(super) peak: f64,
}

impl Comparison {
    pub(super) fn new(
        metric: Statistic,
        game: &Appearance,
        earlier: &[&Appearance],
        pace: Pace,
    ) -> Self {
        let selected = metric.measure(game, pace);
        let mut peak = selected.unwrap_or_default();
        let mut sample_count = 0;
        let mut sum = 0.;
        for value in earlier
            .iter()
            .filter_map(|sample| metric.measure(sample, pace))
        {
            peak = peak.max(value);
            sample_count += 1_u32;
            sum += value;
        }
        Self {
            selected,
            mean: (sample_count > 0).then(|| sum / f64::from(sample_count)),
            peak,
        }
    }

    pub(super) fn change(&self) -> Option<f64> {
        let mean = self.mean?;
        if mean == 0. {
            return None;
        }
        Some((self.selected? - mean) / mean * 100.)
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "A bar spans a fraction from zero through one"
    )]
    pub(super) fn fraction(&self, value: f64) -> f32 {
        if self.peak == 0. {
            0.
        } else {
            (value / self.peak) as f32
        }
    }
}

pub(super) fn earlier_games<'a>(
    game: &Appearance,
    earlier: &'a [Appearance],
    reference: Reference,
    pace: Pace,
    limit: HistoryLimit,
) -> Vec<&'a Appearance> {
    let Some(start) = game.game.started_at else {
        return Vec::new();
    };
    earlier
        .iter()
        .filter(|sample| sample.game.started_at.is_some_and(|time| time < start))
        .filter(|sample| match reference {
            Reference::SameHero => {
                game.score.hero_id.is_some() && game.score.hero_id == sample.score.hero_id
            }
            Reference::AllHeroes => true,
        })
        .filter(|sample| pace.factor(sample.game.duration_ms).is_some())
        .take(limit.count())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use soular_analysis::{GameVersion, HeroId, MatchId, MatchTeam};

    use super::*;
    use crate::library::model::{PlayerValues, ReplayMap};
    use crate::library::records::{PlayerOutcome, SavedMatch, Score};

    #[test]
    fn fewer_deaths_and_times_parried_are_improvements() {
        for &metric in METRICS {
            let lower_is_better = matches!(metric, Statistic::Deaths | Statistic::TimesParried);
            assert_eq!(metric.improved(-10.), lower_is_better);
            assert_eq!(metric.improved(10.), !lower_is_better);
            assert!(!metric.improved(0.));
        }
    }

    fn appearance(id: u64, hero: u32, kills: Option<u64>, minutes: u32) -> Appearance {
        Appearance {
            game: SavedMatch {
                id: id.to_string(),
                match_id: MatchId(id),
                game_version: GameVersion(6819),
                map: ReplayMap::Midtown,
                sample_interval_seconds: NonZeroU32::new(10).unwrap(),
                winner: Some(MatchTeam::Amber),
                duration_ms: minutes * 60_000,
                tick_count: 0,
                server_name: None,
                build_number: None,
                started_at: Some(i64::try_from(id).unwrap() * 1_000),
                last_opened_at: None,
                view_count: 1,
            },
            score: Score {
                player_id: None,
                name: None,
                team: MatchTeam::Amber,
                hero_id: Some(HeroId(hero)),
                values: PlayerValues {
                    kills,
                    deaths: Some(0),
                    ..PlayerValues::default()
                },
            },
            outcome: PlayerOutcome::Win,
        }
    }

    #[test]
    fn a_baseline_only_uses_games_known_to_have_started_before_the_selected_match() {
        let mut target = appearance(3, 1, Some(9), 20);
        let mut candidates = [
            appearance(4, 1, Some(10), 20),
            appearance(2, 1, Some(8), 20),
            appearance(1, 1, Some(7), 20),
            appearance(5, 1, Some(6), 20),
        ];
        candidates[1].game.started_at = target.game.started_at;
        candidates[3].game.started_at = None;
        let sample = earlier_games(
            &target,
            &candidates,
            Reference::SameHero,
            Pace::Match,
            HistoryLimit::Ten,
        );
        assert_eq!(sample.len(), 1);
        assert_eq!(sample[0].game.match_id, MatchId(1));
        target.game.started_at = None;
        assert!(
            earlier_games(
                &target,
                &candidates,
                Reference::AllHeroes,
                Pace::Match,
                HistoryLimit::Ten
            )
            .is_empty()
        );
    }

    #[test]
    fn the_hero_filter_runs_before_each_history_limit() {
        let target = appearance(41, 1, Some(90), 20);
        let older = (1..=40)
            .rev()
            .map(|id| {
                let hero = if id % 2 == 0 { 1 } else { 2 };
                appearance(id, hero, Some(id), 10)
            })
            .collect::<Vec<_>>();
        for (limit, length, last) in [
            (HistoryLimit::Five, 5, 32),
            (HistoryLimit::Ten, 10, 22),
            (HistoryLimit::Fifteen, 15, 12),
            (HistoryLimit::All, 20, 2),
        ] {
            let same = earlier_games(&target, &older, Reference::SameHero, Pace::Match, limit);
            assert_eq!(same.len(), length);
            assert_eq!(same.last().unwrap().game.match_id, MatchId(last));
        }
        let all = earlier_games(
            &target,
            &older,
            Reference::AllHeroes,
            Pace::Match,
            HistoryLimit::Ten,
        );
        assert_eq!(all.last().unwrap().game.match_id, MatchId(31));
        assert_eq!(
            Comparison::new(Statistic::Kills, &target, &all, Pace::Match).mean,
            Some(35.5)
        );
    }

    #[test]
    fn distance_uses_unrounded_meters_for_both_paces_and_percentage_change() {
        let mut game = appearance(3, 1, None, 20);
        game.score.values.distance_mm = Some(2_500_004);
        let mut prior = appearance(2, 1, None, 10);
        prior.score.values.distance_mm = Some(500_000);
        let full = Comparison::new(Statistic::DistanceTraveled, &game, &[&prior], Pace::Match);
        assert_eq!(full.selected, Some(2500.004));
        let normalized = Comparison::new(
            Statistic::DistanceTraveled,
            &game,
            &[&prior],
            Pace::TenMinutes,
        );
        assert_eq!(normalized.selected, Some(1250.002));
        assert_eq!(normalized.mean, Some(500.));
        assert!((normalized.change().unwrap() - 150.0004).abs() < 1e-9);
    }

    #[test]
    fn rates_average_individual_games_and_keep_unknown_scores_separate_from_zero() {
        let target = appearance(5, 1, Some(8), 20);
        let earlier = [
            appearance(4, 1, Some(12), 20),
            appearance(3, 1, None, 20),
            appearance(2, 1, Some(10), 0),
            appearance(1, 1, Some(2), 5),
        ];
        let games = earlier_games(
            &target,
            &earlier,
            Reference::AllHeroes,
            Pace::TenMinutes,
            HistoryLimit::Ten,
        );
        assert_eq!(games.len(), 3);
        let kills = Comparison::new(Statistic::Kills, &target, &games, Pace::TenMinutes);
        assert_eq!((kills.selected, kills.mean), (Some(4.), Some(5.)));
        assert_eq!(kills.change(), Some(-20.));
        let deaths = Comparison::new(Statistic::Deaths, &target, &games, Pace::TenMinutes);
        assert_eq!(deaths.mean, Some(0.));
        assert_eq!(deaths.change(), None);
        assert!(deaths.fraction(0.).is_finite());
        let healing = Comparison::new(Statistic::HeroHealing, &target, &games, Pace::TenMinutes);
        assert_eq!(
            (healing.selected, healing.mean, healing.change()),
            (None, None, None)
        );
        let full = earlier_games(
            &target,
            &earlier,
            Reference::AllHeroes,
            Pace::Match,
            HistoryLimit::Ten,
        );
        assert_eq!(full.len(), 4);
        assert_eq!(
            Statistic::Kills.measure(&earlier[2], Pace::TenMinutes),
            None
        );
    }
}
