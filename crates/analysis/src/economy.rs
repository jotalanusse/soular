use std::collections::BTreeMap;

use crate::step_history::StepHistory;
use crate::{GameTick, LobbyPlayerSlot, MatchTeam, Player};

/// A published change to one player's net worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerNetWorth {
    pub tick: GameTick,
    pub player: Player,
    pub net_worth: Option<u32>,
}

/// The latest published net worth, totaled by match team.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamNetWorth {
    pub tick: GameTick,
    totals: [Option<u64>; 2],
}

impl TeamNetWorth {
    /// `None` when a player of the team has no value, or the team has no player.
    pub fn total(self, team: MatchTeam) -> Option<u64> {
        self.totals[team.index()]
    }
}

pub(crate) struct NetWorthCollector {
    roster: BTreeMap<LobbyPlayerSlot, (MatchTeam, Option<u32>)>,
    team_changes: Option<StepHistory<[Option<u64>; 2]>>,
    player_changes: Option<Vec<PlayerNetWorth>>,
    has_pending_change: bool,
}

impl NetWorthCollector {
    pub(crate) fn new(
        team_changes: Option<StepHistory<[Option<u64>; 2]>>,
        player_changes: Option<Vec<PlayerNetWorth>>,
    ) -> Self {
        Self {
            roster: BTreeMap::new(),
            team_changes,
            player_changes,
            has_pending_change: false,
        }
    }

    pub(crate) fn update(&mut self, tick: GameTick, player: Player, net_worth: i32) {
        let net_worth = u32::try_from(net_worth).ok();
        let value = (player.team, net_worth);
        if self.roster.insert(player.lobby_player_slot, value) != Some(value) {
            self.has_pending_change = true;
            if let Some(changes) = &mut self.player_changes
                && !changes.is_empty()
            {
                changes.push(PlayerNetWorth {
                    tick,
                    player,
                    net_worth,
                });
            }
        }
    }

    pub(crate) fn record(&mut self, tick: GameTick) {
        if let Some(changes) = &mut self.player_changes
            && changes.is_empty()
        {
            changes.extend(
                self.roster
                    .iter()
                    .map(|(&lobby_player_slot, &(team, net_worth))| PlayerNetWorth {
                        tick,
                        player: Player {
                            lobby_player_slot,
                            team,
                        },
                        net_worth,
                    }),
            );
        }
        let Some(changes) = &self.team_changes else {
            return;
        };
        if !self.has_pending_change && changes.latest().is_some() {
            return;
        }
        self.has_pending_change = false;
        let totals = MatchTeam::ALL.map(|team| self.total(team));
        let Some(changes) = &mut self.team_changes else {
            return;
        };
        changes.record(tick, totals);
    }

    pub(crate) fn finish(self) -> (Option<Vec<TeamNetWorth>>, Option<Vec<PlayerNetWorth>>) {
        let team_changes = self.team_changes.map(|changes| {
            changes
                .changes()
                .iter()
                .map(|&(tick, totals)| TeamNetWorth { tick, totals })
                .collect()
        });
        (team_changes, self.player_changes)
    }

    fn total(&self, team: MatchTeam) -> Option<u64> {
        let mut values = self
            .roster
            .values()
            .filter(|(side, _)| *side == team)
            .map(|(_, value)| value.map(u64::from))
            .peekable();
        values.peek()?;
        values.sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_team_total_needs_a_value_of_every_rostered_player_of_the_team() {
        let mut net_worth = NetWorthCollector::new(Some(StepHistory::default()), None);
        let player = |slot, team| Player {
            lobby_player_slot: LobbyPlayerSlot(slot),
            team,
        };
        for slot in 1..=5 {
            net_worth.update(GameTick(1), player(slot, MatchTeam::Amber), 100);
        }
        net_worth.update(GameTick(1), player(6, MatchTeam::Sapphire), -1);
        net_worth.update(GameTick(1), player(7, MatchTeam::Sapphire), 200);
        net_worth.record(GameTick(1));
        let (team_changes, _) = net_worth.finish();
        let totals = team_changes.unwrap_or_default();
        let last = totals.last();
        assert_eq!(
            last.map(|net_worth| net_worth.total(MatchTeam::Amber)),
            Some(Some(500))
        );
        assert_eq!(
            last.map(|net_worth| net_worth.total(MatchTeam::Sapphire)),
            Some(None)
        );
    }
}
