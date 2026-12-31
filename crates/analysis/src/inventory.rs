use std::collections::BTreeMap;

use soular_demo::entities::{Changes, Entities, EntityChangeKind, EntityView, FieldPath, Schema};
use soular_demo::ids::{ClassId, StringToken};
use soular_schemas::{Family, ViewSet, with_view_set};

use crate::source::{CONTROLLER_CLASS, player};
use crate::step_history::StepHistory;
use crate::{AnalysisError, GameTick, GameVersion, LobbyPlayerSlot, MatchTeam, Player, Team};

/// The number of item slots per player, including locked slots.
pub const ITEM_SLOT_COUNT: usize = 12;
const EARNED_SLOTS: [u16; 3] = [
    soular_types::type_set_constant!(EFlexSlotTypes_t::EFlexSlot_Slot02),
    soular_types::type_set_constant!(EFlexSlotTypes_t::EFlexSlot_Slot03),
    soular_types::type_set_constant!(EFlexSlotTypes_t::EFlexSlot_Slot04),
];
const BASE_ITEM_SLOTS: usize = ITEM_SLOT_COUNT - EARNED_SLOTS.len();
pub(super) const TEAM_CLASS: &str = soular_schemas::shared::family::CCitadelTeam::NAME;
const UPGRADES: &str = "m_PlayerDataGlobal.m_vecUpgrades";
const FLEX_SLOTS: &str = "m_nFlexSlotsUnlocked";

/// A slot as of a replay tick. An available, unoccupied slot is [`Self::Empty`]. Missing evidence yields [`Self::Unavailable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InventorySlot {
    Item(StringToken),
    Empty,
    Locked,
    Unavailable,
}

/// Item histories by lobby slot and unlocked capacity by team.
#[derive(Debug, Default)]
pub struct Inventories {
    players: BTreeMap<LobbyPlayerSlot, StepHistory<Box<[StringToken]>>>,
    teams: [StepHistory<u16>; 2],
}

impl Inventories {
    /// Reorders each recorded inventory in place by ascending tier. Unknown tiers sort first.
    pub fn order_by_tier(&mut self, tier: impl Fn(StringToken) -> Option<u8>) {
        for items in self.players.values_mut().flat_map(StepHistory::values_mut) {
            items.sort_by_key(|id| tier(*id));
        }
    }

    /// Complete item lists at each change, in tick order.
    pub fn item_changes(&self, player: LobbyPlayerSlot) -> &[(GameTick, Box<[StringToken]>)] {
        self.players
            .get(&player)
            .map_or_default(StepHistory::changes)
    }

    /// The items held at `tick`, or `None` before the first reading.
    pub fn items_at(&self, player: LobbyPlayerSlot, tick: GameTick) -> Option<&[StringToken]> {
        self.players.get(&player)?.at(tick).map(AsRef::as_ref)
    }

    /// The number of slots available to each player on this team, or `None` before the team's first reading.
    pub fn capacity_at(&self, team: MatchTeam, tick: GameTick) -> Option<usize> {
        let mask = self.teams[team.index()].at(tick)?;
        Some(
            BASE_ITEM_SLOTS
                + EARNED_SLOTS
                    .iter()
                    .filter(|flag| *mask & **flag != 0)
                    .count(),
        )
    }

    /// Occupancy and lock state for each slot at `tick`.
    pub fn slots_at(&self, player: Player, tick: GameTick) -> [InventorySlot; ITEM_SLOT_COUNT] {
        let items = self.items_at(player.lobby_player_slot, tick);
        let mask = self.teams[player.team.index()].at(tick);
        std::array::from_fn(|index| {
            if let Some(item) = items.and_then(|items| items.get(index)) {
                InventorySlot::Item(*item)
            } else if index >= BASE_ITEM_SLOTS
                && mask.is_some_and(|value| value & EARNED_SLOTS[index - BASE_ITEM_SLOTS] == 0)
            {
                InventorySlot::Locked
            } else if items.is_some() && (index < BASE_ITEM_SLOTS || mask.is_some()) {
                InventorySlot::Empty
            } else {
                InventorySlot::Unavailable
            }
        })
    }
}

pub(super) struct InventoryCollector {
    pub(super) history: Inventories,
    controller: ClassId,
    team: ClassId,
    controller_fields: [FieldPath; 3],
    team_fields: [FieldPath; 2],
    read_items: ReadItems,
    read_team: fn(EntityView<'_>) -> Option<(MatchTeam, u16)>,
}

impl InventoryCollector {
    pub(super) fn new(schema: &Schema, build: GameVersion) -> Result<Self, AnalysisError> {
        let views = ViewSet::from_game_version(build).ok_or(AnalysisError::MissingViewSet {
            game_version: build,
        })?;
        let class = |name| {
            schema
                .class_by_name(name)
                .map(|class| class.class_id)
                .ok_or(AnalysisError::MissingClass { name })
        };
        let path = |class_name, field_name| {
            schema
                .field_key(class_name, field_name)
                .map(|key| key.path())
                .map_err(|source| AnalysisError::MissingField {
                    class_name,
                    field_name,
                    source,
                })
        };
        let (read_items, read_team): (ReadItems, fn(EntityView<'_>) -> _) = with_view_set!(views, v => (
            |entity| {
                let controller = v::CCitadelPlayerController::from_entity(entity)?;
                let owner = player(controller.m_unLobbyPlayerSlot().0, controller.m_iTeamNum())?;
                Some((owner, controller.m_PlayerDataGlobal().m_vecUpgrades().iter().collect()))
            },
            |entity| {
                let team = v::CCitadelTeam::from_entity(entity)?;
                Some((MatchTeam::from_team(Team(u32::from(team.m_iTeamNum())))?, team.m_nFlexSlotsUnlocked().0))
            },
        ));
        Ok(Self {
            history: Inventories::default(),
            controller: class(CONTROLLER_CLASS)?,
            team: class(TEAM_CLASS)?,
            controller_fields: [
                path(CONTROLLER_CLASS, UPGRADES)?,
                path(CONTROLLER_CLASS, "m_unLobbyPlayerSlot")?,
                path(CONTROLLER_CLASS, "m_iTeamNum")?,
            ],
            team_fields: [
                path(TEAM_CLASS, FLEX_SLOTS)?,
                path(TEAM_CLASS, "m_iTeamNum")?,
            ],
            read_items,
            read_team,
        })
    }

    pub(super) fn collect(&mut self, tick: GameTick, entities: &Entities, changes: Changes<'_>) {
        for change in changes {
            let class = change.class_id();
            let fields = if class == self.controller {
                self.controller_fields.as_slice()
            } else if class == self.team {
                self.team_fields.as_slice()
            } else {
                continue;
            };
            if change.kind() == EntityChangeKind::Updated
                && !change.paths().iter().any(|path| {
                    fields
                        .iter()
                        .any(|field| path.starts_with(field) || field.starts_with(path))
                })
            {
                continue;
            }
            let Some(entity) = entities
                .get(change.entity_index())
                .filter(EntityView::is_visible)
            else {
                continue;
            };
            if class == self.controller {
                if let Some((owner, items)) = (self.read_items)(entity) {
                    self.history
                        .players
                        .entry(owner.lobby_player_slot)
                        .or_default()
                        .record(tick, items);
                }
            } else if let Some((side, mask)) = (self.read_team)(entity) {
                self.history.teams[side.index()].record(tick, mask);
            }
        }
    }
}

type ReadItems = fn(EntityView<'_>) -> Option<(Player, Box<[StringToken]>)>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flex_award_opens_its_published_slot_for_its_own_team() {
        let amber = Player {
            lobby_player_slot: LobbyPlayerSlot(1),
            team: MatchTeam::Amber,
        };
        let sapphire = Player {
            lobby_player_slot: LobbyPlayerSlot(2),
            team: MatchTeam::Sapphire,
        };
        let mut history = Inventories::default();
        for player in [amber, sapphire] {
            history
                .players
                .entry(player.lobby_player_slot)
                .or_default()
                .record(GameTick(1), Box::default());
            history.teams[player.team.index()].record(GameTick(1), 0);
        }
        history.teams[amber.team.index()].record(GameTick(10), 4);
        let locked = InventorySlot::Locked;
        let open = InventorySlot::Empty;
        assert_eq!(
            history.slots_at(amber, GameTick(10))[8..],
            [open, locked, open, locked]
        );
        assert_eq!(
            history.slots_at(amber, GameTick(9))[8..],
            [open, locked, locked, locked]
        );
        assert_eq!(
            history.slots_at(sapphire, GameTick(10))[8..],
            [open, locked, locked, locked]
        );
    }
}
