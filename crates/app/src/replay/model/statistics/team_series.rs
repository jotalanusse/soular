use std::borrow::Cow;

use soular_analysis::{LobbyPlayerSlot, MatchTeam};

use super::{Scope, Source, Statistic};
use crate::replay::model::PreparedReplay;
use crate::replay::model::step_history::StepHistory;
use crate::replay::selection::{Selection, team_slots};

pub(in crate::replay) struct SelectedTeamSeries<'a> {
    pub(in crate::replay) players: Option<Vec<LobbyPlayerSlot>>,
    pub(in crate::replay) values: Cow<'a, StepHistory<u64>>,
}

impl PreparedReplay {
    pub(in crate::replay) fn selected_team_series(
        &self,
        selection: &Selection,
        statistic: Statistic,
        team: MatchTeam,
    ) -> Option<SelectedTeamSeries<'_>> {
        if selection.is_focused(team.opponent()) {
            return None;
        }
        let full_team = || SelectedTeamSeries {
            players: None,
            values: Cow::Borrowed(self.statistics.series(Scope::Team(team), statistic)),
        };
        if selection.is_all()
            || selection.is_focused(team)
            || matches!(statistic.definition().source, Source::TeamEvent)
        {
            return Some(full_team());
        }
        let slots = team_slots(&self.roster, team);
        let selected: Vec<_> = slots
            .clone()
            .filter(|&slot| selection.picked(slot))
            .collect();
        let values = match selected.as_slice() {
            [] => return None,
            _ if selected.iter().copied().eq(slots) => return Some(full_team()),
            [slot] => Cow::Borrowed(self.statistics.series(Scope::Player(*slot), statistic)),
            _ => Cow::Owned(self.statistics.combined(&selected, statistic)),
        };
        Some(SelectedTeamSeries {
            players: Some(selected),
            values,
        })
    }

    pub(in crate::replay) fn difference(
        &self,
        selection: &Selection,
        statistic: Statistic,
        reference: MatchTeam,
    ) -> StepHistory<i64> {
        let [left, right] = [reference, reference.opponent()].map(|team| {
            self.selected_team_series(selection, statistic, team)
                .map(|series| series.values)
        });
        if statistic == Statistic::TeamCohesion && (left.is_none() || right.is_none()) {
            return StepHistory::new();
        }
        StepHistory::difference(left.as_deref(), right.as_deref())
    }
}
