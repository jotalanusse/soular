use super::*;

const EVENT_STATE_CLASS_NAME: &str = "CCitadelEventState";
const ACTIVE_EVENTS_FIELD_NAME: &str = "m_vecActiveEvents";
const HALLOWEEN_2026_EVENT_ID: u64 = 2;
const LAST_HALLOWEEN_2026_GAME_VERSION: GameVersion = GameVersion(6839);
const XMAS_2026_EVENT_ID: u64 = 3;
const FIRST_XMAS_2026_GAME_VERSION: GameVersion = GameVersion(6905);

fn active_event_ids(demo: &CorpusDemo) -> TestResult<Option<Vec<u64>>> {
    let name = demo.file_name();
    let options = EntityOptions {
        classes: ClassFilter::only([EVENT_STATE_CLASS_NAME]),
        ..EntityOptions::default()
    };
    let mut reader = entity_reader(&demo.path, options)?;
    while reader.next_header()?.is_some() {
        let (Some(schema), Some(entities)) = (reader.schema(), reader.entities()) else {
            continue;
        };
        let Some(class) = schema.class_by_name(EVENT_STATE_CLASS_NAME) else {
            return Ok(None);
        };
        let Some(entity) = entities.entities_by_class(class.class_id).next() else {
            continue;
        };
        let value = |field_name: &str| -> TestResult<Option<FieldValue<'_>>> {
            Ok(entity.value(&schema.field_key(EVENT_STATE_CLASS_NAME, field_name)?))
        };
        let Some(FieldValue::ElementCount(element_count)) = value(ACTIVE_EVENTS_FIELD_NAME)? else {
            return Err(format!("{name}: {ACTIVE_EVENTS_FIELD_NAME} is not a vector").into());
        };
        return (0..element_count)
            .map(|element_index| {
                match value(&format!("{ACTIVE_EVENTS_FIELD_NAME}.{element_index}"))? {
                    Some(FieldValue::Unsigned(event_id)) => Ok(event_id),
                    other => Err(format!("{name}: element {element_index} is {other:?}").into()),
                }
            })
            .collect::<TestResult<Vec<u64>>>()
            .map(Some);
    }
    Ok(None)
}

#[test]
fn active_events_match_the_recorded_season_as_unsigned_event_ids() -> TestResult {
    let demos = demos(DemoSelection::All)?;
    let active_events = try_in_parallel(&demos, active_event_ids)?;
    for (demo, active_event_ids) in demos.iter().zip(active_events) {
        let name = demo.file_name();
        let game_version = demo.manifest_entry.game_version;
        let Some(active_event_ids) = active_event_ids else {
            continue;
        };
        let expected_event_ids: &[u64] = if game_version <= LAST_HALLOWEEN_2026_GAME_VERSION {
            &[HALLOWEEN_2026_EVENT_ID]
        } else if game_version >= FIRST_XMAS_2026_GAME_VERSION {
            &[XMAS_2026_EVENT_ID]
        } else {
            &[]
        };
        assert_eq!(
            active_event_ids, expected_event_ids,
            "{name}: the active events of {game_version}"
        );
    }
    Ok(())
}
