use soular_analysis::{
    GameTick, MatchBounds, MatchEvent, MatchEventKind, StructureLoss, WorldEvent,
};
use soular_game_data::ReplayMapArtwork;

use crate::library::model::{SavedEvent, SavedEventKind, StructureKind};

pub(super) fn project(
    bounds: MatchBounds,
    world: &[WorldEvent],
    structures: &[StructureLoss],
    actions: &[MatchEvent],
    artwork: Option<&ReplayMapArtwork>,
    elapsed_ms: impl Fn(GameTick) -> u64,
) -> Vec<SavedEvent> {
    let mut events = Vec::new();
    let mut record = |tick, kind| {
        if (bounds.first_tick..=bounds.victory_tick).contains(&tick) {
            events.push(SavedEvent {
                tick,
                elapsed_ms: elapsed_ms(tick),
                kind,
            });
        }
    };
    for event in world {
        if let Some(kind) = SavedEventKind::from_world(event.kind) {
            record(event.tick, kind);
        }
    }
    for loss in structures {
        if let Some(kind) = SavedEventKind::from_loss(loss, artwork) {
            record(loss.tick, kind);
        }
    }
    for action in actions {
        if let MatchEventKind::BridgeBuffPickedUp { player, buff } = action.kind {
            record(
                action.tick,
                SavedEventKind::BridgeBuffCollected {
                    buff,
                    slot: player.lobby_player_slot,
                },
            );
        }
    }
    if let Some(winner) = bounds.winner {
        record(
            bounds.victory_tick,
            SavedEventKind::Structure {
                owner: winner.opponent(),
                kind: StructureKind::PatronPhaseTwo,
                lane: None,
            },
        );
    }
    events.sort_by_key(|event| event.tick);
    events
}

#[cfg(test)]
mod tests {
    use soular_analysis::{BridgeBuffKind, LobbyPlayerSlot, MatchTeam, Player, WorldEventKind};

    use super::*;

    #[test]
    fn only_confirmed_pickups_are_recorded_and_victory_follows_same_tick_events() {
        let bounds = MatchBounds {
            first_tick: GameTick(10),
            victory_tick: GameTick(20),
            winner: Some(MatchTeam::Sapphire),
        };
        let world = [
            (9, WorldEventKind::RiftOpened),
            (10, WorldEventKind::MidBossArrived),
            (10, WorldEventKind::RejuvenatorDescending),
            (12, WorldEventKind::BridgeBuffAppeared(BridgeBuffKind::Gun)),
            (15, WorldEventKind::BridgeBuffEnded(BridgeBuffKind::Casting)),
            (20, WorldEventKind::RiftOpened),
            (21, WorldEventKind::MidBossArrived),
        ]
        .map(|(tick, kind)| WorldEvent {
            tick: GameTick(tick),
            kind,
            entity: None,
        });
        let pickup = |tick| MatchEvent {
            tick: GameTick(tick),
            kind: MatchEventKind::BridgeBuffPickedUp {
                player: Player {
                    team: MatchTeam::Amber,
                    lobby_player_slot: LobbyPlayerSlot(2),
                },
                buff: BridgeBuffKind::Gun,
            },
        };
        let actions = [pickup(9), pickup(17), pickup(21)];
        let events = project(bounds, &world, &[], &actions, None, |tick| {
            u64::from(tick.0 - bounds.first_tick.0) * 16
        });
        let readings = events
            .iter()
            .map(|event| (event.tick.0, event.elapsed_ms, event.kind))
            .collect::<Vec<_>>();
        assert_eq!(
            readings,
            [
                (10, 0, SavedEventKind::MidBossArrived),
                (10, 0, SavedEventKind::RejuvenatorDescending),
                (
                    12,
                    32,
                    SavedEventKind::BridgeBuffArrived(BridgeBuffKind::Gun)
                ),
                (
                    17,
                    112,
                    SavedEventKind::BridgeBuffCollected {
                        buff: BridgeBuffKind::Gun,
                        slot: LobbyPlayerSlot(2)
                    }
                ),
                (20, 160, SavedEventKind::RiftOpened),
                (
                    20,
                    160,
                    SavedEventKind::Structure {
                        owner: MatchTeam::Amber,
                        kind: StructureKind::PatronPhaseTwo,
                        lane: None
                    }
                ),
            ]
        );
    }

    #[test]
    fn unknown_winner_does_not_invent_a_patron_loss() {
        let bounds = MatchBounds {
            first_tick: GameTick(1),
            victory_tick: GameTick(5),
            winner: None,
        };
        assert_eq!(project(bounds, &[], &[], &[], None, |_| 0), []);
    }
}
