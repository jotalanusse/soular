use std::collections::{BTreeMap, HashSet, VecDeque};

use soular_definitions::{ClassTypes, FieldType};

use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::codegen_layout::{CodegenClassLayout, CodegenLayout, MAX_FIELDS, MAX_PARENTS};
use crate::error::Layout;
use crate::error::{SchemaBuilderError, SchemaBuilderLimitKind, ValveData};
use crate::field_flags::{FIELD_FLAG_COUNT, check_field_flags, field_type_flags};
use crate::layout::{EntityClassNode, equivalent};
use crate::memory::ProcessMemory;
use crate::native_layout::NetworkFieldNames;

const MAX_CODEGEN_CLASSES: usize = 16_384;

#[derive(Debug)]
pub(crate) struct CodegenLayouts {
    pub(crate) selected: CodegenLayout,
    candidates: Vec<CodegenLayout>,
}

impl CodegenLayouts {
    pub(crate) fn field_types(
        &self,
        memory: &impl ProcessMemory,
        classes: &[EntityClassNode],
    ) -> Result<Vec<ClassTypes>, SchemaBuilderError> {
        let interpretations = self
            .candidates
            .iter()
            .map(|layout| {
                let infos = class_infos(memory, layout.class, classes)?;
                field_types(memory, layout, &infos).map(|types| (*layout, types))
            })
            .collect::<Result<Vec<_>, _>>()?;
        equivalent(
            interpretations
                .iter()
                .enumerate()
                .map(|(index, (_, types))| (index, types))
                .collect(),
            Layout::CodegenClasses,
            |index| interpretations[*index].0.offsets(),
            |types| types.len(),
        )?;
        interpretations
            .into_iter()
            .next()
            .map(|(_, types)| types)
            .ok_or(SchemaBuilderError::LayoutNotFound {
                layout: Layout::CodegenClasses,
                candidate_count: 0,
            })
    }
}

pub(crate) fn find_codegen_layout(
    memory: &impl ProcessMemory,
    classes: &[(EntityClassNode, String)],
    names: &NetworkFieldNames,
) -> Result<CodegenLayouts, SchemaBuilderError> {
    find_codegen_layout_candidates(memory, classes, Some(names.network_name_offset_bytes))
}

pub(crate) fn class_infos<'nodes>(
    memory: &impl ProcessMemory,
    layout: CodegenClassLayout,
    classes: impl IntoIterator<Item = &'nodes EntityClassNode>,
) -> Result<Vec<Address>, SchemaBuilderError> {
    classes
        .into_iter()
        .map(|class| {
            memory.pointer(
                class.address + layout.class_info_offset_bytes,
                ValveData::ClassInfo,
            )
        })
        .collect()
}

pub(crate) fn field_types(
    memory: &impl ProcessMemory,
    layout: &CodegenLayout,
    class_infos: &[Address],
) -> Result<Vec<ClassTypes>, SchemaBuilderError> {
    let mut queue: VecDeque<Address> = class_infos.iter().copied().collect();
    let mut seen: HashSet<Address> = HashSet::new();
    let mut by_name: BTreeMap<String, ClassTypes> = BTreeMap::new();
    while let Some(info) = queue.pop_front() {
        if !seen.insert(info) {
            continue;
        }
        if seen.len() > MAX_CODEGEN_CLASSES {
            return Err(SchemaBuilderError::LimitExceeded {
                kind: SchemaBuilderLimitKind::CodegenClasses,
                value: seen.len(),
                limit: MAX_CODEGEN_CLASSES,
            });
        }
        let class_types = class_types(memory, layout, info, &mut queue)?;
        if by_name
            .insert(class_types.class_name.clone(), class_types)
            .is_some()
        {
            return Err(SchemaBuilderError::UnexpectedData {
                data: ValveData::ClassInfo,
                address: info,
            });
        }
    }
    let types = by_name.into_values().collect::<Vec<_>>();
    if !acyclic_parents(&types) {
        return Err(SchemaBuilderError::UnexpectedData {
            data: ValveData::ClassInfo,
            address: class_infos.first().copied().unwrap_or(Address::NULL),
        });
    }
    Ok(types)
}

fn acyclic_parents(types: &[ClassTypes]) -> bool {
    let by_name = types
        .iter()
        .enumerate()
        .map(|(index, class)| (class.class_name.as_str(), index))
        .collect::<BTreeMap<_, _>>();
    let mut child_indices = vec![Vec::new(); types.len()];
    let mut parent_counts = types
        .iter()
        .map(|class| class.parent_class_names.len())
        .collect::<Vec<_>>();
    for (index, class) in types.iter().enumerate() {
        for parent in &class.parent_class_names {
            let Some(parent) = by_name.get(parent.as_str()) else {
                return false;
            };
            child_indices[*parent].push(index);
        }
    }
    let mut pending = parent_counts
        .iter()
        .enumerate()
        .filter(|(_, parent_count)| **parent_count == 0)
        .map(|(index, _)| index)
        .collect::<VecDeque<_>>();
    let mut visited_count = 0;
    while let Some(parent) = pending.pop_front() {
        visited_count += 1;
        for child in &child_indices[parent] {
            parent_counts[*child] -= 1;
            if parent_counts[*child] == 0 {
                pending.push_back(*child);
            }
        }
    }
    visited_count == types.len()
}

fn find_codegen_layout_candidates(
    memory: &impl ProcessMemory,
    classes: &[(EntityClassNode, String)],
    network_name_offset_bytes: Option<usize>,
) -> Result<CodegenLayouts, SchemaBuilderError> {
    let mut interpretations = Vec::new();
    let mut failure = None;
    for class_layout in CodegenClassLayout::candidates(memory, classes) {
        let infos = class_infos(memory, class_layout, classes.iter().map(|(node, _)| node))?;
        match CodegenLayout::interpretations(
            memory,
            class_layout,
            &infos,
            network_name_offset_bytes,
        ) {
            Ok(candidates) => interpretations.extend(candidates),
            Err(error) => {
                failure.get_or_insert(error);
            }
        }
    }
    if interpretations.is_empty()
        && let Some(error) = failure
    {
        return Err(error);
    }
    let selected = equivalent(
        interpretations
            .iter()
            .map(|(layout, types)| (*layout, types))
            .collect(),
        Layout::CodegenClasses,
        CodegenLayout::offsets,
        |types| types.len(),
    )?;
    Ok(CodegenLayouts {
        selected,
        candidates: interpretations
            .into_iter()
            .map(|(layout, _)| layout)
            .collect(),
    })
}

fn class_types(
    memory: &impl ProcessMemory,
    layout: &CodegenLayout,
    info: Address,
    queue: &mut VecDeque<Address>,
) -> Result<ClassTypes, SchemaBuilderError> {
    let parents = memory.pointer_list(
        info + layout.parent_list_offset_bytes,
        SchemaBuilderLimitKind::Parents,
        MAX_PARENTS,
        ValveData::ClassInfo,
    )?;
    let mut parent_class_names = Vec::with_capacity(parents.len());
    for parent in parents {
        parent_class_names.push(class_name(memory, layout, parent)?);
        queue.push_back(parent);
    }
    let field_infos = memory.pointer_list(
        info + layout.field_list_offset_bytes,
        SchemaBuilderLimitKind::Fields,
        MAX_FIELDS,
        ValveData::FieldInfo,
    )?;
    let mut fields = Vec::with_capacity(field_infos.len());
    for field in field_infos {
        let nested = memory.pointer(
            field + layout.field.nested_class_offset_bytes,
            ValveData::FieldInfo,
        )?;
        if !nested.is_null() {
            queue.push_back(nested);
        }
        fields.push(field_type(memory, layout, field, nested)?);
    }
    let class_name = class_name(memory, layout, info)?;
    for field in &fields {
        check_field_flags(field).map_err(|rule| SchemaBuilderError::InvalidFieldFlags {
            class_name: class_name.clone(),
            field_name: field.field_name.clone(),
            rule,
        })?;
    }
    Ok(ClassTypes {
        class_name,
        parent_class_names,
        fields,
    })
}

fn field_type(
    memory: &impl ProcessMemory,
    layout: &CodegenLayout,
    field: Address,
    nested: Address,
) -> Result<FieldType, SchemaBuilderError> {
    let offsets = layout.field;
    let text = |offset_bytes: usize| memory.named(field + offset_bytes, ValveData::FieldInfo);
    let flag_bytes: [u8; FIELD_FLAG_COUNT] =
        memory.bytes(field + offsets.flags_offset_bytes, ValveData::FieldInfo)?;
    let flags = field_type_flags(flag_bytes).ok_or(SchemaBuilderError::UnexpectedData {
        data: ValveData::FieldInfo,
        address: field,
    })?;
    Ok(FieldType {
        field_name: memory.c_string(
            memory.pointer(field + offsets.name_offset_bytes, ValveData::FieldInfo)?,
            ValveData::FieldInfo,
        )?,
        network_name: text(offsets.network_name_offset_bytes)?,
        type_name: text(offsets.type_names_offset_bytes)?,
        raw_type: text(offsets.type_names_offset_bytes + POINTER_SIZE_BYTES)?,
        encoded_type: text(offsets.type_names_offset_bytes + 2 * POINTER_SIZE_BYTES)?,
        nested_class_name: (!nested.is_null())
            .then(|| class_name(memory, layout, nested))
            .transpose()?,
        type_override: text(offsets.type_override_offset_bytes)?,
        builtin_underlying_type: text(offsets.type_override_offset_bytes + POINTER_SIZE_BYTES)?,
        fixed_array_length: memory.i32(
            field + offsets.fixed_array_length_offset_bytes,
            ValveData::FieldInfo,
        )?,
        flags,
    })
}

fn class_name(
    memory: &impl ProcessMemory,
    layout: &CodegenLayout,
    info: Address,
) -> Result<String, SchemaBuilderError> {
    memory.c_string(
        memory.pointer(info + layout.class.name_offset_bytes, ValveData::ClassInfo)?,
        ValveData::ClassInfo,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_layout::tests::{SHAPE_6701, SHAPE_6860, found_in};
    use crate::image::Rva;
    use crate::memory::SyntheticMemory;

    #[test]
    fn the_synthetic_classes_are_read_for_both_known_layouts() -> Result<(), SchemaBuilderError> {
        for shape in [SHAPE_6701, SHAPE_6860] {
            let mut memory = SyntheticMemory::default();
            let (layout, infos) = found_in(&mut memory, &shape)?;
            let types = field_types(&memory, &layout, &infos[..1])?;
            let names: Vec<&str> = types
                .iter()
                .map(|class| class.class_name.as_str())
                .collect();
            assert_eq!(
                names,
                ["CBaseEntity", "CBodyComponent", "CCitadelPlayerPawn"]
            );
            let pawn = &types[2];
            assert_eq!(pawn.parent_class_names, ["CBaseEntity"]);
            let [health, targets, body] = &pawn.fields[..] else {
                panic!("the pawn has three fields: {:?}", pawn.fields);
            };
            assert_eq!(health.field_name, "m_iHealth");
            assert_eq!(health.type_name.as_deref(), Some("int32"));
            assert_eq!(health.builtin_underlying_type.as_deref(), Some("int32"));
            assert!(health.flags.is_built_in && !health.flags.is_fixed_array);
            assert_eq!(targets.fixed_array_length, 4);
            assert!(
                targets.flags.is_fixed_array && targets.flags.is_handle && targets.flags.is_atomic
            );
            assert_eq!(targets.type_override, None);
            assert_eq!(body.network_name.as_deref(), Some("CBodyComponent"));
            assert_eq!(body.nested_class_name.as_deref(), Some("CBodyComponent"));
        }
        Ok(())
    }

    #[test]
    fn the_codegen_layout_is_found_from_the_entity_classes_and_their_names()
    -> Result<(), SchemaBuilderError> {
        let mut memory = SyntheticMemory::default();
        let (expected, infos) = found_in(&mut memory, &SHAPE_6860)?;
        let entity_class = Address(0x70_0000);
        memory.set_word(entity_class.0 + 0x08, infos[0].0);
        let node = EntityClassNode {
            address: entity_class,
            class_info: Address(0x71_0000),
        };
        let classes = [(node, "CCitadelPlayerPawn".to_owned())];
        assert_eq!(
            find_codegen_layout_candidates(&memory, &classes, None)?.selected,
            expected
        );
        assert_eq!(class_infos(&memory, expected.class, [&node])?, [infos[0]]);
        Ok(())
    }

    #[test]
    fn aliases_are_revalidated_after_native_build_mutates_memory() -> Result<(), SchemaBuilderError>
    {
        let mut memory = SyntheticMemory::default();
        let (_, infos) = found_in(&mut memory, &SHAPE_6860)?;
        for field in 1..=5 {
            let address = Address(0x40_0000 + field * 0x400);
            let name = memory.pointer(address + 0x48, ValveData::FieldInfo)?;
            memory.set_word(address.0 + 0x50, name.0);
        }
        let node = EntityClassNode {
            address: Address(0x70_0000),
            class_info: Address(0x71_0000),
        };
        memory.set_word(node.address.0 + 0x08, infos[0].0);
        let classes = [(node, "CCitadelPlayerPawn".to_owned())];
        let layouts = find_codegen_layout_candidates(&memory, &classes, None)?;
        assert_eq!(layouts.candidates.len(), 2);
        assert_eq!(
            layouts.field_types(&memory, &[node])?,
            field_types(&memory, &layouts.selected, &infos[..1])?
        );
        memory.set_string(0xd0_0000, "CChangedAfterNativeBuild");
        memory.set_word(0x40_0c00 + 0x50, 0xd0_0000);
        assert!(matches!(
            layouts.field_types(&memory, &[node]),
            Err(SchemaBuilderError::ConflictingLayouts {
                layout: Layout::CodegenClasses,
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn the_native_member_role_rejects_an_earlier_different_optional_string()
    -> Result<(), SchemaBuilderError> {
        let mut memory = SyntheticMemory::default();
        let (expected, infos) = found_in(&mut memory, &SHAPE_6860)?;
        memory.set_string(0xd0_0000, "CEarlierUnrelatedText");
        memory.set_word(0x40_0c00 + 0x40, 0xd0_0000);
        let node = EntityClassNode {
            address: Address(0x70_0000),
            class_info: Address(0x71_0000),
        };
        memory.set_word(node.address.0 + 8, infos[0].0);
        let classes = [(node, "CCitadelPlayerPawn".to_owned())];
        assert!(matches!(
            find_codegen_layout_candidates(&memory, &classes, None),
            Err(SchemaBuilderError::ConflictingLayouts { .. })
        ));
        let names = NetworkFieldNames {
            network_name_offset_bytes: 0x48,
            builder: Rva(0),
            getter: Rva(0),
            alias_read: Rva(0),
            alias_lookup: Rva(0),
            name_compare: Rva(0),
        };
        assert_eq!(
            find_codegen_layout(&memory, &classes, &names)?.selected,
            expected
        );
        Ok(())
    }

    #[test]
    fn a_parent_cycle_created_after_discovery_is_rejected() -> Result<(), SchemaBuilderError> {
        let mut memory = SyntheticMemory::default();
        let (_, infos) = found_in(&mut memory, &SHAPE_6860)?;
        let node = EntityClassNode {
            address: Address(0x70_0000),
            class_info: Address(0x71_0000),
        };
        memory.set_word(node.address.0 + 8, infos[0].0);
        let classes = [(node, "CCitadelPlayerPawn".to_owned())];
        let layouts = find_codegen_layout_candidates(&memory, &classes, None)?;
        memory.set_word(0x30_1000, infos[0].0);
        assert!(matches!(
            layouts.field_types(&memory, &[node]),
            Err(SchemaBuilderError::UnexpectedData {
                data: ValveData::ClassInfo,
                ..
            })
        ));
        Ok(())
    }
}
