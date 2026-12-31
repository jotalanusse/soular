use std::sync::LazyLock;

use soular_demo::entities::Entities;
use soular_demo::ids::{EntityHandle, StringToken, Tick};
use soular_demo::protos::{ProtoSet, with_proto_set};
use soular_demo::tables::Modifier;

use super::messages::decode_message;
use super::{Collector, Projection};
use crate::{AnalysisError, EntityIndex, GameTick, PlayerMetric};

const MELEE: u32 = soular_types::type_set_constant!(ECitadelDamageType::CITADEL_DAMAGETYPE_MELEE);
const LIGHT: u32 = soular_types::type_set_constant!(EMeleeHold_AttackType::EAttackType_Light);
const HEAVY: u32 = soular_types::type_set_constant!(EMeleeHold_AttackType::EAttackType_Heavy);
const HEAVY_AIR: u32 =
    soular_types::type_set_constant!(EMeleeHold_AttackType::EAttackType_HeavyAir);

impl Collector {
    pub(super) fn tracks_melee(&self) -> bool {
        self.tracks_melee_hits() || self.tracks_parries()
    }

    pub(super) fn tracks_melee_hits(&self) -> bool {
        [
            PlayerMetric::LightMeleeHits,
            PlayerMetric::HeavyMeleeHits,
            PlayerMetric::IncomingMeleeAttacks,
        ]
        .iter()
        .any(|metric| self.players.contains_key(metric))
    }

    pub(super) fn tracks_parries(&self) -> bool {
        [
            PlayerMetric::MeleeParries,
            PlayerMetric::TimesParried,
            PlayerMetric::IncomingMeleeAttacks,
        ]
        .iter()
        .any(|metric| self.players.contains_key(metric))
    }
}

#[derive(Default)]
pub(super) struct Contacts(Vec<Contact>);

impl Contacts {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn parry(&mut self, modifier: &Modifier) {
        static STUN: LazyLock<StringToken> = LazyLock::new(|| {
            StringToken::from_name("citadel_ability_melee_parry/modifier_citadel_parried_stun")
        });
        if modifier.subclass == *STUN {
            self.0.push(Contact::Parry {
                attacker: modifier.parent,
                defender: modifier.caster,
            });
        }
    }

    pub(super) fn damage(
        &mut self,
        proto_set: ProtoSet,
        tick: Tick,
        body: &[u8],
    ) -> Result<(), AnalysisError> {
        with_proto_set!(proto_set, protos => {
            let event = decode_message::<protos::CCitadelUserMessageDamage>(body, tick)?;
            if event.citadel_type.and_then(|kind| u32::try_from(kind).ok()) == Some(MELEE)
                && let (Some(attacker), Some(defender), Some(ability)) = (
                    event.entindex_attacker.and_then(EntityIndex::from_signed),
                    event.entindex_victim.and_then(EntityIndex::from_signed),
                    event.entindex_ability.and_then(EntityIndex::from_signed),
                )
            {
                self.0.push(Contact::Hit { attacker, defender, ability });
            }
        });
        Ok(())
    }

    pub(super) fn publish(
        &mut self,
        tick: GameTick,
        entities: Option<&Entities>,
        projection: &Projection,
        collector: &mut Collector,
    ) {
        let Some(entities) = entities else {
            self.0.clear();
            return;
        };
        for contact in self.0.drain(..) {
            let (attacker, defender, source) = match contact {
                Contact::Parry { attacker, defender } => {
                    let (Some(attacker), Some(defender)) = (
                        entities.entity_by_handle(attacker),
                        entities.entity_by_handle(defender),
                    ) else {
                        continue;
                    };
                    (attacker.entity_index(), defender.entity_index(), None)
                }
                Contact::Hit {
                    attacker,
                    defender,
                    ability,
                } => (attacker, defender, Some(ability)),
            };
            let resolve = projection.resolve_player;
            let (Some(attacking), Some(defending)) =
                (resolve(entities, attacker), resolve(entities, defender))
            else {
                continue;
            };
            if attacking.team == defending.team {
                continue;
            }
            let Some((ability, attack)) = (projection.melee)(entities, attacker) else {
                continue;
            };
            let hit = match attack {
                LIGHT => PlayerMetric::LightMeleeHits,
                HEAVY | HEAVY_AIR => PlayerMetric::HeavyMeleeHits,
                _ => continue,
            };
            match source {
                Some(index) if index == ability => collector.push_player(hit, tick, attacking, 1),
                Some(_) => continue,
                None => {
                    collector.push_player(PlayerMetric::MeleeParries, tick, defending, 1);
                    collector.push_player(PlayerMetric::TimesParried, tick, attacking, 1);
                }
            }
            collector.push_player(PlayerMetric::IncomingMeleeAttacks, tick, defending, 1);
        }
    }
}

enum Contact {
    Parry {
        attacker: EntityHandle,
        defender: EntityHandle,
    },
    Hit {
        attacker: EntityIndex,
        defender: EntityIndex,
        ability: EntityIndex,
    },
}
