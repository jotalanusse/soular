use std::collections::BTreeMap;
use std::path::Path;

use iced_x86::{Decoder, DecoderOptions, Mnemonic};
use serde::Deserialize;

use soular_definitions::{ExtractedProtoSet, GameData, workspace_stores};
use soular_ids::{GameVersion, Sha256};
use soular_schema_builder::{
    LibraryImage, NativeProtoError, NativeProtoProblem, extract_proto_set,
};
use soular_store::{ManifestKind, Stores};
use soular_test_support::{TemporaryDirectory, TestResult, game_is_required};

#[derive(Deserialize)]
struct DepotManifest {
    files: BTreeMap<String, StoredLibrary>,
}

#[derive(Deserialize)]
struct StoredLibrary {
    sha256: Sha256,
}

fn server_hash(stores: &Stores, version: GameVersion) -> TestResult<Sha256> {
    let manifest: DepotManifest = serde_json::from_slice(&std::fs::read(
        stores.manifest(version, ManifestKind::Libraries),
    )?)?;
    Ok(manifest.files.get("server.dll").ok_or("no server")?.sha256)
}

fn descriptors(set: &ExtractedProtoSet) -> BTreeMap<&str, &[u8]> {
    set.files()
        .iter()
        .map(|file| (file.name.as_str(), file.descriptor.as_slice()))
        .collect()
}

fn unique_position(bytes: &[u8], needle: &[u8]) -> TestResult<usize> {
    let mut positions = bytes
        .windows(needle.len())
        .enumerate()
        .filter_map(|(position, candidate)| (candidate == needle).then_some(position));
    let first = positions.next().ok_or("the native bytes are absent")?;
    if positions.next().is_some() {
        return Err("the native bytes are ambiguous".into());
    }
    Ok(first)
}

fn copy_image(directory: &Path, bytes: &[u8]) -> TestResult<LibraryImage> {
    let path = directory.join("server.dll");
    std::fs::write(&path, bytes)?;
    Ok(LibraryImage::open(&path)?)
}

#[test]
fn native_descriptor_extents_and_consumers_reject_contradictory_pe_copies() -> TestResult {
    let stores = workspace_stores();
    if !stores.libraries().is_dir() {
        if game_is_required() {
            return Err("the archived source libraries are required".into());
        }
        return Ok(());
    }
    let data = GameData::from_directory(stores.root())?;
    let version = data
        .versions
        .entries()
        .keys()
        .next_back()
        .ok_or("no version")?;
    let hash = server_hash(&stores, *version)?;
    let path = stores.libraries().join(format!("server/server.dll/{hash}"));
    let raw = std::fs::read(&path)?;
    let image = LibraryImage::open(&path)?;
    let extraction = extract_proto_set(&[("server.dll", &image)])?;
    let mut selected = None;
    for file in extraction.proto_set.files() {
        let start = unique_position(&raw, &file.descriptor)?;
        let end = start + file.descriptor.len();
        if raw.get(end..end + 3) == Some(&[0, 0, 0]) {
            let evidence = extraction.sources[0]
                .descriptors
                .iter()
                .find(|candidate| candidate.file_name == file.name)
                .ok_or("no descriptor evidence")?;
            selected = Some((file, evidence, end));
            break;
        }
    }
    let (file, evidence, end) = selected.ok_or("no adjacent extent-control bytes")?;
    let scratch = TemporaryDirectory::new("native-descriptor-controls")?;
    let mut adjacent = raw.clone();
    adjacent[end..end + 3].copy_from_slice(&[0x98, 0x06, 1]);
    let adjacent_image = copy_image(scratch.path(), &adjacent)?;
    let adjacent_set = extract_proto_set(&[("server.dll", &adjacent_image)])?;
    assert_eq!(
        descriptors(&extraction.proto_set),
        descriptors(&adjacent_set.proto_set)
    );
    let table = usize::try_from(evidence.table_rva)?;
    let table_position = unique_position(&raw, &image.bytes()[table..table + 24])?;
    for size_bytes in [0_i32, 1, i32::MAX] {
        let mut invalid = raw.clone();
        invalid[table_position + 4..table_position + 8].copy_from_slice(&size_bytes.to_le_bytes());
        let invalid_image = copy_image(scratch.path(), &invalid)?;
        assert!(extract_proto_set(&[("server.dll", &invalid_image)]).is_err());
    }
    let mut invalid_pointer = raw.clone();
    invalid_pointer[table_position + 8..table_position + 16].fill(0);
    let invalid_pointer_image = copy_image(scratch.path(), &invalid_pointer)?;
    assert!(matches!(
        extract_proto_set(&[("server.dll", &invalid_pointer_image)]),
        Err(NativeProtoError::InvalidTable {
            problem: NativeProtoProblem::MissingDescriptorPointer,
            ..
        })
    ));
    let consumer = evidence.consumers.first().ok_or("no consumer")?;
    let function = usize::try_from(consumer.consumer_function_rva)?;
    let function_position = unique_position(&raw, &image.bytes()[function..function + 64])?;
    let pointer_load = usize::try_from(consumer.pointer_load_rva)?;
    let mut decoder = Decoder::with_ip(
        64,
        &image.bytes()[pointer_load..pointer_load + 16],
        u64::from(consumer.pointer_load_rva),
        DecoderOptions::NONE,
    );
    let instruction = decoder.decode();
    assert_eq!(instruction.mnemonic(), Mnemonic::Mov);
    assert_eq!(instruction.memory_displacement64(), 8);
    let offsets = decoder.get_constant_offsets(&instruction);
    let displacement = function_position + pointer_load - function + offsets.displacement_offset();
    let mut wrong_consumer = raw.clone();
    match offsets.displacement_size() {
        1 => wrong_consumer[displacement] = 16,
        4 => wrong_consumer[displacement..displacement + 4].copy_from_slice(&16_u32.to_le_bytes()),
        _ => return Err("unsupported displacement encoding in the control".into()),
    }
    let wrong_consumer_image = copy_image(scratch.path(), &wrong_consumer)?;
    assert!(matches!(
        extract_proto_set(&[("server.dll", &wrong_consumer_image)]),
        Err(NativeProtoError::InvalidTable {
            problem: NativeProtoProblem::MissingConsumer,
            ..
        })
    ));
    let mut unrelated = raw.clone();
    unrelated[0x40] ^= 1;
    let unrelated_image = copy_image(scratch.path(), &unrelated)?;
    let unrelated_set = extract_proto_set(&[("server.dll", &unrelated_image)])?;
    assert_eq!(
        descriptors(&extraction.proto_set),
        descriptors(&unrelated_set.proto_set)
    );
    assert_eq!(file.descriptor.len(), evidence.descriptor_size_bytes);
    Ok(())
}
