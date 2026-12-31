use soular_test_support::TestResult;
use soular_test_support::valve_names::PLAYER_PAWN_CLASS_NAME;

use super::*;
use crate::memory::SyntheticMemory;

pub(crate) const SHAPE_6701: Shape = Shape {
    class_name: 0x00,
    field_list: 0x08,
    parent_list: 0xa8,
    field_name: 0x00,
    owner: 0x20,
    network_name: 0x30,
    nested_class: 0xf8,
    type_override: 0x108,
    flags: 0x124,
};

pub(crate) const SHAPE_6860: Shape = Shape {
    class_name: 0x08,
    field_list: 0x10,
    parent_list: 0xb0,
    field_name: 0x08,
    owner: 0x30,
    network_name: 0x48,
    nested_class: 0x118,
    type_override: 0x128,
    flags: 0x144,
};

const PLAIN: [u8; FIELD_FLAG_COUNT] = [0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

const ARRAY: [u8; FIELD_FLAG_COUNT] = [1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];

const COMPOSITE: [u8; FIELD_FLAG_COUNT] = [0; FIELD_FLAG_COUNT];

pub(crate) struct Shape {
    class_name: usize,
    field_list: usize,
    parent_list: usize,
    field_name: usize,
    owner: usize,
    network_name: usize,
    nested_class: usize,
    type_override: usize,
    flags: usize,
}

struct Field<'name> {
    name: &'name str,
    type_name: &'name str,
    network_name: Option<&'name str>,
    nested: Option<usize>,
    type_override: Option<&'name str>,
    element_count: i32,
    flags: [u8; FIELD_FLAG_COUNT],
}

struct Strings(usize);

impl Strings {
    fn add(&mut self, memory: &mut SyntheticMemory, text: &str) -> usize {
        self.0 += 0x40;
        memory.set_string(self.0, text);
        self.0
    }
}

#[derive(Debug, Clone, Copy)]
struct FieldSite {
    address: usize,
    owner: usize,
}

pub(crate) fn build(memory: &mut SyntheticMemory, shape: &Shape) -> Vec<usize> {
    let mut strings = Strings(0x90_0000);
    let class_names = [PLAYER_PAWN_CLASS_NAME, "CBodyComponent", "CBaseEntity"];
    let infos: Vec<usize> = (0..3).map(|index| 0x10_0000 + index * 0x1000).collect();
    let mut names = Vec::new();
    for (info, name) in infos.iter().zip(class_names) {
        let name = strings.add(memory, name);
        memory.set_word(info + shape.class_name, name);
        names.push(name);
    }
    let mut field_address = 0x40_0000_usize;
    for (class, class_fields) in fields_of_three_classes().iter().enumerate() {
        let array = 0x30_0000 + class * 0x100;
        memory.set_bytes(
            infos[class] + shape.field_list,
            &i32::try_from(class_fields.len())
                .unwrap_or(i32::MAX)
                .to_le_bytes(),
        );
        memory.set_word(infos[class] + shape.field_list + 8, array);
        for (index, field) in class_fields.iter().enumerate() {
            field_address += 0x400;
            memory.set_word(array + index * 8, field_address);
            let site = FieldSite {
                address: field_address,
                owner: names[class],
            };
            write_field(memory, &mut strings, shape, site, field, &infos);
        }
    }
    memory.set_bytes(infos[0] + shape.parent_list, &1_i32.to_le_bytes());
    memory.set_word(infos[0] + shape.parent_list + 8, 0x30_1000);
    memory.set_word(0x30_1000, infos[2]);
    infos
}

pub(crate) fn found_in(
    memory: &mut SyntheticMemory,
    shape: &Shape,
) -> Result<(CodegenLayout, Vec<Address>), SchemaBuilderError> {
    let infos: Vec<Address> = build(memory, shape).into_iter().map(Address).collect();
    let class = CodegenClassLayout {
        class_info_offset_bytes: 0x08,
        name_offset_bytes: shape.class_name,
    };
    Ok((CodegenLayout::find(memory, class, &infos[..1])?, infos))
}

fn fields_of_three_classes() -> [Vec<Field<'static>>; 3] {
    let plain = |name, type_name| Field {
        name,
        type_name,
        network_name: None,
        nested: None,
        type_override: Some(type_name),
        element_count: 0,
        flags: PLAIN,
    };
    [
        vec![
            plain("m_iHealth", "int32"),
            Field {
                name: "m_hTargets",
                type_name: "CHandle< CBaseEntity >[4]",
                network_name: None,
                nested: None,
                type_override: None,
                element_count: 4,
                flags: ARRAY,
            },
            Field {
                name: "m_CBodyComponent",
                type_name: "CBodyComponent",
                network_name: Some("CBodyComponent"),
                nested: Some(1),
                type_override: None,
                element_count: 0,
                flags: COMPOSITE,
            },
        ],
        vec![plain("m_flScale", "float32")],
        vec![plain("m_iTeamNum", "uint8")],
    ]
}

fn write_field(
    memory: &mut SyntheticMemory,
    strings: &mut Strings,
    shape: &Shape,
    site: FieldSite,
    field: &Field<'_>,
    infos: &[usize],
) {
    let FieldSite { address, owner } = site;
    let name = strings.add(memory, field.name);
    memory.set_word(address + shape.field_name, name);
    for type_index in 1..=3 {
        let type_name = strings.add(memory, field.type_name);
        memory.set_word(address + shape.field_name + type_index * 8, type_name);
    }
    memory.set_word(address + shape.owner, owner);
    if let Some(network_name) = field.network_name {
        let network_name = strings.add(memory, network_name);
        memory.set_word(address + shape.network_name, network_name);
    }
    if let Some(nested) = field.nested {
        memory.set_word(address + shape.nested_class, infos[nested]);
    }
    if let Some(type_override) = field.type_override {
        let first = strings.add(memory, type_override);
        let second = strings.add(memory, type_override);
        memory.set_word(address + shape.type_override, first);
        memory.set_word(address + shape.type_override + 8, second);
    }
    memory.set_bytes(
        address + shape.flags - 4,
        &field.element_count.to_le_bytes(),
    );
    memory.set_bytes(address + shape.flags, &field.flags);
}

fn found(shape: &Shape) -> Result<CodegenLayout, SchemaBuilderError> {
    found_in(&mut SyntheticMemory::default(), shape).map(|(layout, _)| layout)
}

fn expected(shape: &Shape) -> CodegenFieldLayout {
    CodegenFieldLayout {
        name_offset_bytes: shape.field_name,
        type_names_offset_bytes: shape.field_name + 8,
        owner_offset_bytes: shape.owner,
        network_name_offset_bytes: shape.network_name,
        nested_class_offset_bytes: shape.nested_class,
        type_override_offset_bytes: shape.type_override,
        fixed_array_length_offset_bytes: shape.flags - 4,
        flags_offset_bytes: shape.flags,
    }
}

#[test]
fn both_known_codegen_layouts_are_found_from_their_contents() -> Result<(), SchemaBuilderError> {
    for shape in [SHAPE_6701, SHAPE_6860] {
        let layout = found(&shape)?;
        assert_eq!(layout.field_list_offset_bytes, shape.field_list);
        assert_eq!(layout.parent_list_offset_bytes, shape.parent_list);
        assert_eq!(layout.field, expected(&shape));
    }
    Ok(())
}

#[test]
fn a_fixed_array_flag_that_disagrees_with_the_length_leaves_no_flags_layout() {
    let mut memory = SyntheticMemory::default();
    let infos: Vec<Address> = build(&mut memory, &SHAPE_6860)
        .into_iter()
        .map(Address)
        .collect();
    let first_field = 0x40_0400;
    memory.set_bytes(first_field + SHAPE_6860.flags - 4, &3_i32.to_le_bytes());
    let class = CodegenClassLayout {
        class_info_offset_bytes: 0x08,
        name_offset_bytes: SHAPE_6860.class_name,
    };
    assert!(matches!(
        CodegenLayout::find(&memory, class, &infos[..1]),
        Err(SchemaBuilderError::LayoutNotFound {
            layout: Layout::CodegenFieldFlags,
            ..
        })
    ));
}

#[test]
fn equivalent_field_and_parent_list_aliases_keep_the_same_complete_output() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &SHAPE_6860)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    for info in &infos {
        let count = memory.i32(*info + SHAPE_6860.field_list, ValveData::ClassInfo)?;
        let fields = memory.pointer(*info + SHAPE_6860.field_list + 8, ValveData::ClassInfo)?;
        memory.set_bytes(info.0 + 0x28, &count.to_le_bytes());
        memory.set_word(info.0 + 0x30, fields.0);
        let parent_count = memory.i32(*info + SHAPE_6860.parent_list, ValveData::ClassInfo)?;
        let parents = memory.pointer(*info + SHAPE_6860.parent_list + 8, ValveData::ClassInfo)?;
        memory.set_bytes(info.0 + 0xc0, &parent_count.to_le_bytes());
        memory.set_word(info.0 + 0xc8, parents.0);
    }
    let class = CodegenClassLayout {
        class_info_offset_bytes: 8,
        name_offset_bytes: SHAPE_6860.class_name,
    };
    let layout = CodegenLayout::find(&memory, class, &infos[..1])?;
    assert_eq!(layout.field_list_offset_bytes, SHAPE_6860.field_list);
    assert_eq!(layout.parent_list_offset_bytes, SHAPE_6860.parent_list);
    Ok(())
}

#[test]
fn complete_field_list_alternatives_with_different_fields_are_rejected() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &SHAPE_6860)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    for (index, info) in infos.iter().enumerate() {
        let count = memory.i32(*info + SHAPE_6860.field_list, ValveData::ClassInfo)?;
        let fields = memory.pointer(*info + SHAPE_6860.field_list + 8, ValveData::ClassInfo)?;
        let array = 0xb0_0000 + index * 0x100;
        memory.set_bytes(info.0 + 0x28, &count.to_le_bytes());
        memory.set_word(info.0 + 0x30, array);
        for field in 0..usize::try_from(count).unwrap_or_default() {
            let original = memory.pointer(fields + field * 8, ValveData::FieldInfo)?;
            let pointer = if index == 0 && field == 0 {
                let copied = 0xc0_0000;
                let bytes =
                    memory.region(original, FIELD_SEARCH_SIZE_BYTES, ValveData::FieldInfo)?;
                memory.set_bytes(copied, &bytes);
                memory.set_string(0xc1_0000, "m_Different");
                memory.set_word(copied + SHAPE_6860.field_name, 0xc1_0000);
                copied
            } else {
                original.0
            };
            memory.set_word(array + field * 8, pointer);
        }
    }
    let class = CodegenClassLayout {
        class_info_offset_bytes: 8,
        name_offset_bytes: SHAPE_6860.class_name,
    };
    let Err(SchemaBuilderError::ConflictingLayouts { layout, candidates }) =
        CodegenLayout::find(&memory, class, &infos[..1])
    else {
        return Err("different codegen field lists were accepted".into());
    };
    assert_eq!(layout, Layout::CodegenClasses);
    assert_eq!(candidates.len(), 2);
    assert_ne!(
        candidates[0].interpretation_sha256,
        candidates[1].interpretation_sha256
    );
    Ok(())
}

#[test]
fn optional_network_name_aliases_must_produce_identical_values() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &SHAPE_6860)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    for field in 1..=5 {
        let address = Address(0x40_0000 + field * 0x400);
        let name = memory.pointer(address + SHAPE_6860.network_name, ValveData::FieldInfo)?;
        memory.set_word(address.0 + 0x50, name.0);
    }
    let class = CodegenClassLayout {
        class_info_offset_bytes: 8,
        name_offset_bytes: SHAPE_6860.class_name,
    };
    let layout = CodegenLayout::find(&memory, class, &infos[..1])?;
    assert_eq!(
        layout.field.network_name_offset_bytes,
        SHAPE_6860.network_name
    );
    memory.set_string(0xd0_0000, "CAlternateNetworkName");
    memory.set_word(0x40_0c00 + 0x50, 0xd0_0000);
    assert!(matches!(
        CodegenLayout::find(&memory, class, &infos[..1]),
        Err(SchemaBuilderError::ConflictingLayouts {
            layout: Layout::CodegenClasses,
            ..
        })
    ));
    Ok(())
}

#[test]
fn parent_list_aliases_cannot_silently_change_the_inheritance_graph() {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &SHAPE_6860)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    memory.set_bytes(infos[0].0 + 0xc0, &1_i32.to_le_bytes());
    memory.set_word(infos[0].0 + 0xc8, 0xe0_0000);
    memory.set_word(0xe0_0000, infos[1].0);
    let class = CodegenClassLayout {
        class_info_offset_bytes: 8,
        name_offset_bytes: SHAPE_6860.class_name,
    };
    assert!(matches!(
        CodegenLayout::find(&memory, class, &infos[..1]),
        Err(SchemaBuilderError::ConflictingLayouts {
            layout: Layout::CodegenClasses,
            ..
        })
    ));
}

#[test]
fn field_name_group_aliases_are_equivalent_only_with_identical_names() -> TestResult {
    let shape = Shape {
        owner: 0x60,
        network_name: 0x78,
        ..SHAPE_6860
    };
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &shape)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    for field in 1..=5 {
        let address = Address(0x40_0000 + field * 0x400);
        let bytes = memory.region(address + shape.field_name, 32, ValveData::FieldInfo)?;
        memory.set_bytes(address.0 + 0x38, &bytes);
    }
    let class = CodegenClassLayout {
        class_info_offset_bytes: 8,
        name_offset_bytes: shape.class_name,
    };
    assert_eq!(
        CodegenLayout::find(&memory, class, &infos[..1])?
            .field
            .name_offset_bytes,
        shape.field_name
    );
    memory.set_string(0xd1_0000, "m_AlternateName");
    memory.set_word(0x40_0400 + 0x38, 0xd1_0000);
    assert!(matches!(
        CodegenLayout::find(&memory, class, &infos[..1]),
        Err(SchemaBuilderError::ConflictingLayouts { .. })
    ));
    Ok(())
}

#[test]
fn optional_override_pairs_cannot_silently_choose_a_different_wire_type() -> TestResult {
    let shape = Shape {
        flags: 0x180,
        ..SHAPE_6860
    };
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &shape)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    for field in 1..=5 {
        let address = Address(0x40_0000 + field * 0x400);
        let bytes = memory.region(address + shape.type_override, 16, ValveData::FieldInfo)?;
        memory.set_bytes(address.0 + 0x148, &bytes);
    }
    let class = CodegenClassLayout {
        class_info_offset_bytes: 8,
        name_offset_bytes: shape.class_name,
    };
    assert_eq!(
        CodegenLayout::find(&memory, class, &infos[..1])?
            .field
            .type_override_offset_bytes,
        shape.type_override
    );
    memory.set_string(0xd2_0000, "float32");
    memory.set_word(0x40_0400 + 0x148, 0xd2_0000);
    assert!(matches!(
        CodegenLayout::find(&memory, class, &infos[..1]),
        Err(SchemaBuilderError::ConflictingLayouts { .. })
    ));
    Ok(())
}

#[test]
fn equivalent_flag_blocks_are_accepted_and_different_valid_flags_conflict() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &SHAPE_6860)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    for field in 1..=5 {
        let address = Address(0x40_0000 + field * 0x400);
        let bytes = memory.region(
            address + (SHAPE_6860.flags - 4),
            FIELD_FLAG_COUNT + 4,
            ValveData::FieldInfo,
        )?;
        memory.set_bytes(address.0 + 0x1a0, &bytes);
    }
    let class = CodegenClassLayout {
        class_info_offset_bytes: 8,
        name_offset_bytes: SHAPE_6860.class_name,
    };
    assert_eq!(
        CodegenLayout::find(&memory, class, &infos[..1])?
            .field
            .flags_offset_bytes,
        SHAPE_6860.flags
    );
    let mut atomic = PLAIN;
    atomic[0] = 1;
    atomic[1] = 0;
    memory.set_bytes(0x40_0400 + 0x1a4, &atomic);
    assert!(matches!(
        CodegenLayout::find(&memory, class, &infos[..1]),
        Err(SchemaBuilderError::ConflictingLayouts { .. })
    ));
    Ok(())
}

#[test]
fn a_cyclic_parent_interpretation_is_not_a_valid_cpp_class_graph() {
    let mut memory = SyntheticMemory::default();
    let infos = build(&mut memory, &SHAPE_6860)
        .into_iter()
        .map(Address)
        .collect::<Vec<_>>();
    memory.set_bytes(infos[2].0 + SHAPE_6860.parent_list, &1_i32.to_le_bytes());
    memory.set_word(infos[2].0 + SHAPE_6860.parent_list + 8, 0xf0_0000);
    memory.set_word(0xf0_0000, infos[0].0);
    let class = CodegenClassLayout {
        class_info_offset_bytes: 8,
        name_offset_bytes: SHAPE_6860.class_name,
    };
    assert!(matches!(
        CodegenLayout::find(&memory, class, &infos[..1]),
        Err(SchemaBuilderError::LayoutNotFound { .. })
    ));
}
