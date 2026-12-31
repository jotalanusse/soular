use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek};
use std::path::Path;

use soular_corpus::{StableHasher, Stage, StageResult};
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityOptions, EntityReader, FieldValue};
use soular_demo::events::{Event, EventReader, MessageSelection};
use soular_demo::frames::{CommandKind, FrameReader};
use soular_demo::ids::{PlayerSlot, Tick};
use soular_demo::messages::{MessageReader, MessageSource, PacketMessageReader};
use soular_demo::protos::{CDemoPacket, Message, ProtoSet, decode, with_proto_set};
use soular_demo::tables::{StringTableMessage, StringTableReader, StringTables};
use soular_test_support::valve_names::{BENCH_EVENT_TYPES, PLAYER_CLASS_NAMES};

pub(crate) const STAGES: [Stage<PreparedDemo>; 17] = [
    Stage {
        name: "frame_headers",
        run: frame_headers,
    },
    Stage {
        name: "frame_bodies",
        run: frame_bodies,
    },
    Stage {
        name: "packet_decode",
        run: packet_decode,
    },
    Stage {
        name: "message_walk",
        run: message_walk,
    },
    Stage {
        name: "message_reader",
        run: message_reader,
    },
    Stage {
        name: "message_headers",
        run: message_headers,
    },
    Stage {
        name: "string_tables",
        run: string_tables,
    },
    Stage {
        name: "modifier_changes",
        run: modifier_changes,
    },
    Stage {
        name: "string_table_reader",
        run: string_table_reader,
    },
    Stage {
        name: "string_table_headers",
        run: string_table_headers,
    },
    Stage {
        name: "hero_kill_events",
        run: hero_kill_events,
    },
    Stage {
        name: "all_events",
        run: all_events,
    },
    Stage {
        name: "players_lookup",
        run: players_lookup,
    },
    Stage {
        name: "file_message_reader",
        run: file_message_reader,
    },
    Stage {
        name: "entity_headers",
        run: entity_headers,
    },
    Stage {
        name: "entity_headers_players",
        run: entity_headers_players,
    },
    Stage {
        name: "entity_headers_no_classes",
        run: entity_headers_no_classes,
    },
];

pub(crate) struct PreparedDemo {
    file: File,
    file_bytes: Vec<u8>,
    packet_bodies: Vec<(Tick, Vec<u8>)>,
    packet_data: Vec<(Tick, Vec<u8>)>,
    proto_set: ProtoSet,
    table_messages: Vec<(StringTableMessage, Vec<u8>)>,
}

pub(crate) fn prepare(path: &Path) -> Result<PreparedDemo, Box<dyn std::error::Error>> {
    let mut file = soular_replay_file::open(path)?;
    let mut file_bytes = Vec::with_capacity(usize::try_from(file.metadata()?.len())?);
    file.read_to_end(&mut file_bytes)?;
    let mut demo = PreparedDemo {
        file,
        packet_bodies: Vec::new(),
        packet_data: Vec::new(),
        proto_set: Demo::new(std::io::Cursor::new(&file_bytes))?
            .info()
            .proto_set,
        file_bytes,
        table_messages: Vec::new(),
    };
    let mut reader = FrameReader::new(demo.file_bytes.as_slice())?;
    while let Some(frame) = reader.next_frame()? {
        if matches!(frame.kind, CommandKind::Packet | CommandKind::SignonPacket) {
            demo.packet_bodies
                .push((frame.tick, reader.read_body()?.to_vec()));
        }
    }
    for (tick, body) in &demo.packet_bodies {
        let packet_data = decode::<CDemoPacket>(body)?.data.unwrap_or_default();
        let mut packet_message_reader = PacketMessageReader::new(&packet_data, *tick);
        while let Some(message) = packet_message_reader.next_message()? {
            if let Some(table_message) = StringTableMessage::from_message_id(message.message_id) {
                demo.table_messages
                    .push((table_message, message.body.to_vec()));
            }
        }
        demo.packet_data.push((*tick, packet_data));
    }
    Ok(demo)
}

fn memory_frame_reader(
    demo: &PreparedDemo,
) -> Result<FrameReader<&[u8]>, Box<dyn std::error::Error>> {
    Ok(FrameReader::new(demo.file_bytes.as_slice())?)
}

fn frame_headers(demo: &PreparedDemo) -> StageResult {
    let mut reader = memory_frame_reader(demo)?;
    let mut checksum = 0_u64;
    while let Some(frame) = reader.next_frame()? {
        checksum = checksum.wrapping_add(frame.encoded_size_bytes as u64);
    }
    Ok(checksum)
}

fn frame_bodies(demo: &PreparedDemo) -> StageResult {
    let mut reader = memory_frame_reader(demo)?;
    let mut checksum = 0_u64;
    while let Some(frame) = reader.next_frame()? {
        if matches!(frame.kind, CommandKind::Packet | CommandKind::SignonPacket) {
            let body = reader.read_body()?;
            checksum = checksum
                .wrapping_add(body.len() as u64)
                .wrapping_add(u64::from(body.last().copied().unwrap_or_default()));
        }
    }
    Ok(checksum)
}

fn packet_decode(demo: &PreparedDemo) -> StageResult {
    let mut checksum = 0_u64;
    for (_, body) in &demo.packet_bodies {
        let packet = decode::<CDemoPacket>(body)?;
        checksum = checksum.wrapping_add(
            packet
                .data
                .map_or(0, |packet_data| packet_data.len() as u64),
        );
    }
    Ok(checksum)
}

fn message_walk(demo: &PreparedDemo) -> StageResult {
    let mut checksum = 0_u64;
    for (tick, packet_data) in &demo.packet_data {
        let mut reader = PacketMessageReader::new(packet_data, *tick);
        while let Some(message) = reader.next_message()? {
            checksum = checksum
                .wrapping_mul(31)
                .wrapping_add(u64::from(message.message_id.0))
                .wrapping_add(message.body.len() as u64)
                .wrapping_add(u64::from(message.body.last().copied().unwrap_or_default()));
        }
    }
    Ok(checksum)
}

fn message_reader(demo: &PreparedDemo) -> StageResult {
    let mut reader = MessageReader::new(memory_frame_reader(demo)?)?;
    let mut checksum = 0_u64;
    while let Some(message) = reader.next_message()? {
        checksum = checksum
            .wrapping_add(message.body.len() as u64)
            .wrapping_add(u64::from(message.message_id.0));
    }
    Ok(checksum)
}

fn message_headers(demo: &PreparedDemo) -> StageResult {
    let mut reader = MessageReader::new(memory_frame_reader(demo)?)?;
    let mut checksum = 0_u64;
    while let Some(header) = reader.next_header()? {
        checksum = checksum
            .wrapping_add(header.size_bytes as u64)
            .wrapping_add(u64::from(header.message_id.0));
    }
    Ok(checksum)
}

fn string_tables(demo: &PreparedDemo) -> StageResult {
    let mut string_tables = StringTables::new(demo.proto_set);
    let mut checksum = 0_u64;
    for (table_message, body) in &demo.table_messages {
        string_tables.apply(*table_message, body)?;
        checksum = checksum.wrapping_add(string_tables.changes().len() as u64);
    }
    Ok(checksum)
}

fn modifier_changes(demo: &PreparedDemo) -> StageResult {
    let mut string_tables = StringTables::new(demo.proto_set);
    let mut checksum = 0_u64;
    for (table_message, body) in &demo.table_messages {
        string_tables.apply(*table_message, body)?;
        checksum = checksum.wrapping_add(string_tables.changes().len() as u64);
        let changes = string_tables.modifier_changes(string_tables.changes())?;
        checksum = changes.iter().fold(checksum, |sum, change| {
            sum.wrapping_mul(31)
                .wrapping_add(u64::from(change.modifier.modifier_serial_number))
        });
    }
    Ok(checksum)
}

fn string_table_reader(demo: &PreparedDemo) -> StageResult {
    let mut reader = StringTableReader::new(memory_frame_reader(demo)?)?;
    let mut checksum = 0_u64;
    while reader.next_message()?.is_some() {
        checksum = checksum.wrapping_add(reader.row_changes().len() as u64);
    }
    Ok(checksum)
}

fn string_table_headers(demo: &PreparedDemo) -> StageResult {
    let mut reader = StringTableReader::new(memory_frame_reader(demo)?)?;
    let mut checksum = 0_u64;
    while reader.next_header()?.is_some() {
        checksum = checksum.wrapping_add(reader.row_changes().len() as u64);
    }
    Ok(checksum)
}

fn hero_kill_events(demo: &PreparedDemo) -> StageResult {
    event_pass(demo, MessageSelection::new(["CCitadelUserMsg_HeroKilled"])?)
}

fn all_events(demo: &PreparedDemo) -> StageResult {
    event_pass(demo, MessageSelection::new(BENCH_EVENT_TYPES)?)
}

fn players_lookup(demo: &PreparedDemo) -> StageResult {
    let mut reader: EventReader<StringTableReader<&[u8]>> =
        StringTableReader::new(memory_frame_reader(demo)?)?
            .with_events(MessageSelection::new(["CCitadelUserMsg_CurrencyChanged"])?);
    let mut checksum = 0_u64;
    while let Some(timed) = reader.next_event()? {
        if let Event::Message { message, .. } = timed.event
            && let Some(player_slot) =
                currency_player_slot(message).and_then(PlayerSlot::from_signed)
        {
            let player = reader.source().string_tables().player(player_slot)?;
            checksum = checksum.wrapping_add(player.map_or(0, |player| player.name.len() as u64));
        }
    }
    Ok(checksum)
}

fn currency_player_slot(message: Message) -> Option<i32> {
    with_proto_set!(message.proto_set(), protos => {
        let Ok(protos::Message::CCitadelUserMsgCurrencyChanged(change)) =
            protos::Message::try_from(message)
        else {
            return None;
        };
        change.userid
    })
}

fn file_message_reader(demo: &PreparedDemo) -> StageResult {
    let mut file = demo.file.try_clone()?;
    file.rewind()?;
    let mut reader = Demo::from_file(file)?.into_message_reader();
    let mut checksum = 0_u64;
    while let Some(message) = reader.next_message()? {
        checksum = checksum
            .wrapping_add(message.body.len() as u64)
            .wrapping_add(u64::from(message.message_id.0));
    }
    Ok(checksum)
}

fn entity_headers(demo: &PreparedDemo) -> StageResult {
    entity_pass(demo, ClassFilter::All)
}

fn entity_headers_players(demo: &PreparedDemo) -> StageResult {
    entity_pass(demo, ClassFilter::only(PLAYER_CLASS_NAMES))
}

fn entity_headers_no_classes(demo: &PreparedDemo) -> StageResult {
    entity_pass(demo, ClassFilter::only(Vec::<String>::new()))
}

fn event_pass(demo: &PreparedDemo, selection: MessageSelection) -> StageResult {
    let mut reader = StringTableReader::new(memory_frame_reader(demo)?)?.with_events(selection);
    let mut checksum = 0_u64;
    while let Some(timed) = reader.next_event()? {
        checksum = checksum
            .wrapping_mul(31)
            .wrapping_add(timed.event.type_name().len() as u64);
    }
    Ok(checksum)
}

fn entity_pass(demo: &PreparedDemo, classes: ClassFilter) -> StageResult {
    let options = EntityOptions {
        classes,
        ..EntityOptions::default()
    };
    let mut reader = EntityReader::with_options(memory_frame_reader(demo)?, options)?;
    let mut checksum = 0_u64;
    while reader.next_header()?.is_some() {
        if reader.entities().is_some() {
            for change in reader.entity_changes() {
                checksum = checksum
                    .wrapping_mul(31)
                    .wrapping_add(change.kind() as u64)
                    .wrapping_add(change.paths().len() as u64);
            }
        }
    }
    if let Some(entities) = reader.entities() {
        let mut hasher = StableHasher::default();
        for entity in entities.iter() {
            entity.entity_index().hash(&mut hasher);
            for (path, value) in entity.values() {
                path.components().hash(&mut hasher);
                hash_value(&value, &mut hasher);
            }
        }
        checksum ^= hasher.finish();
    }
    Ok(checksum)
}

fn hash_value(value: &FieldValue<'_>, hasher: &mut StableHasher) {
    match value {
        FieldValue::Bool(value) | FieldValue::Presence(value) => value.hash(hasher),
        FieldValue::Signed(value) => value.hash(hasher),
        FieldValue::Unsigned(value) => value.hash(hasher),
        FieldValue::Float(value) => value.to_bits().hash(hasher),
        FieldValue::Floats(floats) => {
            for value in floats.as_slice() {
                value.to_bits().hash(hasher);
            }
        }
        FieldValue::String(bytes) | FieldValue::Bytes(bytes) => bytes.hash(hasher),
        FieldValue::ElementCount(element_count) => element_count.hash(hasher),
    }
}
