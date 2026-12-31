use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;

use prost::Message;

use soular_corpus::{AdmittedDemo, Corpus, DemoSelection};
use soular_demo::Demo;
use soular_demo::entities::{EntityOptions, EntityReader};
use soular_demo::frames::{CommandKind, FrameReader, FullPacketPosition};
use soular_demo::ids::{GameTick, MessageId, Tick};
use soular_demo::protos::{CDemoFileHeader, CDemoPacket, ProtoSet};
use soular_test_support::{BitWriter, DemoWriter, push_uvarint};

pub(crate) use soular_corpus::{CorpusDemo, try_in_parallel};
pub(crate) use soular_test_support::TestResult;

pub(crate) const INSTANCE_BASELINE_TABLE_NAME: &str = "instancebaseline";
pub(crate) const PLAYERS_PER_MATCH: usize = 12;
pub(crate) const TICKS_PER_SECOND: f64 = 64.0;

const WIRE_TYPE_BITS: u64 = 3;
const VARINT_WIRE_TYPE: u64 = 0;
const LENGTH_DELIMITED_WIRE_TYPE: u64 = 2;
const UPDATED_ENTRIES_FIELD_NUMBER: u64 = 2;
const IS_DELTA_FIELD_NUMBER: u64 = 3;
pub(crate) const ENTITY_DATA_FIELD_NUMBER: u64 = 7;
const PAYLOAD_SIZES_FIELD_NUMBER: u64 = 13;

pub(crate) enum ReplaySource<'path> {
    Raw(&'path Path),
    Archive(Vec<u8>),
}

impl<'path> ReplaySource<'path> {
    pub(crate) fn new(path: &'path Path) -> std::io::Result<Self> {
        if soular_replay_file::is_archive(path) {
            Ok(Self::Archive(soular_replay_file::read(path)?))
        } else {
            Ok(Self::Raw(path))
        }
    }

    pub(crate) fn open(&self) -> TestResult<Demo<impl Read + Seek + '_>> {
        const BUFFER_BYTES: usize = 1 << 20;
        let input: Box<dyn ReplayInput + '_> = match self {
            Self::Raw(path) => Box::new(File::open(path)?),
            Self::Archive(bytes) => Box::new(Cursor::new(bytes.as_slice())),
        };
        Ok(Demo::new(BufReader::with_capacity(BUFFER_BYTES, input))?)
    }
}

trait ReplayInput: Read + Seek {}

impl<T: Read + Seek> ReplayInput for T {}

pub(crate) fn demos(selection: DemoSelection) -> TestResult<Vec<CorpusDemo>> {
    Ok(Corpus::open_workspace()?.present_demos(selection)?)
}

pub(crate) fn regression_demo() -> TestResult<Option<AdmittedDemo>> {
    Ok(Corpus::open_workspace()?.regression_demo()?)
}

pub(crate) fn frame_reader(path: &Path) -> TestResult<FrameReader<BufReader<File>>> {
    Ok(Demo::open(path)?.into_frame_reader())
}

pub(crate) fn entity_reader(
    path: &Path,
    options: EntityOptions,
) -> TestResult<EntityReader<BufReader<File>>> {
    Ok(Demo::open(path)?.into_entity_reader(options))
}

pub(crate) fn sequential_frames(path: &Path) -> TestResult<FrameReader<impl Read>> {
    let input = soular_replay_file::reader(path)?;
    Ok(FrameReader::new(BufReader::new(input))?)
}

pub(crate) fn first_full_packets<const COUNT: usize>(
    path: &Path,
) -> TestResult<[FullPacketPosition; COUNT]> {
    let mut reader = sequential_frames(path)?;
    let mut packets = Vec::with_capacity(COUNT);
    while packets.len() < COUNT
        && let Some(frame) = reader.next_frame()?
    {
        if let (CommandKind::FullPacket, Tick::Game(tick)) = (frame.kind, frame.tick) {
            packets.push(FullPacketPosition {
                tick,
                offset_bytes: frame.offset_bytes,
            });
        }
    }
    packets
        .try_into()
        .map_err(|_| format!("the demo has fewer than {COUNT} full packets").into())
}

pub(crate) fn signon_prefix(path: &Path) -> TestResult<Vec<u8>> {
    let mut frame_reader = sequential_frames(path)?;
    while let Some(frame) = frame_reader.next_frame()? {
        if frame.tick != Tick::Signon {
            drop(frame_reader);
            return Ok(read_prefix(path, frame.offset_bytes)?);
        }
    }
    Err("the demo ends in the signon".into())
}

pub(crate) fn read_prefix(path: &Path, size_bytes: u64) -> std::io::Result<Vec<u8>> {
    let mut prefix = Vec::new();
    soular_replay_file::reader(path)?
        .take(size_bytes)
        .read_to_end(&mut prefix)?;
    Ok(prefix)
}

pub(crate) fn with_frame(
    bytes: &[u8],
    offset_bytes: u64,
    kind: CommandKind,
    body: &[u8],
) -> TestResult<Vec<u8>> {
    let mut frame_reader = FrameReader::new(Cursor::new(bytes))?;
    frame_reader.resume_at(offset_bytes)?;
    let frame = frame_reader.next_frame()?.ok_or("no frame at the offset")?;
    frame_reader.read_body()?;
    let end_bytes = usize::try_from(frame_reader.offset_bytes())?;
    let mut copy = bytes[..usize::try_from(offset_bytes)?].to_vec();
    push_frame(&mut copy, kind, frame.tick, body)?;
    copy.extend_from_slice(&bytes[end_bytes..]);
    Ok(copy)
}

pub(crate) fn push_frame(
    bytes: &mut Vec<u8>,
    kind: CommandKind,
    tick: Tick,
    body: &[u8],
) -> TestResult {
    let raw_tick = match tick {
        Tick::Signon => u32::MAX,
        Tick::Game(GameTick(tick)) => tick,
    };
    push_uvarint(bytes, u64::from(kind.id()));
    push_uvarint(bytes, u64::from(raw_tick));
    push_uvarint(bytes, u64::try_from(body.len())?);
    bytes.extend_from_slice(body);
    Ok(())
}

pub(crate) fn packet_body(messages: &[(MessageId, Vec<u8>)]) -> TestResult<Vec<u8>> {
    let mut packet_data = BitWriter::new();
    for (message_id, body) in messages {
        packet_data
            .write_ubitvar(message_id.0)
            .write_uvarint(u64::try_from(body.len())?)
            .write_bytes(body);
    }
    Ok(CDemoPacket {
        data: Some(packet_data.into_bytes()),
    }
    .encode_to_vec())
}

pub(crate) fn packet_entities_body(
    updated_entry_count: u64,
    entity_data: &[u8],
    payload_sizes: &[u8],
) -> TestResult<Vec<u8>> {
    let mut body = Vec::new();
    for (field_number, value) in [
        (UPDATED_ENTRIES_FIELD_NUMBER, updated_entry_count),
        (IS_DELTA_FIELD_NUMBER, 1),
    ] {
        push_uvarint(&mut body, field_number << WIRE_TYPE_BITS | VARINT_WIRE_TYPE);
        push_uvarint(&mut body, value);
    }
    for (field_number, bytes) in [
        (ENTITY_DATA_FIELD_NUMBER, entity_data),
        (PAYLOAD_SIZES_FIELD_NUMBER, payload_sizes),
    ] {
        push_uvarint(
            &mut body,
            field_number << WIRE_TYPE_BITS | LENGTH_DELIMITED_WIRE_TYPE,
        );
        push_uvarint(&mut body, u64::try_from(bytes.len())?);
        body.extend_from_slice(bytes);
    }
    Ok(body)
}

pub(crate) fn synthetic_demo(frames: &[(CommandKind, Tick, Vec<u8>)]) -> TestResult<Vec<u8>> {
    let game_version = ProtoSet::LATEST
        .game_versions()
        .last()
        .ok_or("the newest proto set has no game version")?;
    let header = CDemoFileHeader {
        game_directory: Some(format!("citadel_v{game_version}")),
        ..CDemoFileHeader::default()
    };
    let mut writer = DemoWriter::new();
    writer.frame(
        CommandKind::FileHeader.id(),
        u32::MAX,
        &header.encode_to_vec(),
    );
    let mut bytes = writer.into_bytes();
    for (kind, tick, body) in frames {
        push_frame(&mut bytes, *kind, *tick, body)?;
    }
    Ok(bytes)
}
