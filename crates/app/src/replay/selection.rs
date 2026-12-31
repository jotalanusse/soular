use std::collections::BTreeSet;

use gpui_kit::Hsla;
use soular_analysis::{LobbyPlayerSlot, MatchTeam};

use super::model::NamedPlayer;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Selection {
    heroes: BTreeSet<LobbyPlayerSlot>,
    team: Option<MatchTeam>,
}

impl Selection {
    pub(super) fn toggle(&mut self, slot: LobbyPlayerSlot) {
        self.team = None;
        if !self.heroes.remove(&slot) {
            self.heroes.insert(slot);
        }
    }

    pub(super) fn focus_team(&mut self, roster: &[NamedPlayer], team: MatchTeam) {
        if self.is_focused(team) {
            *self = Self::default();
        } else {
            self.heroes = team_slots(roster, team).collect();
            self.team = (!self.heroes.is_empty()).then_some(team);
        }
    }

    pub(super) fn is_all(&self) -> bool {
        self.heroes.is_empty()
    }

    pub(super) fn picked(&self, slot: LobbyPlayerSlot) -> bool {
        self.heroes.contains(&slot)
    }

    pub(super) fn includes(&self, slot: LobbyPlayerSlot) -> bool {
        self.is_all() || self.picked(slot)
    }

    pub(super) fn emphasis(&self, slot: LobbyPlayerSlot) -> Emphasis {
        if self.includes(slot) {
            Emphasis::Full
        } else {
            Emphasis::Muted
        }
    }

    pub(super) fn focused_team(&self) -> Option<MatchTeam> {
        self.team
    }

    pub(super) fn is_focused(&self, team: MatchTeam) -> bool {
        self.team == Some(team)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Emphasis {
    Full,
    Muted,
}

impl Emphasis {
    pub(super) fn opacity(self) -> f32 {
        match self {
            Self::Full => 1.0,
            Self::Muted => crate::theme::opacity::MUTED,
        }
    }

    pub(super) fn tone(self) -> crate::artwork::Tone {
        match self {
            Self::Full => crate::artwork::Tone::Original,
            Self::Muted => crate::artwork::Tone::Grayscale,
        }
    }

    pub(super) fn color(self, color: Hsla) -> Hsla {
        match self {
            Self::Full => color,
            Self::Muted => color.grayscale(),
        }
    }
}

pub(super) fn team_slots(
    roster: &[NamedPlayer],
    team: MatchTeam,
) -> impl Iterator<Item = LobbyPlayerSlot> + Clone + '_ {
    roster
        .iter()
        .filter(move |row| row.player.team == team)
        .map(|row| row.player.lobby_player_slot)
}
