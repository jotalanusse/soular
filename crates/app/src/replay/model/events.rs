use soular_analysis::{
    GameTick, MatchBounds, MatchEvent, MatchTeam, ObjectiveKind, StructureLoss, WorldEvent,
    WorldEventKind, WorldObjectives,
};
use soular_game_data::ReplayMapArtwork;

use crate::library::model::{SavedEventKind, StructureKind};
use crate::replay::lanes::Lane;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::replay) enum EventRole {
    Patron,
    BaseGuardian,
    Walker,
    Guardian,
    Shrine,
    Rejuvenator,
    MidBoss,
    Rift,
}

impl EventRole {
    pub(in crate::replay) const fn label(self) -> &'static str {
        match self {
            Self::MidBoss => "Mid boss",
            Self::Rejuvenator => "Rejuvenator",
            Self::Rift => "Rift",
            Self::Guardian => "Guardian",
            Self::Walker => "Walker",
            Self::BaseGuardian => "Base Guardian",
            Self::Shrine => "Shrine",
            Self::Patron => "Patron phase one",
        }
    }
}

pub(in crate::replay) struct ReplayEvent {
    pub(in crate::replay) tick: GameTick,
    pub(in crate::replay) role: EventRole,
    pub(in crate::replay) owner: Option<MatchTeam>,
    pub(in crate::replay) lane: Option<&'static str>,
}

impl ReplayEvent {
    pub(in crate::replay) fn for_chart(
        tick: GameTick,
        kind: SavedEventKind,
        artwork: Option<&ReplayMapArtwork>,
    ) -> Option<Self> {
        let (role, owner, lane) = match kind {
            SavedEventKind::Structure { owner, kind, lane } => {
                let role = match kind {
                    StructureKind::Guardian => EventRole::Guardian,
                    StructureKind::Walker => EventRole::Walker,
                    StructureKind::BaseGuardian => EventRole::BaseGuardian,
                    StructureKind::Shrine => EventRole::Shrine,
                    StructureKind::PatronPhaseOne => EventRole::Patron,
                    StructureKind::PatronPhaseTwo => return None,
                };
                let lane = lane
                    .and_then(|id| Lane::of_map(id, artwork))
                    .map(Lane::name);
                (role, Some(owner), lane)
            }
            SavedEventKind::MidBossArrived => (EventRole::MidBoss, None, None),
            SavedEventKind::RejuvenatorDescending => (EventRole::Rejuvenator, None, None),
            SavedEventKind::RiftOpened => (EventRole::Rift, None, None),
            SavedEventKind::BridgeBuffArrived(_) | SavedEventKind::BridgeBuffCollected { .. } => {
                return None;
            }
        };
        Some(Self {
            tick,
            role,
            owner,
            lane,
        })
    }

    pub(in crate::replay) fn matches(&self, focused_team: Option<MatchTeam>) -> bool {
        match (self.owner, focused_team) {
            (Some(owner), Some(team)) => owner == team,
            _ => true,
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::replay) enum TranscriptEvent {
    Action(MatchEvent),
    RejuvenatorDescending(GameTick),
    StructureDestroyed(DestroyedStructure),
    Victory { tick: GameTick, winner: MatchTeam },
}

impl TranscriptEvent {
    pub(in crate::replay) fn tick(self) -> GameTick {
        match self {
            Self::Action(event) => event.tick,
            Self::RejuvenatorDescending(tick) | Self::Victory { tick, .. } => tick,
            Self::StructureDestroyed(structure) => structure.tick,
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::replay) struct DestroyedStructure {
    pub(in crate::replay) tick: GameTick,
    pub(in crate::replay) owner: MatchTeam,
    pub(in crate::replay) role: EventRole,
    pub(in crate::replay) lane: Option<&'static str>,
}

impl SavedEventKind {
    pub(super) fn from_world(kind: WorldEventKind) -> Option<Self> {
        match kind {
            WorldEventKind::MidBossArrived => Some(Self::MidBossArrived),
            WorldEventKind::RejuvenatorDescending => Some(Self::RejuvenatorDescending),
            WorldEventKind::RiftOpened => Some(Self::RiftOpened),
            WorldEventKind::BridgeBuffAppeared(buff) => Some(Self::BridgeBuffArrived(buff)),
            WorldEventKind::BridgeBuffEnded(_)
            | WorldEventKind::RiftWon(_)
            | WorldEventKind::LaneShopClosed { .. } => None,
        }
    }

    pub(super) fn from_loss(
        loss: &StructureLoss,
        artwork: Option<&ReplayMapArtwork>,
    ) -> Option<Self> {
        let (kind, lane) = match loss.kind {
            ObjectiveKind::Guardian => (StructureKind::Guardian, loss.lane),
            ObjectiveKind::Walker => (StructureKind::Walker, loss.lane),
            ObjectiveKind::BaseGuardian => (StructureKind::BaseGuardian, loss.lane),
            ObjectiveKind::DestroyableBuilding => {
                let lane = artwork.zip(loss.position).and_then(|(map, position)| {
                    let site = [f64::from(position.x_units), f64::from(position.y_units)];
                    map.shrine_lanes.get(map.shrine_site_index(site)?).copied()
                });
                (StructureKind::Shrine, lane)
            }
            ObjectiveKind::Patron => (StructureKind::PatronPhaseOne, None),
            ObjectiveKind::BaseSentry | ObjectiveKind::MidBoss => return None,
        };
        Some(Self::Structure {
            owner: loss.owner,
            kind,
            lane,
        })
    }
}

pub(in crate::replay) fn collect(
    bounds: MatchBounds,
    world: Option<&WorldObjectives>,
    artwork: Option<&'static ReplayMapArtwork>,
    actions: Vec<MatchEvent>,
) -> (Vec<ReplayEvent>, Vec<TranscriptEvent>) {
    let mut transcript: Vec<_> = actions.into_iter().map(TranscriptEvent::Action).collect();
    let mut markers = Vec::new();
    if let Some(world) = world {
        collect_world_events(world.events(), &mut markers, &mut transcript);
        for loss in world.structure_losses() {
            if let Some(kind) = SavedEventKind::from_loss(loss, artwork)
                && let Some(marker) = ReplayEvent::for_chart(loss.tick, kind, artwork)
            {
                transcript.push(TranscriptEvent::StructureDestroyed(DestroyedStructure {
                    tick: loss.tick,
                    owner: loss.owner,
                    role: marker.role,
                    lane: marker.lane,
                }));
                markers.push(marker);
            }
        }
        markers.sort_by_key(|event| event.tick);
        transcript.sort_by_key(|event| event.tick());
    }
    if let Some(winner) = bounds.winner {
        transcript.push(TranscriptEvent::Victory {
            tick: bounds.victory_tick,
            winner,
        });
    }
    (markers, transcript)
}

fn collect_world_events(
    events: &[WorldEvent],
    markers: &mut Vec<ReplayEvent>,
    transcript: &mut Vec<TranscriptEvent>,
) {
    for event in events {
        let Some(kind) = SavedEventKind::from_world(event.kind) else {
            continue;
        };
        if kind == SavedEventKind::RejuvenatorDescending {
            transcript.push(TranscriptEvent::RejuvenatorDescending(event.tick));
        }
        if let Some(marker) = ReplayEvent::for_chart(event.tick, kind, None) {
            markers.push(marker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn victory_follows_same_tick_actions_without_requiring_world_objectives() {
        let bounds = MatchBounds {
            first_tick: GameTick(1),
            victory_tick: GameTick(5),
            winner: Some(MatchTeam::Sapphire),
        };
        let action = MatchEvent {
            tick: bounds.victory_tick,
            kind: soular_analysis::MatchEventKind::RiftWon {
                team: MatchTeam::Amber,
            },
        };
        let (markers, rows) = collect(bounds, None, None, vec![action]);
        assert!(markers.is_empty());
        assert!(matches!(
            rows.as_slice(),
            [
                TranscriptEvent::Action(_),
                TranscriptEvent::Victory {
                    tick: GameTick(5),
                    winner: MatchTeam::Sapphire
                }
            ]
        ));
        let unknown = MatchBounds {
            winner: None,
            ..bounds
        };
        let (_, rows) = collect(unknown, None, None, vec![action]);
        assert!(matches!(rows.as_slice(), [TranscriptEvent::Action(_)]));
    }

    #[test]
    fn world_objectives_keep_their_ticks_and_descents_enter_the_transcript() {
        let events = [
            WorldEventKind::MidBossArrived,
            WorldEventKind::RiftOpened,
            WorldEventKind::RejuvenatorDescending,
            WorldEventKind::MidBossArrived,
            WorldEventKind::RiftOpened,
            WorldEventKind::BridgeBuffAppeared(soular_analysis::BridgeBuffKind::Gun),
            WorldEventKind::BridgeBuffEnded(soular_analysis::BridgeBuffKind::Gun),
        ];
        let events = (1..)
            .zip(events)
            .map(|(tick, kind)| WorldEvent {
                tick: GameTick(tick),
                kind,
                entity: None,
            })
            .collect::<Vec<_>>();
        let mut markers = Vec::new();
        let mut transcript = Vec::new();
        collect_world_events(&events, &mut markers, &mut transcript);
        assert!(matches!(
            &transcript[..],
            [TranscriptEvent::RejuvenatorDescending(GameTick(3))]
        ));
        let visible = markers
            .iter()
            .map(|event| (event.tick, event.role))
            .collect::<Vec<_>>();
        assert_eq!(
            visible,
            [
                (GameTick(1), EventRole::MidBoss),
                (GameTick(2), EventRole::Rift),
                (GameTick(3), EventRole::Rejuvenator),
                (GameTick(4), EventRole::MidBoss),
                (GameTick(5), EventRole::Rift),
            ]
        );
    }

    #[test]
    fn team_scope_filters_owned_objectives_and_preserves_match_events() {
        let structure = ReplayEvent {
            tick: GameTick(10),
            role: EventRole::Guardian,
            owner: Some(MatchTeam::Sapphire),
            lane: None,
        };
        let world = ReplayEvent {
            tick: GameTick(20),
            role: EventRole::MidBoss,
            owner: None,
            lane: None,
        };
        for (scope, structure_is_visible) in [
            (None, true),
            (Some(MatchTeam::Amber), false),
            (Some(MatchTeam::Sapphire), true),
        ] {
            assert_eq!(structure.matches(scope), structure_is_visible);
            assert!(world.matches(scope));
        }
    }
}
