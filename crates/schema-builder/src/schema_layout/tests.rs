use soular_test_support::TestResult;

use super::*;
use crate::memory::SyntheticMemory;

pub(crate) const DECLARED_CLASS_VTABLE: usize = 0x7000_0000;

pub(crate) const BEFORE_MARCH_2026: SchemaClassLayout = SchemaClassLayout {
    declared_type_offset_bytes: 0x50,
    declared_type_back_offset_bytes: 0x20,
    field_count_offset_bytes: 0x1c,
    field_list_offset_bytes: 0x28,
    metadata_count_offset_bytes: 0x1e,
    metadata_list_offset_bytes: 0x40,
};

pub(crate) fn build(memory: &mut SyntheticMemory, layout: &SchemaClassLayout) -> Vec<usize> {
    let classes = [0x10_0000_usize, 0x10_1000];
    let not_a_class = 0x10_2000_usize;
    for (index, info) in classes.iter().enumerate() {
        let declared = 0x20_0000 + index * 0x100;
        memory.set_word(info + layout.declared_type_offset_bytes, declared);
        memory.set_word(declared, DECLARED_CLASS_VTABLE);
        memory.set_word(declared + layout.declared_type_back_offset_bytes, *info);
        let name = 0xb0_0000 + index * 0x40;
        memory.set_string(name, &format!("CShapeClass{index}"));
        memory.set_word(info + TYPE_NAME_OFFSET_BYTES, name);
        memory.set_word(declared + TYPE_NAME_OFFSET_BYTES, name);
        let metadata = 0x30_0000 + index * 0x100;
        memory.set_bytes(
            info + layout.metadata_count_offset_bytes,
            &1_u16.to_le_bytes(),
        );
        memory.set_word(info + layout.metadata_list_offset_bytes, metadata);
        memory.set_word(metadata, 0x50_0000 + index * 0x40);
        memory.set_string(0x50_0000 + index * 0x40, "MIsBoxedIntegerType");
        let fields = 0x40_0000 + index * 0x100;
        memory.set_bytes(info + layout.field_count_offset_bytes, &2_u16.to_le_bytes());
        memory.set_word(info + layout.field_list_offset_bytes, fields);
        for field in 0..2 {
            let record = fields + field * SCHEMA_FIELD_RECORD_SIZE_BYTES;
            let name = 0x60_0000 + index * 0x100 + field * 0x40;
            memory.set_string(name, "m_Value");
            memory.set_word(record, name);
            let schema_type = 0x70_0000 + field * 0x40;
            memory.set_word(record + POINTER_SIZE_BYTES, schema_type);
            memory.set_word(schema_type + TYPE_NAME_OFFSET_BYTES, 0x71_0000);
            memory.set_string(0x71_0000, "uint32");
        }
    }
    vec![classes[0], not_a_class, classes[1]]
}

#[test]
fn both_known_schema_class_layouts_are_found_and_only_classes_are_returned()
-> Result<(), SchemaBuilderError> {
    let before_march_2026 = BEFORE_MARCH_2026;
    let from_march_2026 = SchemaClassLayout {
        declared_type_offset_bytes: 0x58,
        declared_type_back_offset_bytes: 0x20,
        field_count_offset_bytes: 0x24,
        field_list_offset_bytes: 0x30,
        metadata_count_offset_bytes: 0x26,
        metadata_list_offset_bytes: 0x48,
    };
    for layout in [before_march_2026, from_march_2026] {
        let mut memory = SyntheticMemory::default();
        let infos: Vec<Address> = build(&mut memory, &layout)
            .into_iter()
            .map(Address)
            .collect();
        let (found, classes) =
            SchemaClassLayout::find(&memory, &infos, &[Address(DECLARED_CLASS_VTABLE)])?;
        assert_eq!(found, layout);
        assert_eq!(classes, vec![infos[0], infos[2]]);
        assert_eq!(
            found.fields(&memory, infos[0]).map(|fields| fields.len()),
            Some(2)
        );
    }
    Ok(())
}

#[test]
fn a_lower_agreement_declared_type_pair_is_not_silently_discarded() {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &BEFORE_MARCH_2026)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    let alternative = 0x80_0000;
    memory.set_word(infos[0].0 + 0x60, alternative);
    memory.set_word(alternative, DECLARED_CLASS_VTABLE);
    memory.set_word(alternative + TYPE_NAME_OFFSET_BYTES, 0xb0_0000);
    memory.set_word(alternative + 0x20, infos[0].0);
    let Err(SchemaBuilderError::ConflictingLayouts { layout, candidates }) =
        SchemaClassLayout::find(&memory, &infos, &[Address(DECLARED_CLASS_VTABLE)])
    else {
        panic!("the higher class count silently won");
    };
    assert_eq!(layout, Layout::SchemaClass);
    assert_eq!(candidates.len(), 2);
    assert_eq!(
        candidates
            .iter()
            .map(|candidate| candidate.observed_element_count)
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from([1, 2])
    );
}

#[test]
fn the_native_type_member_can_select_a_smaller_complete_class_set() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &BEFORE_MARCH_2026)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    let alternative = 0x80_0000;
    memory.set_word(infos[0].0 + 0x60, alternative);
    memory.set_word(alternative, DECLARED_CLASS_VTABLE);
    memory.set_word(alternative + TYPE_NAME_OFFSET_BYTES, 0xb0_0000);
    memory.set_word(alternative + 0x20, infos[0].0);
    let (layout, classes) = SchemaClassLayout::find_for_declared_type(
        &memory,
        &infos,
        &[Address(DECLARED_CLASS_VTABLE)],
        (0x60, 0x20),
    )?;
    assert_eq!(layout.declared_type_offset_bytes, 0x60);
    assert_eq!(classes, [infos[0]]);
    Ok(())
}

#[test]
fn equivalent_type_backlink_and_record_list_aliases_keep_the_same_records() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &BEFORE_MARCH_2026)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    for info in [infos[0], infos[2]] {
        let declared = memory.pointer(info + 0x50, ValveData::SchemaTypeInfo)?;
        memory.set_word(info.0 + 0x58, declared.0);
        memory.set_word(declared.0 + 0x28, info.0);
        let fields = memory.pointer(info + 0x28, ValveData::SchemaTypeInfo)?;
        memory.set_word(info.0 + 0x30, fields.0);
        let metadata = memory.pointer(info + 0x40, ValveData::SchemaTypeInfo)?;
        memory.set_word(info.0 + 0x48, metadata.0);
    }
    let (layout, classes) =
        SchemaClassLayout::find(&memory, &infos, &[Address(DECLARED_CLASS_VTABLE)])?;
    assert_eq!(layout, BEFORE_MARCH_2026);
    assert_eq!(classes, [infos[0], infos[2]]);
    Ok(())
}

#[test]
fn complete_competing_schema_field_lists_are_conflicts() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &BEFORE_MARCH_2026)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    for (index, info) in [infos[0], infos[2]].into_iter().enumerate() {
        let alternate = 0x90_0000 + index * 0x100;
        memory.set_word(info.0 + 0x30, alternate);
        for field in 0..2 {
            let record = alternate + field * SCHEMA_FIELD_RECORD_SIZE_BYTES;
            let name = 0xa0_0000 + field * 0x40;
            memory.set_string(name, if field == 0 { "m_Different" } else { "m_Value" });
            memory.set_word(record, name);
            memory.set_word(record + POINTER_SIZE_BYTES, 0x70_0000 + field * 0x40);
        }
    }
    let Err(SchemaBuilderError::ConflictingLayouts { layout, candidates }) =
        SchemaClassLayout::find(&memory, &infos, &[Address(DECLARED_CLASS_VTABLE)])
    else {
        return Err("competing field lists were accepted".into());
    };
    assert_eq!(layout, Layout::SchemaClass);
    assert_eq!(candidates.len(), 2);
    assert_ne!(
        candidates[0].interpretation_sha256,
        candidates[1].interpretation_sha256
    );
    Ok(())
}

#[test]
fn a_schema_record_span_that_wraps_the_address_space_is_not_a_candidate() {
    let mut memory = SyntheticMemory::default();
    memory.set_bytes(0x1000 + 0x1c, &1_u16.to_le_bytes());
    memory.set_word(0x1000 + 0x28, usize::MAX - 7);
    assert_eq!(
        records(
            &memory,
            Address(0x1000),
            0x1c,
            0x28,
            SCHEMA_FIELD_RECORD_SIZE_BYTES
        ),
        None
    );
}

#[test]
fn a_declared_type_with_a_different_name_cannot_identify_a_schema_class() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &BEFORE_MARCH_2026)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    let alternative = 0x80_0000;
    memory.set_word(infos[0].0 + 0x60, alternative);
    memory.set_word(alternative, DECLARED_CLASS_VTABLE);
    memory.set_word(alternative + 0x20, infos[0].0);
    memory.set_word(alternative + TYPE_NAME_OFFSET_BYTES, 0x81_0000);
    memory.set_string(0x81_0000, "CDifferentClass");
    let (layout, classes) =
        SchemaClassLayout::find(&memory, &infos, &[Address(DECLARED_CLASS_VTABLE)])?;
    assert_eq!(layout, BEFORE_MARCH_2026);
    assert_eq!(classes, [infos[0], infos[2]]);
    Ok(())
}
