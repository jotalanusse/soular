use iced_x86::{Decoder, DecoderOptions, FlowControl, OpKind};
use soular_definitions::NativeFieldPathRole;
use soular_schema_builder::{
    GameLibrary, LibraryImage, NativeFieldPathError, Rva, qualify_field_path_codebook,
};
use soular_test_support::field_path_codes::NATIVE_OPERATIONS;
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::library_store::imported_copies;

pub(crate) fn file_position(bytes: &[u8], position: Rva) -> TestResult<usize> {
    let pe_header = usize::try_from(read_u32(bytes, 0x3c)?)?;
    let file_header = pe_header + 4;
    let section_count = usize::from(read_u16(bytes, file_header + 2)?);
    let optional_size_bytes = usize::from(read_u16(bytes, file_header + 16)?);
    let section_table = file_header + 20 + optional_size_bytes;
    for index in 0..section_count {
        let header = section_table + index * 40;
        let virtual_start = read_u32(bytes, header + 12)?;
        let file_size_bytes = read_u32(bytes, header + 16)?;
        let file_start = read_u32(bytes, header + 20)?;
        if let Some(offset) = position.0.checked_sub(virtual_start)
            && offset < file_size_bytes
        {
            return Ok(usize::try_from(
                file_start
                    .checked_add(offset)
                    .ok_or("file position overflow")?,
            )?);
        }
    }
    Err("the mutation target is not file-backed".into())
}

#[test]
fn every_imported_source_qualifies_all_native_field_path_codes_and_handlers() -> TestResult {
    for (path, versions) in imported_copies(GameLibrary::NetworkSystem)?.unwrap_or_default() {
        let image = LibraryImage::open(&path)?;
        let codebook = qualify_field_path_codebook(&image)?;
        assert_eq!(
            codebook.source_sha256,
            image.source_sha256(),
            "{versions:?}"
        );
        assert_eq!(codebook.max_depth, 10, "{versions:?}");
        assert_eq!(
            codebook.operations.len(),
            NATIVE_OPERATIONS.len(),
            "{versions:?}"
        );
        for (index, (actual, (name, weight, stream))) in codebook
            .operations
            .iter()
            .zip(NATIVE_OPERATIONS)
            .enumerate()
        {
            let expected_bits = stream
                .bytes()
                .enumerate()
                .fold(0_u32, |bits, (index, value)| {
                    bits | (u32::from(value - b'0') << index)
                });
            assert_eq!(actual.id, u32::try_from(index)?, "{versions:?}");
            assert_eq!(actual.name, name, "{versions:?}");
            assert_eq!(actual.raw_weight, i32::try_from(weight)?, "{versions:?}");
            assert_eq!(actual.code_bits, expected_bits, "{versions:?}: {name}");
            assert_eq!(
                usize::from(actual.code_size_bits),
                stream.len(),
                "{versions:?}: {name}"
            );
        }
    }
    Ok(())
}

#[test]
fn contradictory_ids_and_handler_routes_fail_but_unused_bytes_do_not() -> TestResult {
    let Some(sources) = imported_copies(GameLibrary::NetworkSystem)? else {
        return Ok(());
    };
    let path = sources
        .into_keys()
        .next()
        .ok_or("no imported networksystem source")?;
    let original = std::fs::read(&path)?;
    let image = LibraryImage::open(&path)?;
    let expected = qualify_field_path_codebook(&image)?;
    let directory = TemporaryDirectory::new("native-field-path-controls")?;
    let destination = directory.path().join("networksystem.dll");

    let mut changed = original.clone();
    let id_position = file_position(
        &original,
        Rva(expected.name_table_rva)
            .checked_add(24)
            .ok_or("ID position overflow")?,
    )?;
    changed[id_position..id_position + 4].copy_from_slice(&99_u32.to_le_bytes());
    std::fs::write(&destination, &changed)?;
    assert!(matches!(
        qualify_field_path_codebook(&LibraryImage::open(&destination)?),
        Err(NativeFieldPathError::Candidates {
            role: "name table",
            candidate_count: 0
        })
    ));

    let mut changed = original.clone();
    let pointer_position = file_position(
        &original,
        Rva(expected.handler_table_rva)
            .checked_add(8)
            .ok_or("handler position overflow")?,
    )?;
    let pointer = u64::from_le_bytes(original[pointer_position..pointer_position + 8].try_into()?);
    let base = pointer
        .checked_sub(u64::from(expected.operations[0].decoder_rva))
        .ok_or("invalid image base")?;
    let wrong = base
        .checked_add(u64::from(expected.operations[1].decoder_rva))
        .ok_or("handler pointer overflow")?;
    changed[pointer_position..pointer_position + 8].copy_from_slice(&wrong.to_le_bytes());
    std::fs::write(&destination, &changed)?;
    assert!(matches!(
        qualify_field_path_codebook(&LibraryImage::open(&destination)?),
        Err(NativeFieldPathError::UnsupportedDecoder {
            operation_id: 0,
            ..
        })
    ));

    for position in [
        0x40,
        file_position(
            &original,
            Rva(expected.name_table_rva)
                .checked_add(12)
                .ok_or("padding position overflow")?,
        )?,
    ] {
        let mut changed = original.clone();
        changed[position] ^= 0xa5;
        std::fs::write(&destination, &changed)?;
        let actual = qualify_field_path_codebook(&LibraryImage::open(&destination)?)?;
        assert_ne!(actual.source_sha256, expected.source_sha256);
        assert_eq!(actual.operations, expected.operations);
        assert_eq!(actual.functions, expected.functions);
        assert_eq!(actual.family_sha256, expected.family_sha256);
    }
    Ok(())
}

#[test]
fn operand_calls_require_the_correct_helper_and_its_exact_entry() -> TestResult {
    let Some(sources) = imported_copies(GameLibrary::NetworkSystem)? else {
        return Ok(());
    };
    let path = sources
        .into_keys()
        .next()
        .ok_or("no imported networksystem source")?;
    let original = std::fs::read(&path)?;
    let image = LibraryImage::open(&path)?;
    let codebook = qualify_field_path_codebook(&image)?;
    let function = Rva(codebook.operations[36].decoder_rva);
    let next = Rva(codebook.operations[37].decoder_rva);
    let bytes = image
        .bytes()
        .get(function.0 as usize..next.0 as usize)
        .ok_or("unordered native decoder functions")?;
    let mut decoder = Decoder::with_ip(64, bytes, u64::from(function.0), DecoderOptions::NONE);
    let mut calls = Vec::new();
    while decoder.can_decode() {
        let instruction = decoder.decode();
        if instruction.flow_control() == FlowControl::Call
            && instruction.op0_kind() == OpKind::NearBranch64
            && instruction.near_branch_target()
                == u64::from(codebook.functions[&NativeFieldPathRole::Uvarint32])
        {
            calls.push((instruction, decoder.get_constant_offsets(&instruction)));
        }
    }
    assert_eq!(calls.len(), 1);
    let (call, offsets) = calls[0];
    assert_eq!(offsets.immediate_size(), 4);
    let immediate = Rva(u32::try_from(
        call.ip() + u64::try_from(offsets.immediate_offset())?,
    )?);
    let position = file_position(&original, immediate)?;
    let directory = TemporaryDirectory::new("native-field-path-helper-control")?;
    let destination = directory.path().join("networksystem.dll");
    for target in [
        Rva(codebook.functions[&NativeFieldPathRole::Ubitvar]),
        Rva(codebook.functions[&NativeFieldPathRole::Uvarint32])
            .checked_add(1)
            .ok_or("helper position overflow")?,
    ] {
        let relative = i64::from(target.0) - i64::try_from(call.next_ip())?;
        let mut changed = original.clone();
        changed[position..position + 4].copy_from_slice(&i32::try_from(relative)?.to_le_bytes());
        std::fs::write(&destination, &changed)?;
        assert!(matches!(
            qualify_field_path_codebook(&LibraryImage::open(&destination)?),
            Err(NativeFieldPathError::UnsupportedDecoder {
                operation_id: 36,
                ..
            })
        ));
    }
    Ok(())
}

fn read_u16(bytes: &[u8], position: usize) -> TestResult<u16> {
    Ok(u16::from_le_bytes(
        bytes
            .get(position..position + 2)
            .ok_or("truncated PE field")?
            .try_into()?,
    ))
}

fn read_u32(bytes: &[u8], position: usize) -> TestResult<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(position..position + 4)
            .ok_or("truncated PE field")?
            .try_into()?,
    ))
}
