use std::collections::BTreeMap;

use soular_demo::entities::Entities;
use soular_demo::ids::EntityHandle;
use soular_demo::tables::Modifier;

use crate::source::ResolvePlayer;
use crate::{BridgeBuffKind, GameTick, MatchTeam, Player, WorldEventKind, WorldObjectives};

/// A transcript entry attributed at its recorded tick. Multiple entries can share a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchEvent {
    pub tick: GameTick,
    pub kind: MatchEventKind,
}

/// A gameplay event with the participants and amounts the replay identifies. A missing participant or amount stays `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchEventKind {
    HeroKilled {
        victim: Player,
        killer: Option<Player>,
    },
    BridgeBuffPickedUp {
        player: Player,
        buff: BridgeBuffKind,
    },
    SoulBagPickedUp {
        player: Option<Player>,
        souls: Option<u32>,
    },
    RejuvenatorClaimed {
        player: Option<Player>,
    },
    RiftWon {
        team: MatchTeam,
    },
}

#[derive(Default)]
pub(super) struct TranscriptCollector {
    events: Vec<MatchEvent>,
    bridge_recipients:
        BTreeMap<(GameTick, BridgeBuffKind), BTreeMap<crate::LobbyPlayerSlot, Player>>,
}

impl TranscriptCollector {
    pub(super) fn record(&mut self, tick: GameTick, kind: MatchEventKind) {
        self.events.push(MatchEvent { tick, kind });
    }

    pub(super) fn collect_bridge_modifier(
        &mut self,
        tick: GameTick,
        modifier: &Modifier,
        entities: &Entities,
        resolve: ResolvePlayer,
    ) {
        if let Some(kind) = BridgeBuffKind::from_modifier(modifier.subclass)
            && let Some(player) = player_by_handle(entities, modifier.parent, resolve)
        {
            self.bridge_recipients
                .entry((tick, kind))
                .or_default()
                .insert(player.lobby_player_slot, player);
        }
    }

    pub(super) fn finish(mut self, world: &WorldObjectives) -> Vec<MatchEvent> {
        for event in world.events() {
            match event.kind {
                WorldEventKind::RiftWon(team) => {
                    self.record(event.tick, MatchEventKind::RiftWon { team });
                }
                WorldEventKind::BridgeBuffEnded(buff) => {
                    if let Some(players) = self.bridge_recipients.remove(&(event.tick, buff)) {
                        for player in players.into_values() {
                            self.record(
                                event.tick,
                                MatchEventKind::BridgeBuffPickedUp { player, buff },
                            );
                        }
                    }
                }
                WorldEventKind::MidBossArrived
                | WorldEventKind::RejuvenatorDescending
                | WorldEventKind::BridgeBuffAppeared(_)
                | WorldEventKind::RiftOpened
                | WorldEventKind::LaneShopClosed { .. } => {}
            }
        }
        self.events.sort_by_key(|event| event.tick);
        self.events
    }
}

pub(super) fn player_by_handle(
    entities: &Entities,
    handle: EntityHandle,
    resolve: ResolvePlayer,
) -> Option<Player> {
    resolve(entities, entities.entity_by_handle(handle)?.entity_index())
}
