use soular_definitions::{GameData, SchemaBundle, StoredSendTables, workspace_stores};
use soular_demo::entities::{Entities, EntityView, FieldValue};
use soular_schemas::ViewSet;
use soular_schemas::verify::{Tables, TypedValue};
use soular_test_support::TestResult;

use crate::support::{REPORTED_MISMATCH_COUNT, reports};

#[derive(Debug, Default)]
pub(super) struct Counts {
    value_count: u64,
    mismatches: Vec<String>,
}

impl Counts {
    fn mismatch(&mut self, mismatch: String) {
        if self.mismatches.len() < REPORTED_MISMATCH_COUNT {
            self.mismatches.push(mismatch);
        }
    }
}

pub(super) fn check_state(
    view_set: ViewSet,
    entities: &Entities,
    counts: &mut Counts,
) -> TestResult {
    let tables = view_set
        .verify_tables()
        .ok_or("verify.bin does not decode")?;
    let layout = entities.schema().layout_fingerprint();
    if layout != view_set.layout() {
        counts.mismatch(format!(
            "the demo's layout is {layout}, view set {} expects {}",
            view_set.name(),
            view_set.layout()
        ));
    }
    for entity in entities.iter().filter(EntityView::is_decoded) {
        check_entity(tables, entity, counts);
    }
    Ok(())
}

fn check_entity(tables: Tables<'_>, entity: EntityView<'_>, counts: &mut Counts) {
    let untyped = entity.values();
    let Some(typed) = tables.values(entity) else {
        counts.mismatch(format!("no typed view of {}", entity.class_name()));
        return;
    };
    if typed.len() != untyped.len() {
        counts.mismatch(format!(
            "{}: {} typed values, {} untyped",
            entity.class_name(),
            typed.len(),
            untyped.len()
        ));
    }
    for ((typed_path, typed_value), (untyped_path, untyped_value)) in typed.iter().zip(&untyped) {
        counts.value_count += 1;
        if typed_path.as_slice() != untyped_path.components()
            || !is_same_value(typed_value, untyped_value)
        {
            counts.mismatch(format!(
                "{}: typed {typed_value:?} at {typed_path:?}, untyped {untyped_value:?} at {:?}",
                entity.class_name(),
                untyped_path.components()
            ));
        }
    }
}

fn is_same_value(typed: &TypedValue<'_>, untyped: &FieldValue<'_>) -> bool {
    match (typed, untyped) {
        (TypedValue::Bool(typed), FieldValue::Bool(untyped))
        | (TypedValue::Presence(typed), FieldValue::Presence(untyped)) => typed == untyped,
        (TypedValue::ElementCount(typed), FieldValue::ElementCount(untyped)) => typed == untyped,
        (TypedValue::Float(typed), FieldValue::Float(untyped)) => *typed == untyped.to_bits(),
        (TypedValue::Floats(typed), FieldValue::Floats(untyped)) => typed
            .iter()
            .copied()
            .eq(untyped.as_slice().iter().map(|float| float.to_bits())),
        (TypedValue::Bytes(typed), FieldValue::String(untyped) | FieldValue::Bytes(untyped)) => {
            typed == untyped
        }
        (
            TypedValue::Integer {
                value,
                width_bits,
                is_wrapping,
            },
            FieldValue::Signed(sent),
        ) => is_same_integer(*value, *width_bits, *is_wrapping, i128::from(*sent)),
        (
            TypedValue::Integer {
                value,
                width_bits,
                is_wrapping,
            },
            FieldValue::Unsigned(sent),
        ) => is_same_integer(*value, *width_bits, *is_wrapping, i128::from(*sent)),
        _ => false,
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "`is_wrapping` is read from the verify tables, not chosen by the caller"
)]
fn is_same_integer(typed: i128, width_bits: u32, is_wrapping: bool, sent: i128) -> bool {
    if typed == sent {
        return true;
    }
    let modulus = 1_i128 << width_bits;
    is_wrapping && sent < 0 && sent >= -(modulus / 2) && sent.rem_euclid(modulus) == typed
}

#[test]
fn the_verify_interpreter_matches_decoded_values_at_sampled_corpus_states() -> TestResult {
    for report in reports()? {
        let demo_name = &report.name;
        let counts = &report.verify;
        assert!(counts.value_count > 0, "{demo_name}: no value was compared");
        assert!(
            counts.mismatches.is_empty(),
            "{demo_name}: typed reads differ: {:#?}",
            counts.mismatches
        );
    }
    Ok(())
}

#[test]
fn every_view_set_has_complete_verify_tables_for_its_stored_classes() -> TestResult {
    let game_data = GameData::from_directory(workspace_stores().root())?;
    for view_set in ViewSet::ALL {
        let tables = view_set
            .verify_tables()
            .ok_or_else(|| format!("{}: verify.bin does not decode", view_set.name()))?;
        let version = *view_set.game_versions().first().ok_or("empty view set")?;
        let entry = game_data
            .versions
            .get(version)
            .ok_or("view set has no version entry")?;
        let bundle = SchemaBundle::from_store(&game_data.store, &entry.schema_bundle_sha256)?;
        let stored = StoredSendTables::from_store(&game_data.store, &bundle.send_tables_sha256)?;
        assert_eq!(
            tables.classes.len(),
            stored.classes.len(),
            "{version}: class count"
        );
        for (name, class) in stored.classes.iter().zip(tables.classes) {
            let serializer = stored
                .serializers
                .iter()
                .filter(|serializer| serializer.name == *name)
                .max_by_key(|serializer| serializer.version);
            assert_eq!(
                class.row.is_some(),
                serializer.is_some(),
                "{version}: {name}: row"
            );
            assert_eq!(
                class.fields.len(),
                serializer.map_or(0, |serializer| serializer.fields.len()),
                "{version}: {name}: field count"
            );
            if let Some(row) = class.row {
                let mut columns: Vec<_> = class.fields.iter().map(|(column, _)| *column).collect();
                columns.sort_unstable();
                assert_eq!(
                    columns,
                    (0..u32::try_from(class.fields.len())?).collect::<Vec<_>>(),
                    "{version}: {name}: columns are not a complete permutation"
                );
                for (column, _) in &class.fields {
                    assert!(
                        std::panic::catch_unwind(|| soular_schemas::location(
                            tables.view_tables,
                            row,
                            *column
                        ))
                        .is_ok(),
                        "{version}: {name}: column {column} of row {row} is outside tables.bin"
                    );
                }
            }
        }
        for &version in view_set.game_versions() {
            let entry = game_data
                .versions
                .get(version)
                .ok_or("view set has an unknown version")?;
            assert_eq!(view_set.sha256(), entry.schema_bundle_sha256, "{version}");
            assert_eq!(
                ViewSet::from_game_version(version),
                Some(view_set),
                "{version}"
            );
        }
    }
    Ok(())
}

#[test]
fn every_supported_inventory_schema_publishes_the_owned_vector_and_team_slot_mask() -> TestResult {
    let stores = workspace_stores();
    let store = soular_definitions::GameDataStore::new(stores.root());
    let versions = soular_definitions::VersionTable::from_directory(stores.root())?;
    let mut checked = std::collections::BTreeSet::new();
    for (build, entry) in versions.entries() {
        if !checked.insert(entry.schema_bundle_sha256) {
            continue;
        }
        let schema = SchemaBundle::from_store(&store, &entry.schema_bundle_sha256)?;
        let tables = StoredSendTables::from_store(&store, &schema.send_tables_sha256)?;
        for (class, node, field, expected_type) in [
            (
                "CCitadelPlayerController",
                Some("m_PlayerDataGlobal"),
                "m_vecUpgrades",
                "CNetworkUtlVectorBase< CUtlStringToken >",
            ),
            (
                "CCitadelTeam",
                None,
                "m_nFlexSlotsUnlocked",
                "EFlexSlotTypes_t",
            ),
        ] {
            let actual = tables
                .serializers
                .iter()
                .filter(|serializer| serializer.name == class)
                .flat_map(|serializer| &serializer.fields)
                .find(|member| member.send_node.as_deref() == node && member.name == field)
                .map(|member| member.field_type.as_str());
            assert_eq!(actual, Some(expected_type), "{build}: {class}.{field}");
        }
    }
    Ok(())
}
