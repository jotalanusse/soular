use std::collections::BTreeMap;
use std::io::BufReader;

use soular_bitstream::{BITS_PER_BYTE, BitReader};
use soular_container::{CommandKind, FrameReader};
use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_definitions::{
    DataKind, ExtractedProtoSet, GameData, MessageCatalog, MessageResolution, workspace_stores,
};
use soular_ids::{GameVersion, MessageId};
use soular_protos::{MessageFields, MessageType, ProtoSet};
use soular_test_support::TestResult;

use super::compare::compare;
use super::reference::{Atom, Counts, Slot, State, parse};
use super::report::{self, CorpusEvidence, FieldInventory};
use super::{Check, Schema};

#[derive(Default, Debug)]
pub(super) struct Summary {
    pub(super) values: Counts,
    pub(super) comparisons: u64,
    pub(super) logical_bytes: u64,
    pub(super) packet_messages: u64,
    pub(super) embedded_messages: u64,
    pub(super) embedded_remainder_bytes: u64,
    pub(super) packet_tail_lengths_bits: BTreeMap<usize, u64>,
    pub(super) unqualified: BTreeMap<(u32, &'static str), (u64, u64)>,
}

pub(super) struct ReplayResult {
    pub name: String,
    pub game_version: GameVersion,
    pub summary: Summary,
    pub fields: FieldInventory,
}

struct Context {
    schema: Schema,
    proto_set: ProtoSet,
    catalog: MessageCatalog,
    types: Vec<Option<MessageType>>,
    packet_types: BTreeMap<u32, Option<usize>>,
    embedded_nodes: Vec<bool>,
}

impl Context {
    fn new(
        data: &GameData,
        demo: &CorpusDemo,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let version = demo.manifest_entry.game_version;
        let entry = data.versions.get(version).ok_or("missing version data")?;
        let proto_set = ProtoSet::from_game_version(version).ok_or("unregistered version")?;
        let schema = Schema::new(
            &ExtractedProtoSet::from_store(&data.store, &entry.proto_set_sha256)?
                .descriptor_set()?,
        )?;
        let catalog = data
            .store
            .read_json::<MessageCatalog>(DataKind::MessageCatalog, &entry.message_catalog_sha256)?;
        let mut types = vec![None; schema.nodes.len()];
        for message in proto_set.message_types() {
            types[schema.node(message.layout.name)?] = Some(*message);
        }
        let mut packet_types = BTreeMap::new();
        if proto_set.message_table().len() != catalog.entries.len() {
            return Err("generated and persisted catalog sizes differ".into());
        }
        for (&id, entry) in &catalog.entries {
            let actual = proto_set
                .describe_message(MessageId(id))
                .ok_or("catalog id missing from generated descriptions")?;
            if actual.type_name != entry.resolved_type_name() {
                return Err(format!(
                    "generated association differs from persisted catalog at id {id}"
                )
                .into());
            }
            let node = entry
                .resolved_type_name()
                .map(|name| schema.node(name))
                .transpose()?;
            packet_types.insert(id, node);
        }
        let embedded_nodes = embedded_nodes(&schema);
        Ok(Self {
            schema,
            proto_set,
            catalog,
            types,
            packet_types,
            embedded_nodes,
        })
    }

    fn check<'bytes>(
        &self,
        name: &str,
        body: &'bytes [u8],
        summary: &mut Summary,
    ) -> Check<State<'bytes>> {
        let node = self.schema.node(name)?;
        let message = self.types[node]
            .ok_or_else(|| format!("missing concrete frame or embedded type {name}"))?;
        let state = parse(body, node, &self.schema, &mut summary.values)?;
        let actual = message
            .decode(body)
            .map_err(|_| format!("typed decoder rejected {name}"))?;
        self.compare(node, &state, actual.as_ref(), body.len(), summary)?;
        self.embedded(node, &state, summary)?;
        Ok(state)
    }

    fn compare(
        &self,
        node: usize,
        state: &State<'_>,
        actual: &dyn MessageFields,
        size_bytes: usize,
        summary: &mut Summary,
    ) -> Check<()> {
        compare(&self.schema, node, state, actual, &mut summary.values)?;
        summary.comparisons += 1;
        summary.logical_bytes += u64::try_from(size_bytes).map_err(|_| "comparison byte count")?;
        Ok(())
    }

    fn embedded(&self, node: usize, state: &State<'_>, summary: &mut Summary) -> Check<()> {
        if !self.embedded_nodes[node] {
            return Ok(());
        }
        for (&number, slot) in &state.fields {
            let field = &self.schema.nodes[node].fields[&number];
            if let Some(child) = field.child {
                self.embedded_slot(child, slot, summary)?;
            } else if let Slot::Scalar(Atom::Bytes(bytes)) = slot {
                let binding = match (
                    self.schema.nodes[node].name.as_str(),
                    field.descriptor.name(),
                ) {
                    ("CMsgServerUserCmd", "data") => Some(("CCitadelUserCmdPB", *bytes, 0)),
                    ("CCitadelUserMsg_PostMatchDetails", "match_details") => {
                        Some(("CMsgMatchMetaDataContents", *bytes, 0))
                    }
                    ("CDemoSendTables", "data") => {
                        let (body, remainder_bytes) = delimited(bytes)?;
                        Some(("CSVCMsg_FlattenedSerializer", body, remainder_bytes))
                    }
                    _ => None,
                };
                if let Some((name, body, remainder_bytes)) = binding {
                    self.check(name, body, summary)?;
                    summary.embedded_messages += 1;
                    summary.embedded_remainder_bytes +=
                        u64::try_from(remainder_bytes).map_err(|_| "embedded remainder count")?;
                }
            }
        }
        Ok(())
    }

    fn embedded_slot(&self, child: usize, slot: &Slot<'_>, summary: &mut Summary) -> Check<()> {
        match slot {
            Slot::Message(state) => self.embedded(child, state, summary),
            Slot::Repeated(values) => {
                for value in values {
                    self.embedded_slot(child, value, summary)?;
                }
                Ok(())
            }
            Slot::Scalar(_) => Err("scalar in source message field".to_owned()),
        }
    }

    fn packet(
        &self,
        bytes: &[u8],
        summary: &mut Summary,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mut reader = BitReader::new(bytes);
        let mut scratch = Vec::new();
        while reader.remaining_bits() >= 14 {
            let id = reader.read_ubitvar()?;
            let size_bytes = usize::try_from(reader.read_uvarint32()?)?;
            let body = reader.read_bytes(size_bytes, &mut scratch)?;
            summary.packet_messages += 1;
            let node = self
                .packet_types
                .get(&id)
                .ok_or_else(|| format!("packet id {id} has no persisted catalog entry"))?;
            if let Some(node) = node {
                let state = parse(body, *node, &self.schema, &mut summary.values)?;
                let actual = self
                    .proto_set
                    .decode_message(MessageId(id), body)
                    .ok_or_else(|| format!("resolved id {id} has no generated dispatch"))?
                    .map_err(|_| format!("typed decoder rejected id {id}"))?;
                self.compare(*node, &state, &actual, body.len(), summary)?;
                self.embedded(*node, &state, summary)?;
            } else {
                let reason = match self.catalog.entries[&id].resolution() {
                    MessageResolution::Adapter => "adapter",
                    MessageResolution::Ambiguous => "ambiguous",
                    MessageResolution::Unresolved => "unresolved",
                    MessageResolution::Protobuf => {
                        return Err("resolved catalog entry has no schema".into());
                    }
                };
                let excluded = summary.unqualified.entry((id, reason)).or_default();
                excluded.0 += 1;
                excluded.1 += u64::try_from(size_bytes)?;
            }
        }
        *summary
            .packet_tail_lengths_bits
            .entry(reader.remaining_bits())
            .or_default() += 1;
        Ok(())
    }
}

#[test]
#[expect(
    clippy::print_stderr,
    reason = "the test reports each replay's value summary on the terminal"
)]
fn every_resolvable_replay_protobuf_matches_the_independent_value_interpreter() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let demos = corpus.present_demos(DemoSelection::All)?;
    let data = GameData::from_directory(workspace_stores().root())?;
    let mut evidence = CorpusEvidence::default();
    for replay in try_in_parallel(&demos, |demo| audit(&data, demo))? {
        let name = &replay.name;
        let summary = &replay.summary;
        assert_eq!(
            summary.values.unknown, 0,
            "{name}: unqualified protobuf fields"
        );
        assert_eq!(
            summary.embedded_remainder_bytes, 0,
            "{name}: unqualified embedded protobuf suffix"
        );
        eprintln!("{name}: {summary:?}");
        evidence.add(&replay)?;
    }
    evidence.write(&data)
}

fn audit(
    data: &GameData,
    demo: &CorpusDemo,
) -> Result<ReplayResult, Box<dyn std::error::Error + Send + Sync>> {
    let context = Context::new(data, demo)?;
    let mut summary = Summary::default();
    if report::enabled() {
        summary.values.fields = Some(BTreeMap::new());
    }
    let mut frames = FrameReader::new(BufReader::new(soular_replay_file::reader(&demo.path)?))?;
    while let Some(frame) = frames.next_frame()? {
        let body = frames.read_body()?;
        let name = frame
            .kind
            .message_type_name()
            .ok_or("unknown demo frame codec")?;
        let state = context.check(name, body, &mut summary)?;
        match frame.kind {
            CommandKind::Packet | CommandKind::SignonPacket => {
                if let Some(bytes) = byte_field(&state, 3) {
                    context.packet(bytes, &mut summary)?;
                }
            }
            CommandKind::FullPacket => {
                if let Some(Slot::Message(packet)) = state.fields.get(&2)
                    && let Some(bytes) = byte_field(packet, 3)
                {
                    context.packet(bytes, &mut summary)?;
                }
            }
            CommandKind::Stop
            | CommandKind::FileHeader
            | CommandKind::FileInfo
            | CommandKind::SyncTick
            | CommandKind::SendTables
            | CommandKind::ClassInfo
            | CommandKind::StringTables
            | CommandKind::ConsoleCommand
            | CommandKind::CustomData
            | CommandKind::CustomDataCallbacks
            | CommandKind::UserCommand
            | CommandKind::SaveGame
            | CommandKind::SpawnGroups
            | CommandKind::AnimationData
            | CommandKind::AnimationHeader
            | CommandKind::Recovery
            | CommandKind::Unknown(_) => {}
        }
    }
    let mut fields = FieldInventory::new();
    for ((node, number), evidence) in summary.values.fields.take().unwrap_or_default() {
        fields
            .entry(context.schema.nodes[node].name.clone())
            .or_default()
            .insert(number, evidence);
    }
    Ok(ReplayResult {
        name: demo.file_name(),
        game_version: demo.manifest_entry.game_version,
        summary,
        fields,
    })
}

fn byte_field<'bytes>(state: &State<'bytes>, number: u32) -> Option<&'bytes [u8]> {
    match state.fields.get(&number) {
        Some(Slot::Scalar(Atom::Bytes(bytes))) => Some(bytes),
        _ => None,
    }
}

fn delimited(bytes: &[u8]) -> Check<(&[u8], usize)> {
    let mut reader = BitReader::new(bytes);
    let size_bytes = usize::try_from(
        reader
            .read_uvarint64()
            .map_err(|_| "embedded length prefix")?,
    )
    .map_err(|_| "embedded length overflow")?;
    let prefix_size_bytes = reader.position_bits() / BITS_PER_BYTE;
    let end = prefix_size_bytes
        .checked_add(size_bytes)
        .ok_or("embedded length overflow")?;
    let body = bytes
        .get(prefix_size_bytes..end)
        .ok_or_else(|| "truncated embedded length body".to_owned())?;
    Ok((body, bytes.len() - end))
}

fn embedded_nodes(schema: &Schema) -> Vec<bool> {
    let mut selected: Vec<_> = schema
        .nodes
        .iter()
        .map(|node| {
            matches!(
                node.name.as_str(),
                "CMsgServerUserCmd" | "CCitadelUserMsg_PostMatchDetails" | "CDemoSendTables"
            )
        })
        .collect();
    loop {
        let mut changed = false;
        for (index, node) in schema.nodes.iter().enumerate() {
            if !selected[index]
                && node
                    .fields
                    .values()
                    .any(|field| field.child.is_some_and(|child| selected[child]))
            {
                selected[index] = true;
                changed = true;
            }
        }
        if !changed {
            return selected;
        }
    }
}
