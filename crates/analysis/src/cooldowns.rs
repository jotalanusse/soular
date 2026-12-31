use std::collections::HashMap;

use soular_demo::entities::{
    ChangeView, Changes, Entities, EntityChangeKind, EntityView, FieldKey, FieldPath, Schema,
};
use soular_demo::ids::{ClassId, EntityHandle, EntityIndex};
use soular_schemas::{ViewSet, with_view_set};

use crate::source::{CONTROLLER_CLASS, PAWN_CLASS, player};
use crate::{AnalysisError, GameTick, GameVersion, HeroStates, LobbyPlayerSlot};

pub(super) const ABILITY_SLOT: &str = "m_eAbilitySlot";
pub(super) const COOLDOWN_END: &str = "m_flCooldownEnd";
/// The number of a hero's signature ability slots: the slots before the first active item.
pub const SIGNATURE_SLOT_COUNT: usize =
    soular_types::type_set_constant!(EAbilitySlots_t::ESlot_ActiveItem_First) as usize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AbilityCooldown {
    Ready,
    EndsAt(f32),
    Stopped(f32),
}

impl AbilityCooldown {
    /// Unrounded seconds left at `game_time`, never below zero.
    pub fn remaining_seconds(self, game_time: f32) -> f32 {
        match self {
            Self::Ready => 0.0,
            Self::EndsAt(end) => (end - game_time).max(0.0),
            Self::Stopped(remaining) => remaining,
        }
    }
}

pub(super) struct CooldownCollector {
    classes: Vec<Option<AbilityFields>>,
    controller: ClassId,
    hero_pawn: ClassId,
    controller_fields: [FieldPath; 3],
    pawn_abilities: FieldPath,
    project_pawn: PawnProjection,
    project_abilities: AbilityProjection,
    bindings: HashMap<(EntityIndex, u32), Vec<SignatureBinding>>,
    timers: HashMap<LobbyPlayerSlot, [Option<AbilityCooldown>; SIGNATURE_SLOT_COUNT]>,
    handles: Vec<EntityHandle>,
    is_initialized: bool,
}

impl CooldownCollector {
    pub(super) fn new(
        schema: &Schema,
        controller: ClassId,
        hero_pawn: ClassId,
        game_version: GameVersion,
    ) -> Result<Self, AnalysisError> {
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
        let view_set = ViewSet::from_game_version(game_version)
            .ok_or(AnalysisError::MissingViewSet { game_version })?;
        let (project_pawn, project_abilities): (PawnProjection, AbilityProjection) = with_view_set!(view_set, views => (
            |entity| {
                let controller = views::CCitadelPlayerController::from_entity(entity)?;
                let player = player(controller.m_unLobbyPlayerSlot().0, controller.m_iTeamNum())?;
                Some((player.lobby_player_slot, controller.m_hHeroPawn().handle))
            },
            |entity, handles| {
                if let Some(pawn) = views::CCitadelPlayerPawn::from_entity(entity) {
                    handles.extend(
                        pawn.m_CCitadelAbilityComponent()
                            .m_vecAbilities()
                            .iter()
                            .map(|ability| ability.handle),
                    );
                }
            },
        ));
        Ok(Self {
            classes: schema
                .classes()
                .iter()
                .map(|class| AbilityFields::new(schema, &class.name))
                .collect(),
            controller,
            hero_pawn,
            controller_fields: [
                path(CONTROLLER_CLASS, "m_unLobbyPlayerSlot")?,
                path(CONTROLLER_CLASS, "m_iTeamNum")?,
                path(CONTROLLER_CLASS, "m_hHeroPawn")?,
            ],
            pawn_abilities: path(PAWN_CLASS, "m_CCitadelAbilityComponent.m_vecAbilities")?,
            project_pawn,
            project_abilities,
            bindings: HashMap::new(),
            timers: HashMap::new(),
            handles: Vec::new(),
            is_initialized: false,
        })
    }

    pub(super) fn class_count(&self) -> usize {
        self.classes.iter().flatten().count()
    }

    pub(super) fn collect(
        &mut self,
        states: &mut HeroStates,
        tick: GameTick,
        entities: &Entities,
        changes: Changes<'_>,
    ) {
        if !self.is_initialized {
            self.bind(states, tick, entities);
            return;
        }
        for change in changes {
            if self.pawn_binding_changed(change) {
                self.bind(states, tick, entities);
                return;
            }
            let Some(Some(fields)) = self.classes.get(change.class_id().as_usize()) else {
                continue;
            };
            let identity = (change.entity_index(), change.serial_number().handle_bits());
            let Some(bindings) = self.bindings.get(&identity) else {
                continue;
            };
            if change.kind() != EntityChangeKind::Updated
                || change.paths().contains(&fields.slot.path())
            {
                self.bind(states, tick, entities);
                return;
            }
            if !bindings.is_empty()
                && fields.timer_changed(change.paths())
                && let Some(entity) = entities
                    .get(change.entity_index())
                    .filter(|entity| entity.serial_number() == change.serial_number())
            {
                let cooldown = Some(fields.cooldown(entity));
                for binding in bindings {
                    if let Some(timers) = self.timers.get_mut(&binding.player)
                        && timers[binding.slot] != cooldown
                    {
                        timers[binding.slot] = cooldown;
                        states.record_cooldowns(binding.player, tick, *timers);
                    }
                }
            }
        }
    }

    fn pawn_binding_changed(&self, change: ChangeView<'_>) -> bool {
        let class = change.class_id();
        if class == self.controller {
            change.kind() != EntityChangeKind::Updated
                || change
                    .paths()
                    .iter()
                    .any(|path| self.controller_fields.contains(path))
        } else {
            class == self.hero_pawn
                && (change.kind() != EntityChangeKind::Updated
                    || change.paths().iter().any(|path| {
                        std::iter::zip(path.components(), self.pawn_abilities.components())
                            .all(|(component, ability)| component == ability)
                    }))
        }
    }

    fn bind(&mut self, states: &mut HeroStates, tick: GameTick, entities: &Entities) {
        self.is_initialized = true;
        self.bindings.clear();
        self.timers.clear();
        for controller in entities.entities_by_class(self.controller) {
            let Some((player, pawn_handle)) = (self.project_pawn)(controller) else {
                continue;
            };
            self.handles.clear();
            if let Some(pawn) = entities
                .entity_by_handle(pawn_handle)
                .filter(EntityView::is_visible)
            {
                (self.project_abilities)(pawn, &mut self.handles);
            }
            let mut bound_slots = [None; SIGNATURE_SLOT_COUNT];
            for &handle in &self.handles {
                let Some(index) = handle.entity_index() else {
                    continue;
                };
                let identity = (index, handle.serial_bits());
                self.bindings.entry(identity).or_default();
                if let Some(entity) = entities
                    .entity_by_handle(handle)
                    .filter(EntityView::is_visible)
                    && let Some(Some(fields)) = self.classes.get(entity.class_id().as_usize())
                    && let Some(slot) = fields.signature_slot(entity)
                {
                    bound_slots[slot] = Some((identity, fields.cooldown(entity)));
                }
            }
            for (slot, bound) in bound_slots.iter().enumerate() {
                if let Some((identity, _)) = bound {
                    self.bindings
                        .entry(*identity)
                        .or_default()
                        .push(SignatureBinding { player, slot });
                }
            }
            let timers = bound_slots.map(|bound| bound.map(|(_, cooldown)| cooldown));
            self.timers.insert(player, timers);
            states.record_cooldowns(player, tick, timers);
        }
    }
}

type PawnProjection = fn(EntityView<'_>) -> Option<(LobbyPlayerSlot, EntityHandle)>;
type AbilityProjection = fn(EntityView<'_>, &mut Vec<EntityHandle>);

struct SignatureBinding {
    player: LobbyPlayerSlot,
    slot: usize,
}

struct AbilityFields {
    slot: FieldKey,
    cooldown: FieldKey,
    stopped: Option<FieldKey>,
    charges: Option<FieldKey>,
    recharge: Option<FieldKey>,
}

impl AbilityFields {
    fn new(schema: &Schema, class: &str) -> Option<Self> {
        let field = |name| schema.field_key(class, name).ok();
        Some(Self {
            slot: field(ABILITY_SLOT)?,
            cooldown: field(COOLDOWN_END)?,
            stopped: field("m_flStoppedCooldownRemaining"),
            charges: field("m_iRemainingCharges"),
            recharge: field("m_flChargeRechargeEnd"),
        })
    }

    fn signature_slot(&self, entity: EntityView<'_>) -> Option<usize> {
        let slot = usize::try_from(entity.value(&self.slot)?.as_unsigned()?).ok()?;
        (slot < SIGNATURE_SLOT_COUNT).then_some(slot)
    }

    fn timer_changed(&self, paths: &[FieldPath]) -> bool {
        [
            Some(self.cooldown),
            self.stopped,
            self.charges,
            self.recharge,
        ]
        .into_iter()
        .flatten()
        .any(|key| paths.contains(&key.path()))
    }

    fn cooldown(&self, entity: EntityView<'_>) -> AbilityCooldown {
        let time = |key| {
            entity
                .value(key)?
                .as_float()
                .filter(|value| value.is_finite() && *value > 0.0)
        };
        if let Some(remaining) = self.stopped.as_ref().and_then(time) {
            return AbilityCooldown::Stopped(remaining);
        }
        let cooldown = time(&self.cooldown).unwrap_or_default();
        let charges = self.charges.as_ref().and_then(|key| entity.value(key));
        let recharge = if charges.and_then(|value| value.as_signed()) == Some(0) {
            self.recharge.as_ref().and_then(time).unwrap_or_default()
        } else {
            0.0
        };
        let end = cooldown.max(recharge);
        if end > 0.0 {
            AbilityCooldown::EndsAt(end)
        } else {
            AbilityCooldown::Ready
        }
    }
}
