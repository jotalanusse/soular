use std::path::PathBuf;

use iced_x86::{Decoder, DecoderOptions, Instruction};
use soular_ids::GameVersion;
use soular_schema_builder::{
    Anchor, EntityClassLink, GameLibrary, LibraryImage, NetworkFieldNames, Rva, SchemaBuilderError,
    SchemaClassSource, ServerAnchors,
};
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::field_path_qualification::file_position;
use crate::library_store::{LibraryStore, MissingGame, imported_copies};
use crate::paths::workspace_stores;

const OLDER_SOURCE_FAMILY_GAME_VERSION: GameVersion = GameVersion(6701);

#[test]
fn every_imported_source_binds_the_entity_list_link_to_registration_and_traversal() -> TestResult {
    let mut failures = Vec::new();
    for (path, versions) in imported_copies(GameLibrary::Server)?.unwrap_or_default() {
        let image = LibraryImage::open(&path)?;
        let anchors = ServerAnchors::find(&image)?;
        match EntityClassLink::find(&image, anchors.entity_class_list) {
            Ok(actual) => assert_eq!(actual.next_offset_bytes, 0x108, "{versions:?}"),
            Err(error) => failures.push(format!("{versions:?}: {error}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn the_older_entity_list_needs_a_separate_reviewed_source_family() -> TestResult {
    let Some(path) = older_source(GameLibrary::Server)? else {
        return Ok(());
    };
    let image = LibraryImage::open(&path)?;
    let anchors = ServerAnchors::find(&image)?;
    assert!(matches!(
        EntityClassLink::find(&image, anchors.entity_class_list),
        Err(SchemaBuilderError::AnchorNotFound {
            anchor: Anchor::EntityClassList,
            ..
        })
    ));
    Ok(())
}

#[test]
fn every_imported_schema_source_proves_the_declared_class_relationship() -> TestResult {
    let mut failures = Vec::new();
    for (path, versions) in imported_copies(GameLibrary::SchemaSystem)?.unwrap_or_default() {
        let image = LibraryImage::open(&path)?;
        match SchemaClassSource::find(&image) {
            Ok(binding) => assert_eq!(
                (
                    binding.declared_type_offset_bytes,
                    binding.declared_type_back_offset_bytes
                ),
                (0x58, 0x20),
                "{versions:?}"
            ),
            Err(error) => failures.push(format!("{versions:?}: {error}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn contradictory_schema_factory_and_class_members_are_rejected() -> TestResult {
    let Some(sources) = imported_copies(GameLibrary::SchemaSystem)? else {
        return Ok(());
    };
    let path = sources
        .into_keys()
        .next()
        .ok_or("no schema system source")?;
    let original = std::fs::read(&path)?;
    let image = LibraryImage::open(&path)?;
    let expected = SchemaClassSource::find(&image)?;
    let directory = TemporaryDirectory::new("native-schema-class-controls")?;
    let destination = directory.path().join("schemasystem.dll");
    for position in [
        expected.factory_call,
        expected.declared_type_store,
        expected.back_pointer_store,
    ] {
        let (_, offset_bytes, width_bytes) = displacement(&image, position)?;
        assert_ne!(width_bytes, 0);
        let operand = position
            .checked_add(u32::try_from(offset_bytes)?)
            .ok_or("displacement overflow")?;
        let mut changed = original.clone();
        changed[file_position(&original, operand)?] ^= 8;
        std::fs::write(&destination, changed)?;
        assert!(
            SchemaClassSource::find(&LibraryImage::open(&destination)?).is_err(),
            "{position:?}"
        );
    }
    let mut changed = original;
    changed[0x40] ^= 0xa5;
    std::fs::write(&destination, changed)?;
    assert_eq!(
        SchemaClassSource::find(&LibraryImage::open(&destination)?)?,
        expected
    );
    Ok(())
}

#[test]
fn a_wrong_entity_link_or_list_head_cannot_qualify() -> TestResult {
    let Some(sources) = imported_copies(GameLibrary::Server)? else {
        return Ok(());
    };
    let path = sources.into_keys().next().ok_or("no server source")?;
    let original = std::fs::read(&path)?;
    let image = LibraryImage::open(&path)?;
    let anchors = ServerAnchors::find(&image)?;
    let expected = EntityClassLink::find(&image, anchors.entity_class_list)?;
    let directory = TemporaryDirectory::new("native-entity-link-controls")?;
    let destination = directory.path().join("server.dll");
    for position in [
        expected.old_head_load,
        expected.next_store,
        expected.head_store,
        expected.iterator_head_load,
        expected.iterator_next_load,
    ] {
        let (_, offset_bytes, width_bytes) = displacement(&image, position)?;
        assert!(matches!(width_bytes, 1 | 4));
        let operand = position
            .checked_add(u32::try_from(offset_bytes)?)
            .ok_or("displacement overflow")?;
        let file_offset_bytes = file_position(&original, operand)?;
        let mut changed = original.clone();
        changed[file_offset_bytes] = changed[file_offset_bytes]
            .checked_add(8)
            .ok_or("mutation overflow")?;
        std::fs::write(&destination, changed)?;
        assert!(
            EntityClassLink::find(
                &LibraryImage::open(&destination)?,
                anchors.entity_class_list
            )
            .is_err(),
            "accepted mutated entity relation at {position:?}"
        );
    }
    let mut changed = original;
    changed[0x40] ^= 0xa5;
    std::fs::write(&destination, changed)?;
    assert_eq!(
        EntityClassLink::find(
            &LibraryImage::open(&destination)?,
            anchors.entity_class_list
        )?,
        expected
    );
    Ok(())
}

#[test]
fn every_imported_source_binds_the_raw_alias_to_the_native_name_lookup() -> TestResult {
    for (path, versions) in imported_copies(GameLibrary::NetworkSystem)?.unwrap_or_default() {
        let actual = NetworkFieldNames::find(&LibraryImage::open(&path)?)?;
        assert_eq!(actual.network_name_offset_bytes, 0x48, "{versions:?}");
        assert_ne!(actual.builder, actual.getter, "{versions:?}");
    }
    Ok(())
}

#[test]
fn the_older_unhashed_field_layout_uses_the_native_alias_lookup() -> TestResult {
    let Some(path) = older_source(GameLibrary::NetworkSystem)? else {
        return Ok(());
    };
    let actual = NetworkFieldNames::find(&LibraryImage::open(&path)?)?;
    assert_eq!(actual.network_name_offset_bytes, 0x30);
    Ok(())
}

#[test]
fn a_wrong_alias_member_or_lookup_import_cannot_qualify() -> TestResult {
    let Some(sources) = imported_copies(GameLibrary::NetworkSystem)? else {
        return Ok(());
    };
    let path = sources.into_keys().next().ok_or("no network source")?;
    let original = std::fs::read(&path)?;
    let image = LibraryImage::open(&path)?;
    let expected = NetworkFieldNames::find(&image)?;
    let directory = TemporaryDirectory::new("native-field-name-controls")?;
    let destination = directory.path().join("networksystem.dll");
    for position in [
        expected.alias_read,
        expected.alias_lookup,
        expected.name_compare,
    ] {
        let (instruction, offset_bytes, width_bytes) = displacement(&image, position)?;
        assert_ne!(instruction.memory_displacement64(), 0);
        assert!(matches!(width_bytes, 1 | 4));
        let displacement_position = position
            .checked_add(u32::try_from(offset_bytes)?)
            .ok_or("displacement overflow")?;
        let file_offset_bytes = file_position(&original, displacement_position)?;
        let mut changed = original.clone();
        changed[file_offset_bytes] = changed[file_offset_bytes]
            .checked_add(8)
            .ok_or("mutation overflow")?;
        std::fs::write(&destination, &changed)?;
        assert!(
            NetworkFieldNames::find(&LibraryImage::open(&destination)?).is_err(),
            "accepted mutated role instruction at {position:?}"
        );
    }
    let mut changed = original;
    changed[0x40] ^= 0xa5;
    std::fs::write(&destination, changed)?;
    assert_eq!(
        NetworkFieldNames::find(&LibraryImage::open(&destination)?)?,
        expected
    );
    Ok(())
}

fn older_source(library: GameLibrary) -> TestResult<Option<PathBuf>> {
    let store = LibraryStore::new(workspace_stores().root());
    Ok(store
        .stored_copies(
            [OLDER_SOURCE_FAMILY_GAME_VERSION],
            library,
            MissingGame::from_environment(),
        )?
        .and_then(|copies| copies.into_keys().next()))
}

fn displacement(image: &LibraryImage, position: Rva) -> TestResult<(Instruction, usize, usize)> {
    let bytes = image
        .bytes()
        .get(position.0 as usize..)
        .ok_or("instruction is outside image")?;
    let mut decoder = Decoder::with_ip(64, bytes, u64::from(position.0), DecoderOptions::NONE);
    let instruction = decoder.decode();
    assert!(!instruction.is_invalid());
    let offsets = decoder.get_constant_offsets(&instruction);
    Ok((
        instruction,
        offsets.displacement_offset(),
        offsets.displacement_size(),
    ))
}
