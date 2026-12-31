use std::collections::BTreeMap;
use std::fmt;

use soular_demo::ids::SteamId;

use crate::{GameTick, LobbyPlayerSlot};

/// Controller identity through victory. Missing and conflicting accounts stay unlinked.
#[derive(Default)]
pub struct PlayerIdentity {
    steam_id: Option<SteamId>,
    is_conflicted: bool,
    pub names: Vec<PlayerName>,
}

impl PlayerIdentity {
    /// The public individual account observed only on this lobby slot.
    pub fn steam_id(&self) -> Option<SteamId> {
        self.steam_id
    }

    fn unlink(&mut self) {
        self.steam_id = None;
        self.is_conflicted = true;
    }

    fn record_name(&mut self, tick: GameTick, name: &str) {
        if self.names.last().is_some_and(|last| last.name == name) {
            return;
        }
        if self.names.last().is_some_and(|last| last.tick == tick) {
            self.names.pop();
        }
        if self.names.last().is_none_or(|last| last.name != name) {
            self.names.push(PlayerName {
                tick,
                name: name.to_owned(),
            });
        }
    }
}

impl fmt::Debug for PlayerIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PlayerIdentity")
            .finish_non_exhaustive()
    }
}

#[derive(PartialEq, Eq)]
pub struct PlayerName {
    pub tick: GameTick,
    pub name: String,
}

impl fmt::Debug for PlayerName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PlayerName")
            .field("tick", &self.tick)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
pub(super) struct IdentityCollector {
    pub(super) slots: BTreeMap<LobbyPlayerSlot, PlayerIdentity>,
    owners: BTreeMap<SteamId, LobbyPlayerSlot>,
}

impl IdentityCollector {
    pub(super) fn record(
        &mut self,
        slot: LobbyPlayerSlot,
        tick: GameTick,
        steam_id: Option<SteamId>,
        name: Option<&str>,
    ) {
        let identity = self.slots.entry(slot).or_default();
        if let Some(name) = name {
            identity.record_name(tick, name);
        }
        let Some(id) = steam_id else {
            return;
        };
        if identity.steam_id == Some(id) {
            return;
        }
        let owner = *self.owners.entry(id).or_insert(slot);
        if owner != slot {
            identity.unlink();
            if let Some(other) = self.slots.get_mut(&owner) {
                other.unlink();
            }
        } else if identity.steam_id.is_some() {
            identity.unlink();
        } else if !identity.is_conflicted {
            identity.steam_id = Some(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lobby_slot_keeps_only_name_changes_and_the_last_value_per_tick() {
        let mut collector = IdentityCollector::default();
        let slot = LobbyPlayerSlot(1);
        let mut observe = |tick, name| collector.record(slot, GameTick(tick), None, name);
        observe(1, Some("first"));
        observe(2, Some("first"));
        observe(3, None);
        observe(4, Some("temporary"));
        observe(4, Some("first"));
        observe(5, Some("second"));
        observe(6, Some("first"));
        let history: Vec<_> = collector.slots[&slot]
            .names
            .iter()
            .map(|name| (name.tick.0, name.name.as_str()))
            .collect();
        assert_eq!(history, [(1, "first"), (5, "second"), (6, "first")]);
    }

    #[test]
    fn missing_ids_can_resolve_but_conflicting_accounts_and_reused_ids_do_not_link() {
        let mut collector = IdentityCollector::default();
        let slot = LobbyPlayerSlot(0);
        let other = LobbyPlayerSlot(1);
        collector.record(slot, GameTick(1), None, Some("alias"));
        assert!(collector.slots[&slot].steam_id().is_none());
        let account = Some(SteamId(123));
        collector.record(slot, GameTick(2), account, None);
        collector.record(slot, GameTick(3), None, None);
        assert_eq!(collector.slots[&slot].steam_id(), account);
        let debug = format!("{:?}", collector.slots);
        assert!(!debug.contains("123") && !debug.contains("alias"));
        collector.record(slot, GameTick(4), Some(SteamId(456)), None);
        collector.record(slot, GameTick(5), account, None);
        assert!(collector.slots[&slot].steam_id().is_none());
        collector.record(other, GameTick(6), account, None);
        assert!(collector.slots[&other].steam_id().is_none());
    }
}
