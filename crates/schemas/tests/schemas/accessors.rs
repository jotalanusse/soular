use soular_demo::entities::{Entities, EntityView, FieldKey, FieldValue};
use soular_schemas::{ViewSet, with_view_set};
use soular_test_support::TestResult;
use soular_test_support::valve_names::{PLAYER_CONTROLLER_CLASS_NAME, PLAYER_PAWN_CLASS_NAME};

use crate::support::{REPORTED_MISMATCH_COUNT, reports};

#[derive(Debug, Default)]
pub(super) struct Counts {
    pawn_count: u64,
    controller_count: u64,
    read_count: u64,
    resolved_handle_count: u64,
    mismatches: Vec<String>,
}

impl Counts {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the bool is the outcome of the check being counted"
    )]
    fn check(&mut self, is_same: bool, what: impl FnOnce() -> String) {
        self.read_count += 1;
        if !is_same && self.mismatches.len() < REPORTED_MISMATCH_COUNT {
            self.mismatches.push(what());
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    keys: Option<Keys>,
    pub(super) counts: Counts,
}

struct Keys {
    health: FieldKey,
    team: FieldKey,
    animation_time: FieldKey,
    level: FieldKey,
    player_name: FieldKey,
    steam_id: FieldKey,
    hero_pawn: FieldKey,
}

impl Keys {
    fn new(entities: &Entities) -> TestResult<Self> {
        let schema = entities.schema();
        Ok(Self {
            health: schema.field_key(PLAYER_PAWN_CLASS_NAME, "m_iHealth")?,
            team: schema.field_key(PLAYER_PAWN_CLASS_NAME, "m_iTeamNum")?,
            animation_time: schema.field_key(PLAYER_PAWN_CLASS_NAME, "m_flAnimTime")?,
            level: schema.field_key(PLAYER_PAWN_CLASS_NAME, "m_nLevel")?,
            player_name: schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_iszPlayerName")?,
            steam_id: schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_steamID")?,
            hero_pawn: schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_hHeroPawn")?,
        })
    }
}

pub(super) fn check_state(view_set: ViewSet, entities: &Entities, state: &mut State) -> TestResult {
    if state.keys.is_none() {
        state.keys = Some(Keys::new(entities)?);
    }
    if let Some(keys) = &state.keys {
        check_entities(view_set, entities, keys, &mut state.counts);
    }
    Ok(())
}

fn other_set_reads_the_pawn(view_set: ViewSet, entity: EntityView<'_>) -> bool {
    let Some(other_set) = ViewSet::ALL
        .into_iter()
        .find(|other_set| other_set.layout() != view_set.layout())
    else {
        return false;
    };
    with_view_set!(other_set, views => views::CCitadelPlayerPawn::from_entity(entity).is_some())
}

fn check_entities(view_set: ViewSet, entities: &Entities, keys: &Keys, counts: &mut Counts) {
    with_view_set!(view_set, views => {
        for entity in entities.iter().filter(EntityView::is_decoded) {
            let is_viewed = match entity.class_name() {
                PLAYER_PAWN_CLASS_NAME => views::CCitadelPlayerPawn::from_entity(entity).is_some(),
                PLAYER_CONTROLLER_CLASS_NAME => views::CCitadelPlayerController::from_entity(entity).is_some(),
                _ => true,
            };
            counts.check(is_viewed, || {
                format!("{} has no view in its own set", entity.class_name())
            });
            counts.check(!other_set_reads_the_pawn(view_set, entity), || {
                format!("a view of another set read {}", entity.class_name())
            });
            if let Some(pawn) = views::CCitadelPlayerPawn::from_entity(entity) {
                counts.pawn_count += 1;
                counts.check(
                    entity.value(&keys.health)
                        == Some(FieldValue::Signed(i64::from(pawn.m_iHealth()))),
                    || format!("pawn health {}", pawn.m_iHealth()),
                );
                counts.check(
                    entity.value(&keys.team)
                        == Some(FieldValue::Unsigned(u64::from(pawn.m_iTeamNum()))),
                    || format!("pawn team {}", pawn.m_iTeamNum()),
                );
                counts.check(
                    entity.value(&keys.animation_time)
                        == Some(FieldValue::Unsigned(u64::from(pawn.m_flAnimTime()))),
                    || format!("pawn animation time {}", pawn.m_flAnimTime()),
                );
                counts.check(
                    entity.value(&keys.level)
                        == Some(FieldValue::Signed(i64::from(pawn.m_nLevel()))),
                    || format!("pawn level {}", pawn.m_nLevel()),
                );
                let narrowed = views::any::CBaseEntity::from_entity(entity)
                    .and_then(|any| any.narrow::<views::CCitadelPlayerPawn>());
                counts.check(narrowed.is_some(), || {
                    "a pawn did not narrow from any::CBaseEntity".to_owned()
                });
            }
            if let Some(controller) = views::CCitadelPlayerController::from_entity(entity) {
                counts.controller_count += 1;
                counts.check(
                    entity.value(&keys.player_name)
                        == Some(FieldValue::String(controller.m_iszPlayerName().0)),
                    || format!("player name {:?}", controller.m_iszPlayerName()),
                );
                counts.check(
                    entity.value(&keys.steam_id)
                        == Some(FieldValue::Unsigned(controller.m_steamID())),
                    || format!("steam id {}", controller.m_steamID()),
                );
                let hero_pawn = controller.m_hHeroPawn();
                counts.check(
                    entity.value(&keys.hero_pawn)
                        == Some(FieldValue::Unsigned(u64::from(hero_pawn.handle.0))),
                    || format!("hero pawn handle {hero_pawn:?}"),
                );
                let expected = entities
                    .entity_by_handle(hero_pawn.handle)
                    .filter(|target| target.class_name() == PLAYER_PAWN_CLASS_NAME)
                    .map(|target| target.entity_index());
                let resolved = hero_pawn.resolve(entities);
                counts.check(
                    resolved.map(|any| any.as_entity().entity_index()) == expected,
                    || format!("hero pawn {hero_pawn:?} resolved to {resolved:?}"),
                );
                if let Some(any) = resolved {
                    counts.resolved_handle_count += 1;
                    counts.check(any.narrow::<views::CCitadelPlayerPawn>().is_some(), || {
                        format!("resolved hero pawn {any:?} did not narrow")
                    });
                }
            }
        }
    });
}

#[test]
fn real_accessors_read_what_the_decoder_decodes_on_the_corpus() -> TestResult {
    let (mut pawn_count, mut controller_count) = (0, 0);
    let (mut read_count, mut resolved_handle_count) = (0, 0);
    for report in reports()? {
        let demo_name = &report.name;
        let counts = &report.accessors;
        assert!(
            counts.mismatches.is_empty(),
            "{demo_name}: accessors differ: {:#?}",
            counts.mismatches
        );
        pawn_count += counts.pawn_count;
        controller_count += counts.controller_count;
        read_count += counts.read_count;
        resolved_handle_count += counts.resolved_handle_count;
    }
    assert!(pawn_count > 0, "no pawn view was made");
    assert!(controller_count > 0, "no controller view was made");
    assert!(read_count > 0, "no accessor was read");
    assert!(resolved_handle_count > 0, "no handle was resolved");
    Ok(())
}
