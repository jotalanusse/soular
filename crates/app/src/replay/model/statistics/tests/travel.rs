use std::collections::BTreeMap;

use soular_analysis::{GameTick, LobbyPlayerSlot, MatchTeam, ReplayMap};
use soular_test_support::TestResult;

use super::{PreparedReplay, Scope, Selection, Statistic};
use crate::replay::charts::Plot;
use crate::replay::model::statistics::history::millimeters;

pub(super) fn reference(map: &ReplayMap) -> impl FnMut(GameTick) -> BTreeMap<LobbyPlayerSlot, u64> {
    let mut active = map
        .players_at(map.match_bounds().first_tick)
        .unwrap_or_default();
    let mut changes = map.player_changes().peekable();
    let mut lengths = BTreeMap::new();
    move |tick| {
        while let Some((_, index, current)) = changes.next_if(|(t, _, _)| *t <= tick) {
            let prior = active
                .iter()
                .position(|p| p.entity.entity_index == index)
                .map(|i| active.swap_remove(i));
            let Some(&current) = current else { continue };
            if current.is_alive {
                active.push(current);
            }
            if let Some(last) = prior
                && last.is_alive
                && last.entity == current.entity
                && last.player == current.player
                && last.hero == current.hero
                && last.interpolation_frame == current.interpolation_frame
            {
                let from = last.position;
                let to = current.position;
                let dx = f64::from(to.x_units) - f64::from(from.x_units);
                let dy = f64::from(to.y_units) - f64::from(from.y_units);
                let dz = f64::from(to.z_units) - f64::from(from.z_units);
                *lengths
                    .entry(current.player.lobby_player_slot)
                    .or_insert(0.0) += dx.hypot(dy).hypot(dz);
            }
        }
        lengths
            .iter()
            .map(|(&slot, &units)| (slot, millimeters(units)))
            .collect()
    }
}

pub(super) fn check_selection(prepared: &PreparedReplay) -> TestResult {
    let stat = Statistic::DistanceTraveled;
    let all = Plot::trend(prepared, &Selection::default(), stat);
    for (team, meters) in [(MatchTeam::Amber, 229_528), (MatchTeam::Sapphire, 209_558)] {
        assert_eq!(
            all.trend_value_at(team, prepared.time.victory),
            Some(meters)
        );
    }
    let mut selection = Selection::default();
    let pair = [LobbyPlayerSlot(5), LobbyPlayerSlot(6)];
    for slot in pair {
        selection.toggle(slot);
    }
    let from = prepared.time.start;
    let to = prepared.time.victory;
    let team = MatchTeam::Amber;
    let trend = Plot::trend(prepared, &selection, stat);
    let difference = Plot::difference(prepared, &selection, stat, &trend);
    let mm: u64 = pair
        .into_iter()
        .map(|slot| {
            prepared
                .statistics
                .series(Scope::Player(slot), stat)
                .value_at(to)
        })
        .sum::<Option<u64>>()
        .ok_or("missing player distance")?;
    let meters = i64::try_from((mm + 500) / 1000)?;
    assert!(meters > 0);
    assert_eq!(trend.trend_value_at(team, to), Some(meters));
    assert_eq!(trend.trend_value_at(team, from), Some(0));
    assert_eq!(trend.trend_value_at(team.opponent(), to), None);
    let signed = if prepared.winner == Some(team.opponent()) {
        -meters
    } else {
        meters
    };
    assert_eq!(difference.difference_value_at(to), Some(signed));
    Ok(())
}

#[test]
fn distances_convert_world_units_once_and_round_after_aggregation() {
    let unit = Statistic::DistanceTraveled.unit();
    assert_eq!(millimeters(100.), 2540);
    assert_eq!(unit.display_amount(499), 0);
    assert_eq!(unit.display_amount(500), 1);
    let short = millimeters(12.);
    assert_eq!(unit.display_amount(short), 0);
    assert_eq!(unit.display_amount(short + short), 1);
}
