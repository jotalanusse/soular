mod baselines;
mod failures;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::rc::Rc;

use prost::Message;
use soular_corpus::DemoSelection;
use soular_demo::entities::{
    Entities, EntityChangeKind, EntityError, EntityOptions, EntityReader, FieldPath,
};
use soular_demo::events::{Event, EventReader, MessageSelection};
use soular_demo::frames::{CommandKind, Frame, FrameReader, FullPacketPosition};
use soular_demo::ids::{ClassId, EntityIndex, GameTick, MessageId, Tick};
use soular_demo::messages::{MessageReader, MessageSource, PacketMessageReader};
use soular_demo::protos::c_demo_string_tables::{ItemsT, TableT};
use soular_demo::protos::{
    CDemoFullPacket, CDemoPacket, CDemoStringTables, CREATE_STRING_TABLE_MESSAGE_ID,
    LEGACY_GAME_EVENT_MESSAGE_ID, PACKET_ENTITIES_MESSAGE_ID,
};
use soular_demo::tables::{StringTableError, StringTableOptions, StringTableReader, StringTables};
use soular_demo::{Demo, DemoError};
use soular_test_support::field_path_codes::FINISH;
use soular_test_support::{BitWriter, FULL_PACKET_INTERVAL_TICKS};

use crate::support::{
    CorpusDemo, INSTANCE_BASELINE_TABLE_NAME, ReplaySource, TestResult, demos, entity_reader,
    first_full_packets, packet_body, packet_entities_body, push_frame, read_prefix,
    regression_demo, signon_prefix, synthetic_demo, try_in_parallel, with_frame,
};

const SEEKS_PER_DEMO: u32 = 5;
const TICKS_READ_AFTER_A_SEEK: u32 = 300;
const SEEK_TARGET_STEP_TICKS: u32 = 977;

struct Continuation {
    tick: GameTick,
    entities: Entities,
    tables: StringTables,
}

fn read_up_to(
    reader: &mut EntityReader<impl Read>,
    tick: GameTick,
    written_since_creation: &mut HashSet<(EntityIndex, FieldPath)>,
) -> TestResult {
    while let Some(header) = reader.next_header_up_to(Tick::Game(tick))? {
        if header.message_id != PACKET_ENTITIES_MESSAGE_ID {
            continue;
        }
        let entities = reader.entities().ok_or("entities without a schema")?;
        for change in reader.entity_changes() {
            match change.kind() {
                EntityChangeKind::Created
                | EntityChangeKind::Entered
                | EntityChangeKind::Deleted => {
                    written_since_creation
                        .retain(|(entity_index, _)| *entity_index != change.entity_index());
                }
                EntityChangeKind::Updated => {
                    let entity = entities
                        .get(change.entity_index())
                        .ok_or("an updated entity is missing")?;
                    for path in change.paths() {
                        if entities
                            .schema()
                            .may_change_without_updates(entity.class_id(), path)
                        {
                            written_since_creation.insert((change.entity_index(), *path));
                        }
                    }
                }
                EntityChangeKind::Left => {}
            }
        }
    }
    Ok(())
}

fn named_legacy_event_count(events: &mut EventReader<impl MessageSource>) -> TestResult<usize> {
    let mut named_event_count = 0;
    while let Some(timed) = events.next_event()? {
        if let Event::LegacyGameEvent(event) = timed.event {
            if event.name.is_none() {
                return Err(format!("a legacy event at {} has no name", timed.tick).into());
            }
            named_event_count += 1;
        }
    }
    Ok(named_event_count)
}

fn assert_same_state(
    name: &str,
    tick: GameTick,
    straight: &EntityReader<impl Read>,
    sought: &EntityReader<impl Read>,
    written_since_creation: &HashSet<(EntityIndex, FieldPath)>,
) -> TestResult {
    assert_same_contents(
        name,
        tick,
        straight,
        sought.entities(),
        sought.string_tables(),
        written_since_creation,
    )
}

fn assert_same_contents(
    name: &str,
    tick: GameTick,
    straight: &EntityReader<impl Read>,
    sought_entities: Option<&Entities>,
    sought_tables: &StringTables,
    written_since_creation: &HashSet<(EntityIndex, FieldPath)>,
) -> TestResult {
    let (Some(straight_entities), Some(sought_entities)) = (straight.entities(), sought_entities)
    else {
        return Err(format!("{name}: no entities at tick {tick}").into());
    };
    let schema = straight_entities.schema();
    let unexplained: Vec<_> = straight_entities
        .differences_from(sought_entities)
        .into_iter()
        .filter(|difference| {
            difference.path.is_none_or(|path| {
                !schema.may_change_without_updates(difference.class_id, &path)
                    || written_since_creation.contains(&(difference.entity_index, path))
            })
        })
        .map(|difference| {
            (
                schema
                    .class(difference.class_id)
                    .map(|class| class.name.clone()),
                difference
                    .path
                    .and_then(|path| schema.field_name(difference.class_id, &path)),
            )
        })
        .collect();
    assert!(
        unexplained.is_empty(),
        "{name}: entities after seeking to {tick}: {unexplained:?}"
    );
    assert_same_tables(name, tick, straight.string_tables(), sought_tables);
    Ok(())
}

fn assert_same_tables(name: &str, tick: GameTick, straight: &StringTables, sought: &StringTables) {
    assert_eq!(
        straight.len(),
        sought.len(),
        "{name}: table count after seeking to {tick}"
    );
    for (straight_table, sought_table) in straight.iter().zip(sought.iter()) {
        let table_name = straight_table.name();
        assert_eq!(
            (
                straight_table.id(),
                table_name,
                straight_table.value_layout()
            ),
            (
                sought_table.id(),
                sought_table.name(),
                sought_table.value_layout()
            ),
            "{name}: table inventory after seeking to {tick}"
        );
        assert_eq!(
            straight_table.rows(),
            sought_table.rows(),
            "{name}: rows of {table_name} after seeking to {tick}"
        );
    }
}

fn seek_targets(
    positions: &[FullPacketPosition],
    last_tick: u32,
) -> TestResult<BTreeSet<GameTick>> {
    let GameTick(last_full_packet_tick) = positions.last().ok_or("no full packets")?.tick;
    let mut targets: BTreeSet<_> = (1..=SEEKS_PER_DEMO)
        .map(|step| {
            GameTick(
                last_full_packet_tick / (SEEKS_PER_DEMO + 1) * step
                    + step * SEEK_TARGET_STEP_TICKS % FULL_PACKET_INTERVAL_TICKS,
            )
        })
        .collect();
    for position in [
        positions.first().ok_or("no first full packet")?,
        &positions[positions.len() / 2],
        positions.last().ok_or("no last full packet")?,
    ] {
        for target in [
            position.tick.0.saturating_sub(1),
            position.tick.0,
            position.tick.0 + 1,
        ] {
            if target > 0 && target <= last_tick {
                targets.insert(GameTick(target));
            }
        }
    }
    targets.extend([
        GameTick(last_tick.saturating_sub(1).max(1)),
        GameTick(last_tick),
    ]);
    Ok(targets)
}

fn check_demo(demo: &CorpusDemo) -> TestResult<u32> {
    let name = demo.file_name();
    let replay = ReplaySource::new(&demo.path)?;
    let opened = replay.open()?;
    let last_tick = u32::try_from(
        opened
            .info()
            .playback
            .and_then(|playback| playback.tick_count)
            .ok_or("no playback tick count")?,
    )?;
    let mut frames = opened.into_frame_reader();
    let positions = frames.full_packet_index()?.positions();
    let mut targets = seek_targets(positions, last_tick)?.into_iter().peekable();
    let mut straight = replay.open()?.into_entity_reader(EntityOptions::default());
    let mut sought = replay.open()?.into_entity_reader(EntityOptions::default());
    let mut written = HashSet::new();
    let mut pending = VecDeque::<Continuation>::new();
    let mut checked_state_count = 0;
    while let Some(target) = targets.next() {
        read_up_to(&mut straight, target, &mut written)?;
        sought.seek(target)?;
        assert!(
            sought.entity_changes().is_empty(),
            "{name}: no changes after a seek"
        );
        assert_same_state(&name, target, &straight, &sought, &written)?;
        checked_state_count += 1;

        let later = GameTick((target.0 + TICKS_READ_AFTER_A_SEEK).min(last_tick));
        sought.read_to_end_of(later)?;
        let next_target = targets.peek().copied().unwrap_or(GameTick(last_tick));
        while let Some(state) = pending.pop_front_if(|state| state.tick <= next_target) {
            read_up_to(&mut straight, state.tick, &mut written)?;
            assert_same_contents(
                &name,
                state.tick,
                &straight,
                Some(&state.entities),
                &state.tables,
                &written,
            )?;
            checked_state_count += 1;
        }
        if later <= next_target {
            read_up_to(&mut straight, later, &mut written)?;
            assert_same_state(&name, later, &straight, &sought, &written)?;
            checked_state_count += 1;
        } else {
            pending.push_back(Continuation {
                tick: later,
                entities: sought
                    .entities()
                    .ok_or("no entities after continuing a seek")?
                    .clone(),
                tables: sought.string_tables().clone(),
            });
        }
    }
    assert!(
        pending.is_empty(),
        "{name}: all seek continuations were checked"
    );
    Ok(checked_state_count)
}

#[test]
fn seeking_gives_the_state_of_reading_straight_to_the_tick() -> TestResult {
    let demos = demos(DemoSelection::Tracked)?;
    let checked_state_count: u32 = try_in_parallel(&demos, check_demo)?.into_iter().sum();
    assert!(
        demos.is_empty() || checked_state_count > 0,
        "seeks were checked"
    );
    Ok(())
}

#[test]
fn seeking_before_the_first_full_packet_is_an_error() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let mut reader = entity_reader(&demo.path, EntityOptions::default())?;
    assert!(matches!(
        reader.seek(GameTick(0)),
        Err(DemoError::NoFullPacketAtOrBefore { tick: GameTick(0) })
    ));
    Ok(())
}

fn second_full_packet_tick(replay: &ReplaySource<'_>) -> TestResult<GameTick> {
    let mut frames = replay.open()?.into_frame_reader();
    let positions = frames.full_packet_index()?.positions();
    Ok(positions.get(1).ok_or("no second full packet")?.tick)
}

#[test]
fn every_reader_can_seek_after_reading_with_next_message() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let name = demo.file_name();
    let replay = ReplaySource::new(&demo.path)?;
    let target = second_full_packet_tick(&replay)?;
    let is_past_target = |tick: Tick| tick >= Tick::Game(target);

    let mut message_reader = replay.open()?.into_message_reader();
    while let Some(message) = message_reader.next_message()? {
        if is_past_target(message.tick) {
            break;
        }
    }
    message_reader.seek(target)?;

    let mut string_table_reader = replay
        .open()?
        .into_string_table_reader(StringTableOptions::default());
    while let Some(message) = string_table_reader.next_message()? {
        if is_past_target(message.tick) {
            break;
        }
    }
    string_table_reader.seek(target)?;

    let mut entity_reader = replay.open()?.into_entity_reader(EntityOptions::default());
    while let Some(message) = entity_reader.next_message()? {
        if is_past_target(message.tick) {
            break;
        }
    }
    entity_reader.seek(target)?;
    assert!(
        entity_reader.entities().is_some(),
        "{name}: entities after the seek"
    );
    Ok(())
}

#[test]
fn events_after_a_first_read_that_seeks_are_decoded_with_their_names() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let name = demo.file_name();
    let replay = ReplaySource::new(&demo.path)?;
    let target = second_full_packet_tick(&replay)?;
    let selection = || MessageSelection::new(["CMsgSource1LegacyGameEvent"]);

    let mut message_events = replay
        .open()?
        .into_message_reader()
        .with_events(selection()?);
    message_events.source_mut().seek(target)?;
    let message_count = named_legacy_event_count(&mut message_events)?;

    let mut table_events = replay.open()?.into_event_reader(selection()?);
    table_events.source_mut().seek(target)?;
    let table_count = named_legacy_event_count(&mut table_events)?;

    let mut entity_events = replay
        .open()?
        .into_entity_reader(EntityOptions::default())
        .with_events(selection()?);
    entity_events.seek(target)?;
    let entity_count = named_legacy_event_count(&mut entity_events)?;

    assert!(message_count > 0, "{name}: legacy events after the seek");
    assert_eq!(
        (message_count, table_count),
        (entity_count, entity_count),
        "{name}: every reader gives the same legacy events after the seek"
    );
    Ok(())
}

fn first_error(reader: &mut impl MessageSource) -> TestResult<DemoError> {
    loop {
        match reader.next_header() {
            Ok(Some(_)) => {}
            Ok(None) => return Err("the demo ends without an error".into()),
            Err(error) => return Ok(error),
        }
    }
}
