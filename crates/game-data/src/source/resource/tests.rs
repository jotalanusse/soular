use proptest::prelude::*;
use soular_test_support::TestResult;

use super::super::kv3::writer::{constant, encode_uncompressed, set_word, word};
use super::*;

const BLOCK_COUNT_POSITION_BYTES: usize = 12;
const REFERENCE_ENTRY_SIZE_BYTES: usize = 16;

fn resource(version: u16, blocks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut file = Vec::new();
    file.extend(word(0));
    file.extend(HEADER_VERSION.to_le_bytes());
    file.extend(version.to_le_bytes());
    file.extend(word(HEADER_SIZE_BYTES - BLOCK_OFFSET_POSITION_BYTES));
    file.extend(word(blocks.len()));
    let mut start_bytes = entry_position(blocks.len());
    for (index, (tag, block)) in blocks.iter().enumerate() {
        file.extend(tag);
        file.extend(word(start_bytes - (entry_position(index) + 4)));
        file.extend(word(block.len()));
        start_bytes += block.len();
    }
    for (_, block) in blocks {
        file.extend(block);
    }
    let size_bytes = file.len();
    set_word(&mut file, 0, size_bytes);
    file
}

fn entry_position(index: usize) -> usize {
    HEADER_SIZE_BYTES + index * BLOCK_ENTRY_SIZE_BYTES
}

fn references(names: &[&str]) -> Vec<u8> {
    let mut block = Vec::new();
    block.extend(word(8));
    block.extend(word(names.len()));
    let mut name_position_bytes = 8 + names.len() * REFERENCE_ENTRY_SIZE_BYTES;
    for (index, name) in names.iter().enumerate() {
        block.extend(u64::try_from(index).unwrap().to_le_bytes());
        block.extend(word(
            name_position_bytes - (8 + index * REFERENCE_ENTRY_SIZE_BYTES + 8),
        ));
        block.extend(word(0));
        name_position_bytes += name.len() + 1;
    }
    for name in names {
        block.extend(name.as_bytes());
        block.push(0);
    }
    block
}

fn style(record_size_bytes: usize, text: &[u8]) -> Vec<u8> {
    let mut block = word(0).to_vec();
    block.extend(1_u16.to_le_bytes());
    block.extend(b"images/hero.png\0");
    block.extend(vec![0xaa; record_size_bytes]);
    block.extend(text);
    block
}

fn vdata() -> Vec<u8> {
    resource(
        0,
        &[
            (
                EXTERNAL_REFERENCES_TAG,
                references(&["scripts/abilities.vdata", "scripts/heroes.vdata"]),
            ),
            (DATA_TAG, encode_uncompressed(&constant(13))),
        ],
    )
}

fn refusal<T>(result: &Result<T, SourceError>) -> Option<&'static str> {
    match result {
        Err(SourceError::Invalid(reason)) => Some(*reason),
        Ok(_) | Err(_) => None,
    }
}

#[test]
fn a_vdata_resource_decodes_its_data_block_among_other_blocks() -> TestResult {
    let file = vdata();
    assert_eq!(decode_vdata(&file)?, Value::Boolean(true));
    assert_eq!(
        external_references(&file)?,
        ["scripts/abilities.vdata", "scripts/heroes.vdata"]
    );
    let mut repeated = resource(
        0,
        &[
            (*b"REDI", vec![1]),
            (*b"REDI", vec![2]),
            (DATA_TAG, encode_uncompressed(&constant(14))),
            (*b"NTRO", Vec::new()),
        ],
    );
    set_word(&mut repeated, entry_position(3) + 4, 0);
    assert_eq!(decode_vdata(&repeated)?, Value::Boolean(false));
    Ok(())
}

#[test]
fn a_vdata_header_other_than_its_size_and_version_is_refused() -> TestResult {
    let mut longer = vdata();
    longer.push(0);
    assert_eq!(
        refusal(&decode_vdata(&longer)),
        Some("resource size differs from its header")
    );
    assert_eq!(decode_resource_data(&longer)?, Value::Boolean(true));
    let mut other_header = vdata();
    other_header[4..6].copy_from_slice(&13_u16.to_le_bytes());
    assert_eq!(
        refusal(&decode_vdata(&other_header)),
        Some("unsupported VData resource version")
    );
    let mut other_version = vdata();
    other_version[6..8].copy_from_slice(&1_u16.to_le_bytes());
    assert_eq!(
        refusal(&decode_vdata(&other_version)),
        Some("unsupported VData resource version")
    );
    assert_eq!(decode_resource_data(&other_version)?, Value::Boolean(true));
    Ok(())
}

#[test]
fn a_resource_cut_short_is_refused() {
    let file = vdata();
    for size_bytes in 0..file.len() {
        assert!(
            decode_resource_data(&file[..size_bytes]).is_err(),
            "{size_bytes} bytes"
        );
    }
    let mut declared_shorter = file.clone();
    set_word(&mut declared_shorter, 0, file.len() - 1);
    assert_eq!(
        refusal(&decode_resource_data(&declared_shorter)),
        Some("resource block extends beyond the file")
    );
}

#[test]
fn a_block_directory_past_its_limits_is_refused() {
    let data_entry_bytes = entry_position(1);
    for (position_bytes, value, reason) in [
        (
            BLOCK_OFFSET_POSITION_BYTES,
            u32::MAX as usize,
            "resource block directory extends beyond the file",
        ),
        (
            BLOCK_OFFSET_POSITION_BYTES,
            4,
            "invalid resource block directory offset",
        ),
        (
            BLOCK_COUNT_POSITION_BYTES,
            u32::MAX as usize,
            "resource block directory extends beyond the file",
        ),
        (
            data_entry_bytes + 8,
            u32::MAX as usize,
            "resource block extends beyond the file",
        ),
        (
            data_entry_bytes + 4,
            0,
            "resource block overlaps its directory",
        ),
    ] {
        let mut file = vdata();
        set_word(&mut file, position_bytes, value);
        assert_eq!(
            refusal(&decode_resource_data(&file)),
            Some(reason),
            "{position_bytes}: {value}"
        );
    }
    let data = encode_uncompressed(&constant(13));
    assert_eq!(
        refusal(&decode_resource_data(&resource(
            0,
            &[(DATA_TAG, data.clone()), (DATA_TAG, data)]
        ))),
        Some("resource has a duplicate requested block")
    );
    assert_eq!(
        refusal(&decode_resource_data(&resource(
            0,
            &[(EXTERNAL_REFERENCES_TAG, references(&["a"]))]
        ))),
        Some("resource has no DATA block")
    );
}

#[test]
fn external_references_read_every_name_and_refuse_a_directory_outside_their_block() -> TestResult {
    let data = || (DATA_TAG, encode_uncompressed(&constant(13)));
    let no_references: [&str; 0] = [];
    assert_eq!(external_references(&resource(0, &[data()]))?, no_references);
    assert_eq!(
        external_references(&resource(0, &[(EXTERNAL_REFERENCES_TAG, references(&[]))]))?,
        no_references
    );
    let mut early = references(&["a", "b"]);
    set_word(&mut early, 0, 4);
    let mut too_many = references(&["a", "b"]);
    set_word(&mut too_many, 4, u32::MAX as usize);
    let mut backwards = references(&["a", "b"]);
    set_word(&mut backwards, 8 + REFERENCE_ENTRY_SIZE_BYTES + 8, 0);
    let mut unterminated = references(&["a", "b"]);
    unterminated.pop();
    for (block, reason) in [
        (early, "invalid resource reference directory"),
        (too_many, "invalid resource reference directory"),
        (backwards, "invalid resource reference offset"),
        (unterminated, "truncated source buffer"),
    ] {
        assert_eq!(
            refusal(&external_references(&resource(
                0,
                &[(EXTERNAL_REFERENCES_TAG, block), data()]
            ))),
            Some(reason)
        );
    }
    Ok(())
}

#[test]
fn a_panorama_style_skips_the_image_records_of_its_version() -> TestResult {
    for (version, record_size_bytes) in [(2, 4), (3, 8)] {
        let file = resource(version, &[(DATA_TAG, style(record_size_bytes, b"a{}"))]);
        assert_eq!(panorama_style(&file)?, "a{}", "version {version}");
    }
    assert_eq!(
        refusal(&panorama_style(&resource(
            3,
            &[(DATA_TAG, style(8, &[0xff]))]
        ))),
        Some("invalid UTF-8 in Panorama style")
    );
    Ok(())
}

proptest! {
    #[test]
    fn mutating_a_valid_resource_never_panics(
        position in any::<prop::sample::Index>(),
        replacement in any::<u8>(),
    ) {
        let mut altered = vdata();
        let position_bytes = position.index(altered.len());
        altered[position_bytes] = replacement;
        let _vdata = decode_vdata(&altered);
        let _references = external_references(&altered);
        let _style = panorama_style(&altered);
    }
}
