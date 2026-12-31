use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};
use soular_definitions::{
    GameData, NativeMessageCandidate, NativeMessagePayload, NativeMessageSource,
    ProtoPayloadWitness, ProtoSourceBundle, ProtoSourceEvidence,
};
use soular_ids::{GameVersion, Sha256};
use soular_jobs::Pool;
use soular_schema_builder::{
    GameLibrary, LibraryImage, NativeMessageError, Rva, extract_native_messages,
    extract_proto_library, extract_proto_set,
};
use soular_test_support::{
    QualificationComponent, TemporaryDirectory, TestResult, game_is_required,
    write_qualification_report,
};

use crate::field_path_qualification::file_position;
use crate::library_store::LibraryStore;
use crate::paths::workspace_stores;
use crate::schema_builder::SCHEMA_BUILD_MEMORY_ESTIMATE_BYTES;

struct Source {
    evidence: ProtoSourceEvidence,
    versions: Vec<GameVersion>,
}

struct SourceQualification {
    report: serde_json::Value,
    reader: Option<ReaderEvidence>,
}

struct ReaderEvidence {
    library_sha256: Sha256,
    witness_sha256: Sha256,
    calls: Vec<usize>,
}

struct Controls {
    original: Vec<u8>,
    image: LibraryImage,
    source: ProtoSourceEvidence,
    expected: NativeMessageSource,
    directory: TemporaryDirectory,
}

impl Controls {
    fn new(name: &str) -> TestResult<Option<Self>> {
        let Some((path, source)) = stored_sources()?
            .into_iter()
            .filter(|(_, source)| source.evidence.library_name == "server.dll")
            .max_by_key(|(_, source)| source.versions.iter().max().copied())
        else {
            return Ok(None);
        };
        let original = std::fs::read(&path)?;
        let image = LibraryImage::open(&path)?;
        let expected = extract_native_messages("server.dll", &image, &source.evidence)?;
        Ok(Some(Self {
            original,
            image,
            source: source.evidence,
            expected,
            directory: TemporaryDirectory::new(name)?,
        }))
    }

    fn extract(
        &self,
        changed: &[u8],
    ) -> TestResult<Result<NativeMessageSource, NativeMessageError>> {
        let destination = self.directory.path().join("source.dll");
        std::fs::write(&destination, changed)?;
        let image = LibraryImage::open(&destination)?;
        let mut source = self.source.clone();
        source.library_sha256 = image.source_sha256();
        Ok(extract_native_messages(
            &source.library_name,
            &image,
            &source,
        ))
    }

    fn candidate(&self, id: u32) -> TestResult<&NativeMessageCandidate> {
        self.expected
            .candidates
            .iter()
            .find(|candidate| candidate.message_id == id)
            .ok_or_else(|| format!("no native candidate for ID{id}").into())
    }
}

#[test]
fn every_imported_native_source_qualifies_all_wrapper_payloads_and_preserves_ambiguity()
-> TestResult {
    let sources: Vec<_> = sources()?.into_iter().collect();
    let qualified = Pool::shared()?.try_map(
        &sources,
        |_| SCHEMA_BUILD_MEMORY_ESTIMATE_BYTES,
        |(path, source)| qualify_source(path, source),
    )?;
    let mut reports = Vec::with_capacity(qualified.len());
    let mut readers = BTreeMap::new();
    for source in qualified {
        if let Some(reader) = source.reader {
            readers.insert(reader.library_sha256, (reader.witness_sha256, reader.calls));
        }
        reports.push(source.report);
    }
    for (library, (witness, calls)) in &readers {
        let (origin, expected) = readers.get(witness).ok_or("missing transport witness")?;
        assert_eq!(witness, origin, "{library}: indirect reader witness");
        assert_eq!(
            calls, expected,
            "{library}: parser calls diverge from {witness}"
        );
    }
    assert!(!reports.is_empty() || !game_is_required());
    write_qualification_report(
        QualificationComponent::NativeSources,
        &serde_json::to_vec(
            &serde_json::json!({ "schema_version": 1, "proof": "static_factory_metadata", "active_dispatch": "unproved", "inner_codecs": "unproved", "source_count": reports.len(), "sources": reports }),
        )?,
    )?;
    Ok(())
}

#[test]
fn native_message_ids_factories_rtti_and_unused_bytes_are_independent_controls() -> TestResult {
    let Some(controls) = Controls::new("native-message-id-controls")? else {
        return Ok(());
    };
    let ping = controls.candidate(312)?;
    let mut changed = controls.original.clone();
    let mut decoder = Decoder::with_ip(
        64,
        &controls.image.bytes()[ping.id_getter.function_rva as usize..],
        u64::from(ping.id_getter.function_rva),
        DecoderOptions::NONE,
    );
    let instruction = decoder.decode();
    assert_eq!(instruction.op1_kind(), OpKind::Immediate32);
    let offsets = decoder.get_constant_offsets(&instruction);
    patch_u32(
        &controls.original,
        &mut changed,
        instruction.ip() + u64::try_from(offsets.immediate_offset())?,
        313,
    )?;
    assert!(matches!(
        controls.extract(&changed)?,
        Err(NativeMessageError::ContradictoryId { .. })
    ));

    let mut changed = controls.original.clone();
    let registration = &ping.registrations[0];
    let replacement = controls
        .expected
        .candidates
        .iter()
        .find(|candidate| {
            candidate.declared_payload_type == "CCitadelUserMsg_GetDamageStatsResponse"
        })
        .ok_or("damage response missing")?
        .registrations[0]
        .factory_rva;
    let instruction = rip_argument(
        &controls.image,
        registration.function_rva,
        registration.call_rva,
        Register::R8,
        registration.factory_rva,
    )?;
    patch_relative(&controls.original, &mut changed, instruction, replacement)?;
    let actual = controls.extract(&changed)??;
    assert!(matches!(
        candidate(&actual, 312)?.payload,
        NativeMessagePayload::Unresolved { .. }
    ));

    let mut changed = controls.original.clone();
    patch_u32(
        &controls.original,
        &mut changed,
        u64::from(ping.rtti.subobjects[0].locator_rva) + 20,
        0,
    )?;
    assert!(matches!(
        controls.extract(&changed)?,
        Err(NativeMessageError::InvalidRtti { .. })
    ));

    let mut changed = controls.original.clone();
    changed[0x40] ^= 0xa5;
    let actual = controls.extract(&changed)??;
    assert_eq!(actual.candidates, controls.expected.candidates);
    assert_ne!(actual.library_sha256, controls.expected.library_sha256);
    Ok(())
}

#[test]
fn metadata_entries_helper_interiors_and_adapter_serializers_cannot_be_substituted() -> TestResult {
    let Some(controls) = Controls::new("native-message-metadata-controls")? else {
        return Ok(());
    };
    let ping = payload(controls.candidate(312)?)?;
    let getter = function_instructions(&controls.image, ping.metadata_getter_rva)?;
    let entry = getter
        .iter()
        .find(|instruction| {
            instruction.mnemonic() == Mnemonic::Lea
                && instruction.op0_register() == Register::R9
                && instruction.is_ip_rel_memory_operand()
        })
        .copied()
        .ok_or("metadata entry argument missing")?;
    let mut changed = controls.original.clone();
    let target = u32::try_from(entry.ip_rel_memory_address())?
        .checked_add(16)
        .ok_or("entry overflow")?;
    patch_relative(&controls.original, &mut changed, entry, target)?;
    assert!(matches!(
        controls.extract(&changed)?,
        Err(NativeMessageError::ContradictoryPayload { .. })
    ));

    let helper = getter
        .iter()
        .find(|instruction| {
            instruction.flow_control() == FlowControl::Call
                && instruction.op0_kind() == OpKind::NearBranch64
        })
        .copied()
        .ok_or("metadata helper missing")?;
    let mut changed = controls.original.clone();
    patch_relative(
        &controls.original,
        &mut changed,
        helper,
        ping.metadata_helper_rva
            .checked_add(1)
            .ok_or("helper overflow")?,
    )?;
    let actual = controls.extract(&changed)??;
    assert!(matches!(
        candidate(&actual, 312)?.payload,
        NativeMessagePayload::Unresolved { .. }
    ));

    let adapter = controls.candidate(148)?;
    let NativeMessagePayload::Adapter { underlying, .. } = &adapter.payload else {
        return Err("expected qualified adapter".into());
    };
    let mut changed = controls.original.clone();
    let slot = underlying
        .protobuf_vtable_rva
        .checked_add(11 * 8)
        .ok_or("vtable overflow")?;
    let replacement = preferred_base(&controls.original)?
        .checked_add(u64::from(ping.metadata_getter_rva))
        .ok_or("pointer overflow")?;
    let position = file_position(&controls.original, Rva(slot))?;
    changed[position..position + 8].copy_from_slice(&replacement.to_le_bytes());
    assert!(matches!(
        controls.extract(&changed)?,
        Err(NativeMessageError::ContradictoryPayload { .. })
    ));
    Ok(())
}

#[test]
fn tls_normalization_requires_the_actual_pe_index_and_epoch_slot() -> TestResult {
    let Some(controls) = Controls::new("native-message-tls-controls")? else {
        return Ok(());
    };
    let ping = payload(controls.candidate(312)?)?;
    let position = file_position(&controls.original, Rva(ping.metadata_tls_directory_rva))?;
    let template_va = u64::from_le_bytes(controls.original[position..position + 8].try_into()?);
    let word = u32::try_from(
        template_va
            .checked_sub(preferred_base(&controls.original)?)
            .ok_or("TLS image base mismatch")?,
    )?
    .checked_add(ping.metadata_tls_offset_bytes)
    .ok_or("TLS offset overflow")?;
    let mut changed = controls.original.clone();
    patch_u32(&controls.original, &mut changed, u64::from(word), 0)?;
    let actual = controls.extract(&changed)??;
    assert!(matches!(
        candidate(&actual, 312)?.payload,
        NativeMessagePayload::Unresolved { .. }
    ));
    Ok(())
}

#[test]
fn the_installed_engine_qualifies_core_message_factories_and_adapter_bases() -> TestResult {
    let installation = crate::paths::game_root();
    let engine_path = installation.join(GameLibrary::Engine.relative_path());
    if !engine_path.is_file() {
        assert!(!game_is_required(), "{} is required", engine_path.display());
        return Ok(());
    }
    let server = LibraryImage::open(&installation.join(GameLibrary::Server.relative_path()))?;
    let engine = LibraryImage::open(&engine_path)?;
    let extraction = extract_proto_set(&[("server.dll", &server), ("engine2.dll", &engine)])?;
    let source = extraction
        .sources
        .iter()
        .find(|source| source.library_name == "engine2.dll")
        .ok_or("engine source absent")?;
    let actual = extract_native_messages("engine2.dll", &engine, source)?;
    for id in [4, 40, 41, 44, 45, 55] {
        assert!(matches!(
            candidate(&actual, id)?.payload,
            NativeMessagePayload::Protobuf(_) | NativeMessagePayload::Adapter { .. }
        ));
    }
    assert!(
        actual
            .candidates
            .iter()
            .all(|candidate| !matches!(candidate.payload, NativeMessagePayload::Unresolved { .. }))
    );
    let engine_candidate = candidate(&actual, 74)?;
    let factory = function_instructions(&engine, engine_candidate.registrations[0].factory_rva)?;
    let callee = factory
        .iter()
        .rev()
        .find(|instruction| {
            instruction.flow_control() == FlowControl::Call
                && instruction.op0_kind() == OpKind::NearBranch64
        })
        .ok_or("constructor helper absent")?;
    let helper_rva = u32::try_from(callee.near_branch_target())?;
    let mut decoder = Decoder::with_ip(
        64,
        &engine.bytes()[helper_rva as usize..],
        u64::from(helper_rva),
        DecoderOptions::NONE,
    );
    let first = decoder.decode();
    assert!(first.len() >= 3);
    let original = std::fs::read(&engine_path)?;
    let mut changed = original.clone();
    let position = file_position(&original, Rva(helper_rva))?;
    changed[position..position + first.len()].fill(0x90);
    changed[position..position + 3].copy_from_slice(&[0x45, 0x31, 0xc9]);
    let directory = TemporaryDirectory::new("engine-constructor-clobber")?;
    let path = directory.path().join("engine2.dll");
    std::fs::write(&path, changed)?;
    let engine = LibraryImage::open(&path)?;
    let mut source = source.clone();
    source.library_sha256 = engine.source_sha256();
    let actual = extract_native_messages("engine2.dll", &engine, &source)?;
    assert!(matches!(
        candidate(&actual, 74)?.payload,
        NativeMessagePayload::Unresolved { .. }
    ));
    Ok(())
}

fn qualify_source(path: &Path, source: &Source) -> TestResult<SourceQualification> {
    let image = LibraryImage::open(path)?;
    let actual = extract_native_messages(&source.evidence.library_name, &image, &source.evidence)?;
    assert_ne!(actual.candidates.len(), 0, "{:?}", source.versions);
    assert_eq!(actual.library_sha256, image.source_sha256());
    for candidate in &actual.candidates {
        assert_eq!(candidate.message_id, candidate.id_getter.value);
        assert_ne!(candidate.registrations.len(), 0);
        assert!(
            candidate
                .registrations
                .iter()
                .all(|site| site.message_id == candidate.message_id)
        );
        match &candidate.payload {
            NativeMessagePayload::Protobuf(witness) => assert_ne!(witness.type_name.len(), 0),
            NativeMessagePayload::Adapter { protobuf_base, .. } => {
                assert_eq!(protobuf_base.equivalent_slots, (1..17).collect::<Vec<_>>());
            }
            NativeMessagePayload::Unresolved { problem } => panic!(
                "{:?}: {}: {problem:?}",
                source.versions, candidate.template_name
            ),
        }
    }
    if actual.library_name == "server.dll" {
        assert_eq!(
            payload(candidate(&actual, 312)?)?.type_name,
            "CCitadelUserMsg_PingWheel"
        );
        assert_eq!(
            payload(candidate(&actual, 79)?)?.type_name,
            "CSVCMsg_UserCommands"
        );
        let ambiguous: BTreeSet<_> = actual
            .candidates
            .iter()
            .filter(|candidate| candidate.message_id == 317)
            .map(|candidate| payload(candidate).map(|witness| witness.type_name.as_str()))
            .collect::<TestResult<_>>()?;
        assert_eq!(
            ambiguous,
            BTreeSet::from([
                "CCitadelUserMsg_ChatEvent",
                "CCitadelUserMsg_GetDamageStatsResponse"
            ])
        );
    }
    let reader = if actual.library_name == "networksystem.dll" {
        let transport = actual
            .transport
            .as_ref()
            .ok_or("missing network transport")?;
        let body = function_instructions(&image, transport.reader_rva)?;
        let calls: Vec<_> = body
            .iter()
            .enumerate()
            .filter(|(_, instruction)| {
                instruction.flow_control() == FlowControl::Call
                    && instruction.op0_kind() == OpKind::NearBranch64
                    && instruction.near_branch_target() == u64::from(transport.parse_helper_rva)
            })
            .map(|(index, _)| index)
            .collect();
        assert!(!calls.is_empty(), "{:?}", source.versions);
        Some(ReaderEvidence {
            library_sha256: actual.library_sha256,
            witness_sha256: transport.qualification_source_sha256,
            calls,
        })
    } else {
        None
    };
    Ok(SourceQualification {
        report: source_report(&actual, &source.versions),
        reader,
    })
}

fn source_report(source: &NativeMessageSource, versions: &[GameVersion]) -> serde_json::Value {
    let ordinary_count = source
        .candidates
        .iter()
        .filter(|candidate| matches!(candidate.payload, NativeMessagePayload::Protobuf(_)))
        .count();
    let adapter_count = source
        .candidates
        .iter()
        .filter(|candidate| matches!(candidate.payload, NativeMessagePayload::Adapter { .. }))
        .count();
    serde_json::json!({
        "library_name": source.library_name,
        "library_sha256": source.library_sha256,
        "versions": versions,
        "family_sha256": source.family_sha256,
        "family_source_sha256": source.family_source_sha256,
        "candidate_count": source.candidates.len(),
        "ordinary_count": ordinary_count,
        "adapter_count": adapter_count,
        "unresolved_count": source.candidates.len() - ordinary_count - adapter_count,
        "transport": source.transport,
    })
}

fn sources() -> TestResult<BTreeMap<PathBuf, Source>> {
    let mut sources = stored_sources()?;
    let libraries = LibraryStore::new(workspace_stores().root());
    let game_data = GameData::from_directory(workspace_stores().root())?;
    let stored_versions = libraries.versions()?;
    for version in game_data.versions.entries().keys() {
        if !stored_versions.contains_key(version) {
            assert!(!game_is_required(), "{version} is absent");
            continue;
        }
        let path = libraries.library_of_version(*version, GameLibrary::Engine)?;
        if let Some(source) = sources.get_mut(&path) {
            if !source.versions.contains(version) {
                source.versions.push(*version);
            }
        } else {
            let image = LibraryImage::open(&path)?;
            let extracted = extract_proto_library("engine2.dll", &image)?;
            sources.insert(
                path,
                Source {
                    evidence: extracted.source,
                    versions: vec![*version],
                },
            );
        }
    }
    Ok(sources)
}

fn stored_sources() -> TestResult<BTreeMap<PathBuf, Source>> {
    let libraries = LibraryStore::new(workspace_stores().root());
    let stored_versions = libraries.versions()?;
    let game_data = GameData::from_directory(workspace_stores().root())?;
    let mut sources = BTreeMap::<PathBuf, Source>::new();
    for (version, entry) in game_data.versions.entries() {
        if !stored_versions.contains_key(version) {
            assert!(!game_is_required(), "{version} is absent");
            continue;
        }
        let bundle = ProtoSourceBundle::from_store(&game_data.store, &entry.proto_source_sha256)?;
        for evidence in bundle.libraries {
            let library = match evidence.library_name.as_str() {
                "server.dll" => GameLibrary::Server,
                "networksystem.dll" => GameLibrary::NetworkSystem,
                "engine2.dll" => GameLibrary::Engine,
                _ => continue,
            };
            let path = libraries.library_of_version(*version, library)?;
            sources
                .entry(path)
                .or_insert_with(|| Source {
                    evidence,
                    versions: Vec::new(),
                })
                .versions
                .push(*version);
        }
    }
    Ok(sources)
}

fn candidate(source: &NativeMessageSource, id: u32) -> TestResult<&NativeMessageCandidate> {
    candidate_by_id(source, id)
}
fn candidate_by_id(source: &NativeMessageSource, id: u32) -> TestResult<&NativeMessageCandidate> {
    source
        .candidates
        .iter()
        .find(|candidate| candidate.message_id == id)
        .ok_or_else(|| format!("missing native message{id}").into())
}
fn payload(candidate: &NativeMessageCandidate) -> TestResult<&ProtoPayloadWitness> {
    match &candidate.payload {
        NativeMessagePayload::Protobuf(witness) => Ok(witness),
        NativeMessagePayload::Adapter { underlying, .. } => Ok(underlying),
        NativeMessagePayload::Unresolved { problem } => {
            Err(format!("unresolved payload: {problem:?}").into())
        }
    }
}

fn rip_argument(
    image: &LibraryImage,
    start: u32,
    end: u32,
    register: Register,
    target: u32,
) -> TestResult<Instruction> {
    let instructions = Decoder::with_ip(
        64,
        &image.bytes()[start as usize..end as usize],
        u64::from(start),
        DecoderOptions::NONE,
    );
    instructions
        .into_iter()
        .filter(|instruction| {
            instruction.mnemonic() == Mnemonic::Lea
                && instruction.op0_register() == register
                && instruction.is_ip_rel_memory_operand()
                && instruction.ip_rel_memory_address() == u64::from(target)
        })
        .last()
        .ok_or_else(|| "native code argument absent".into())
}

fn patch_relative(
    original: &[u8],
    changed: &mut [u8],
    instruction: Instruction,
    target: u32,
) -> TestResult {
    let position = file_position(original, Rva(u32::try_from(instruction.ip())?))?;
    let mut decoder = Decoder::with_ip(
        64,
        &original[position..position + instruction.len()],
        instruction.ip(),
        DecoderOptions::NONE,
    );
    let parsed = decoder.decode();
    let offsets = decoder.get_constant_offsets(&parsed);
    let offset = if parsed.is_ip_rel_memory_operand() {
        assert_eq!(offsets.displacement_size(), 4);
        offsets.displacement_offset()
    } else {
        assert_eq!(offsets.immediate_size(), 4);
        offsets.immediate_offset()
    };
    let relative = i32::try_from(i64::from(target) - i64::try_from(instruction.next_ip())?)?;
    changed[position + offset..position + offset + 4].copy_from_slice(&relative.to_le_bytes());
    Ok(())
}

fn patch_u32(original: &[u8], changed: &mut [u8], position: u64, value: u32) -> TestResult {
    let position = file_position(original, Rva(u32::try_from(position)?))?;
    changed[position..position + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn function_instructions(image: &LibraryImage, function: u32) -> TestResult<Vec<Instruction>> {
    let mut instructions = Vec::new();
    for range in image.runtime_function_ranges(Rva(function)) {
        let ip = u64::try_from(range.start)?;
        let bytes = image
            .bytes()
            .get(range)
            .ok_or("runtime function outside image")?;
        instructions.extend(Decoder::with_ip(64, bytes, ip, DecoderOptions::NONE));
    }
    if instructions.is_empty() {
        return Err("expected a bounded runtime function".into());
    }
    Ok(instructions)
}

fn preferred_base(original: &[u8]) -> TestResult<u64> {
    let pe = usize::try_from(read_u32(original, 0x3c)?)?;
    Ok(u64::from_le_bytes(original[pe + 48..pe + 56].try_into()?))
}

fn read_u32(bytes: &[u8], position: usize) -> TestResult<u32> {
    Ok(u32::from_le_bytes(
        bytes[position..position + 4].try_into()?,
    ))
}
