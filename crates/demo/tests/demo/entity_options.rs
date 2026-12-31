use std::ops::Range;

use soular_bitstream::BITS_PER_BYTE;
use soular_corpus::DemoSelection;
use soular_demo::entities::{
    ClassFilter, DecodeMode, Entities, EntityChangeKind, EntityError, EntityOptions, FieldValue,
    PreviousValues,
};
use soular_demo::ids::{GameTick, Tick};
use soular_demo::protobuf::{WireFields, WireValue};

use soular_demo::protos::PACKET_ENTITIES_MESSAGE_ID;
use soular_test_support::valve_names::PLAYER_CLASS_NAMES;

use crate::support::{
    CorpusDemo, ENTITY_DATA_FIELD_NUMBER, TestResult, demos, entity_reader, regression_demo,
    try_in_parallel,
};

const FILTER_CHECK_LAST_TICK: GameTick = GameTick(40_000);

fn compare_with_a_class_filter(demo: &CorpusDemo) -> TestResult {
    let name = demo.file_name();
    let last_tick = Tick::Game(FILTER_CHECK_LAST_TICK);
    let mut full = entity_reader(&demo.path, EntityOptions::default())?;
    let options = EntityOptions {
        classes: ClassFilter::only(PLAYER_CLASS_NAMES),
        ..EntityOptions::default()
    };
    let mut filtered = entity_reader(&demo.path, options)?;
    loop {
        let (full_header, filtered_header) = (
            full.next_header_up_to(last_tick)?,
            filtered.next_header_up_to(last_tick)?,
        );
        assert_eq!(full_header, filtered_header, "{name}: same messages");
        if full_header.is_none() {
            return Ok(());
        }
        let (Some(full_entities), Some(filtered_entities)) = (full.entities(), filtered.entities())
        else {
            continue;
        };
        assert_eq!(
            full.entity_changes().len(),
            filtered.entity_changes().len(),
            "{name}: the same number of changes"
        );
        for (full_change, filtered_change) in full.entity_changes().zip(filtered.entity_changes()) {
            assert_eq!(
                (
                    full_change.entity_index(),
                    full_change.serial_number(),
                    full_change.kind()
                ),
                (
                    filtered_change.entity_index(),
                    filtered_change.serial_number(),
                    filtered_change.kind()
                ),
                "{name}: the same lifecycle"
            );
            let Some(filtered_entity) = filtered_entities.get(filtered_change.entity_index())
            else {
                continue;
            };
            if PLAYER_CLASS_NAMES.contains(&filtered_entity.class_name()) {
                let full_entity = full_entities
                    .get(full_change.entity_index())
                    .ok_or("the entity is missing without a filter")?;
                assert_eq!(
                    full_entity.values(),
                    filtered_entity.values(),
                    "{name}: a filtered player entity has the unfiltered values"
                );
            } else {
                assert!(
                    !filtered_entity.is_decoded(),
                    "{name}: filtered classes are skipped"
                );
            }
        }
    }
}

fn entity_data_bit_range(body: &[u8]) -> TestResult<Range<usize>> {
    for field in WireFields::new(body) {
        let field = field?;
        if let WireValue::LengthDelimited(range) = field.value
            && u64::from(field.number) == ENTITY_DATA_FIELD_NUMBER
        {
            return Ok(range.start * BITS_PER_BYTE..range.end * BITS_PER_BYTE);
        }
    }
    Err("no entity data".into())
}

#[test]
fn previous_values_are_the_values_fields_had_before_each_change() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let name = demo.file_name();
    let options = EntityOptions {
        previous_values: PreviousValues::Kept,
        ..EntityOptions::default()
    };
    let mut reader = entity_reader(&demo.path, options)?;
    let mut before: Option<Entities> = None;
    let mut entity_message_count = 0_u64;
    let mut checked_value_count = 0_u64;
    while let Some(header) = reader.next_header()? {
        let Some(entities) = reader.entities() else {
            continue;
        };
        if header.message_id != PACKET_ENTITIES_MESSAGE_ID {
            continue;
        }
        entity_message_count += 1;
        if let Some(before) = before.take() {
            for change in reader.entity_changes() {
                if change.kind() != EntityChangeKind::Updated {
                    continue;
                }
                let paths = change.paths();
                let previous_values = change.previous_values().ok_or("no previous values")?;
                assert_eq!(
                    previous_values.len(),
                    paths.len(),
                    "{name}: one previous value per path"
                );
                let entity_before = before
                    .get(change.entity_index())
                    .ok_or("no entity before")?;
                for (position, (path, previous)) in paths.iter().zip(previous_values).enumerate() {
                    if paths[..position]
                        .iter()
                        .any(|earlier| path.starts_with(earlier))
                    {
                        continue;
                    }
                    let expected = entity_before.value_at(path).map(FieldValue::to_owned_value);
                    assert_eq!(previous.as_ref(), expected.as_ref(), "{name}: {path}");
                    checked_value_count += 1;
                }
            }
        }
        if entity_message_count.is_multiple_of(300) {
            before = Some(entities.clone());
        }
    }
    assert!(
        checked_value_count > 0,
        "{name}: {checked_value_count} previous values checked"
    );
    Ok(())
}

#[test]
fn a_class_filter_keeps_the_same_state_for_the_kept_classes() -> TestResult {
    try_in_parallel(&demos(DemoSelection::Tracked)?, compare_with_a_class_filter)?;
    Ok(())
}

#[test]
fn lenient_mode_skips_a_corrupted_entity_by_its_payload_size_and_keeps_going() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let name = demo.file_name();
    let mut reader = entity_reader(&demo.path, EntityOptions::default())?;
    let lenient_options = EntityOptions {
        mode: DecodeMode::Lenient,
        ..EntityOptions::default()
    };
    let mut lenient_reader = entity_reader(&demo.path, lenient_options)?;
    let mut entity_message_count = 0;
    let (before, lenient_before, body) = loop {
        let header = reader.next_header()?.ok_or("the demo ended")?;
        assert_eq!(
            lenient_reader.next_header()?,
            Some(header),
            "{name}: readers in step"
        );
        if header.message_id == PACKET_ENTITIES_MESSAGE_ID && reader.entities().is_some() {
            entity_message_count += 1;
        }
        if entity_message_count == 2000 {
            break (
                reader.entities().ok_or("no entities")?.clone(),
                lenient_reader.entities().ok_or("no entities")?.clone(),
                reader.read_body()?.to_vec(),
            );
        }
    };
    let mut expected = before.clone();
    expected.apply(&body)?;
    let first_entity_index = expected
        .changes()
        .next()
        .ok_or("no changes")?
        .entity_index();
    let entity_data_bits = entity_data_bit_range(&body)?;
    let corrupted = (entity_data_bits.start + 9..entity_data_bits.start + 40).find_map(|bit| {
        let mut corrupted = body.clone();
        corrupted[bit / BITS_PER_BYTE] ^= 1 << (bit % BITS_PER_BYTE);
        let mut strict = before.clone();
        matches!(
            strict.apply(&corrupted),
            Err(EntityError::PayloadSizeMismatch { .. }
                | EntityError::Field { .. }
                | EntityError::FieldPaths { .. })
        )
        .then_some(corrupted)
    });
    let corrupted =
        corrupted.ok_or_else(|| format!("{name}: no bit flip broke the first entity"))?;
    let mut lenient = lenient_before;
    lenient.apply(&corrupted)?;
    assert_eq!(lenient.skipped().len(), 1, "{name}: one entity skipped");
    assert_eq!(
        lenient.skipped()[0].location.entity_index,
        first_entity_index,
        "{name}: the corrupted entity is the one skipped"
    );
    assert!(
        !lenient.get(first_entity_index).unwrap().is_decoded(),
        "{name}: the skipped entity is not decoded"
    );
    assert_eq!(
        lenient.changes().len(),
        expected.changes().len(),
        "{name}: every change is still reported"
    );
    for change in expected.changes().skip(1) {
        let (Some(expected_entity), Some(lenient_entity)) = (
            expected.get(change.entity_index()),
            lenient.get(change.entity_index()),
        ) else {
            continue;
        };
        let entity_index = change.entity_index();
        assert_eq!(
            expected_entity.values(),
            lenient_entity.values(),
            "{name}: entity {entity_index} should have the strict values"
        );
    }
    Ok(())
}
