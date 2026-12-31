use std::io::Read;

use soular_demo::entities::EntityReader;
use soular_demo::ids::{EntityHandle, MessageId, Tick};
use soular_demo::messages::MessageHeader;
use soular_demo::protos::{ProtoSet, ProtobufMessage, decode, with_proto_set};

use crate::replay::ReplayFeature;
use crate::transcript::{TranscriptCollector, player_by_handle};
use crate::world::WorldCollector;
use crate::{
    AnalysisError, EntityIndex, GameTick, MatchBounds, MatchEventKind, MatchTeam, PlayerMetric,
    ReplayPlan, Team, WorldPosition,
};

use super::{Collector, ResolvePlayer};

const REJUVENATOR_CAPTURED: i32 = 4;

pub(super) struct Messages {
    pub(super) damage: Vec<MessageId>,
    pub(super) victory: GameOver,
    pub(super) death: Vec<MessageId>,
    decode_death: DecodeDeath,
    pub(super) boss_killed: Vec<MessageId>,
    decode_boss_loss: DecodeBossLoss,
    pub(super) transcript: Option<TranscriptMessages>,
}

impl Messages {
    pub(super) fn new(
        proto_set: ProtoSet,
        collector: &Collector,
        plan: &ReplayPlan,
    ) -> Result<Self, AnalysisError> {
        let decode_death: DecodeDeath = with_proto_set!(proto_set, protos => |body, tick| {
            let event = decode_message::<protos::CCitadelUserMsgHeroKilled>(body, tick)?;
            Ok(HeroKill {
                victim: event.entindex_victim.and_then(EntityIndex::from_signed),
                scorer: event.entindex_scorer.and_then(EntityIndex::from_signed),
                attacker: event.entindex_attacker.and_then(EntityIndex::from_signed),
            })
        });
        let decode_boss_loss: DecodeBossLoss = with_proto_set!(proto_set, protos => |body, tick| {
            let event = decode_message::<protos::CCitadelUserMsgBossKilled>(body, tick)?;
            let position = event.entity_position.and_then(|position| Some(WorldPosition {
                x_units: position.x?,
                y_units: position.y?,
                z_units: position.z?,
            }));
            Ok(event.entity_killed.map(|raw| BossLoss { target: EntityHandle(raw), position }))
        });
        Ok(Self {
            damage: if collector.tracks_melee_hits() {
                with_proto_set!(proto_set, protos => message_ids::<protos::CCitadelUserMessageDamage>(proto_set))?
            } else {
                Vec::new()
            },
            victory: GameOver::new(proto_set)?,
            death: if collector.players.contains_key(&PlayerMetric::Deaths)
                || collector.transcript.is_some()
            {
                with_proto_set!(proto_set, protos => message_ids::<protos::CCitadelUserMsgHeroKilled>(proto_set))?
            } else {
                Vec::new()
            },
            decode_death,
            boss_killed: if plan.bridge_buff_sites.is_some() {
                with_proto_set!(proto_set, protos => message_ids::<protos::CCitadelUserMsgBossKilled>(proto_set))?
            } else {
                Vec::new()
            },
            decode_boss_loss,
            transcript: plan
                .features
                .contains(&ReplayFeature::Transcript)
                .then(|| TranscriptMessages::new(proto_set))
                .transpose()?,
        })
    }

    pub(super) fn read_victory(
        &self,
        header: MessageHeader,
        tick: GameTick,
        reader: &mut EntityReader<impl Read>,
        collector: &Collector,
    ) -> Result<Option<MatchBounds>, AnalysisError> {
        let Some(victory) = self.victory.read(reader.read_body()?, header.tick)? else {
            return Ok(None);
        };
        Ok(Some(MatchBounds {
            first_tick: collector
                .first_tick
                .ok_or(AnalysisError::MissingMatchStart)?,
            victory_tick: tick,
            winner: victory.winner,
        }))
    }

    pub(super) fn collect_live(
        &self,
        header: MessageHeader,
        reader: &mut EntityReader<impl Read>,
        resolve: ResolvePlayer,
        collector: &mut Collector,
        world: Option<&mut WorldCollector>,
    ) -> Result<bool, AnalysisError> {
        let Tick::Game(tick) = header.tick else {
            return Ok(false);
        };
        if self.death.contains(&header.message_id) {
            self.record_death(header, tick, reader, resolve, collector)?;
        } else if let Some(world) = world
            && self.boss_killed.contains(&header.message_id)
        {
            self.record_boss_loss(header, tick, reader, world)?;
        } else if let (Some(transcript), Some(messages)) =
            (&mut collector.transcript, &self.transcript)
        {
            return messages.collect(header, tick, reader, resolve, transcript);
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn record_death(
        &self,
        header: MessageHeader,
        tick: GameTick,
        reader: &mut EntityReader<impl Read>,
        resolve: ResolvePlayer,
        collector: &mut Collector,
    ) -> Result<(), AnalysisError> {
        let event = (self.decode_death)(reader.read_body()?, header.tick)?;
        let player = |index: Option<EntityIndex>| resolve(reader.entities()?, index?);
        let victim = player(event.victim).ok_or(AnalysisError::UnresolvedVictim { tick })?;
        collector.push_player(PlayerMetric::Deaths, tick, victim, 1);
        if let Some(transcript) = &mut collector.transcript {
            let killer = player(event.scorer)
                .or_else(|| player(event.attacker))
                .filter(|killer| *killer != victim);
            transcript.record(tick, MatchEventKind::HeroKilled { victim, killer });
        }
        Ok(())
    }

    fn record_boss_loss(
        &self,
        header: MessageHeader,
        tick: GameTick,
        reader: &mut EntityReader<impl Read>,
        world: &mut WorldCollector,
    ) -> Result<(), AnalysisError> {
        let record = (self.decode_boss_loss)(reader.read_body()?, header.tick)?;
        if let Some(record) = record
            && let Some(entity) = reader
                .entities()
                .and_then(|entities| entities.entity_by_handle(record.target))
        {
            world.record_structure_loss(tick, entity, record.position);
        }
        Ok(())
    }
}

pub(super) struct TranscriptMessages {
    soul_bag: Vec<MessageId>,
    rejuvenator: Vec<MessageId>,
    decode_soul_bag: DecodePickup,
    decode_rejuvenator: DecodePickup,
}

impl TranscriptMessages {
    fn new(proto_set: ProtoSet) -> Result<Self, AnalysisError> {
        let decode_soul_bag: DecodePickup = with_proto_set!(proto_set, protos => |body, tick| {
            let event = decode_message::<protos::CCitadelUserMsgSoulBagPickup>(body, tick)?;
            Ok(Some(Pickup::SoulBag {
                handle: event.pickup_player.map(EntityHandle),
                souls: event.killfeed_gold.and_then(|gold| u32::try_from(gold).ok()),
            }))
        });
        let decode_rejuvenator: DecodePickup = with_proto_set!(proto_set, protos => |body, tick| {
            let event = decode_message::<protos::CCitadelUserMsgRejuvStatus>(body, tick)?;
            Ok((event.event_type == Some(REJUVENATOR_CAPTURED)).then_some(
                Pickup::Rejuvenator { handle: event.player_pawn.map(EntityHandle) }
            ))
        });
        Ok(Self {
            soul_bag: with_proto_set!(proto_set, protos => message_ids::<protos::CCitadelUserMsgSoulBagPickup>(proto_set))?,
            rejuvenator: with_proto_set!(proto_set, protos => message_ids::<protos::CCitadelUserMsgRejuvStatus>(proto_set))?,
            decode_soul_bag,
            decode_rejuvenator,
        })
    }

    pub(super) fn collect(
        &self,
        header: MessageHeader,
        tick: GameTick,
        reader: &mut EntityReader<impl Read>,
        resolve: ResolvePlayer,
        collector: &mut TranscriptCollector,
    ) -> Result<bool, AnalysisError> {
        let decode = if self.soul_bag.contains(&header.message_id) {
            self.decode_soul_bag
        } else if self.rejuvenator.contains(&header.message_id) {
            self.decode_rejuvenator
        } else {
            return Ok(false);
        };
        let pickup = decode(reader.read_body()?, header.tick)?;
        if let Some(pickup) = pickup {
            let player = |handle| player_by_handle(reader.entities()?, handle?, resolve);
            let kind = match pickup {
                Pickup::SoulBag { handle, souls } => MatchEventKind::SoulBagPickedUp {
                    player: player(handle),
                    souls,
                },
                Pickup::Rejuvenator { handle } => MatchEventKind::RejuvenatorClaimed {
                    player: player(handle),
                },
            };
            collector.record(tick, kind);
        }
        Ok(true)
    }
}

pub(super) struct GameOver {
    pub(super) ids: Vec<MessageId>,
    decode: DecodeVictory,
}

impl GameOver {
    pub(super) fn new(proto_set: ProtoSet) -> Result<Self, AnalysisError> {
        let decode: DecodeVictory = with_proto_set!(proto_set, protos => |body, tick| {
            let victory = decode_message::<protos::CCitadelUserMessageGameOver>(body, tick)?;
            Ok(Victory {
                is_test: victory.just_a_test.unwrap_or_default(),
                winner: victory
                    .winning_team
                    .and_then(Team::from_signed)
                    .and_then(MatchTeam::from_team),
            })
        });
        Ok(Self {
            ids: with_proto_set!(proto_set, protos => message_ids::<protos::CCitadelUserMessageGameOver>(proto_set))?,
            decode,
        })
    }

    pub(super) fn read(&self, body: &[u8], tick: Tick) -> Result<Option<Victory>, AnalysisError> {
        let victory = (self.decode)(body, tick)?;
        Ok((!victory.is_test).then_some(victory))
    }
}

pub(super) struct Victory {
    is_test: bool,
    winner: Option<MatchTeam>,
}

type DecodeVictory = fn(&[u8], Tick) -> Result<Victory, AnalysisError>;
type DecodeDeath = fn(&[u8], Tick) -> Result<HeroKill, AnalysisError>;
type DecodeBossLoss = fn(&[u8], Tick) -> Result<Option<BossLoss>, AnalysisError>;
type DecodePickup = fn(&[u8], Tick) -> Result<Option<Pickup>, AnalysisError>;

struct HeroKill {
    victim: Option<EntityIndex>,
    scorer: Option<EntityIndex>,
    attacker: Option<EntityIndex>,
}

struct BossLoss {
    target: EntityHandle,
    position: Option<WorldPosition>,
}

enum Pickup {
    SoulBag {
        handle: Option<EntityHandle>,
        souls: Option<u32>,
    },
    Rejuvenator {
        handle: Option<EntityHandle>,
    },
}

pub(super) fn decode_message<M: ProtobufMessage>(
    body: &[u8],
    tick: Tick,
) -> Result<M, AnalysisError> {
    decode::<M>(body).map_err(|source| AnalysisError::Decode {
        message: M::message_layout().name,
        tick,
        source,
    })
}

pub(super) fn message_ids<M: ProtobufMessage>(
    proto_set: ProtoSet,
) -> Result<Vec<MessageId>, AnalysisError> {
    let name = M::message_layout().name;
    let ids = proto_set.message_ids_by_type_name(name).collect::<Vec<_>>();
    if ids.is_empty() {
        return Err(AnalysisError::MissingMessage { name });
    }
    Ok(ids)
}
