use std::collections::HashSet;

use soular_definitions::{
    DeclaredEnum, DeclaredEnumValue, DeclaredField, DeclaredTypes, DeclaredWrapper,
};

use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::error::{SchemaBuilderError, SchemaBuilderLimitKind, ValveData};
use crate::library::GameLibrary;
use crate::memory::{ProcessMemory, word_at};
use crate::schema_layout::{SchemaClassLayout, schema_field_type_name};
use crate::valve_names::WRAPPER_METADATA_PREFIX;

const INFO_NAME_OFFSET: usize = 0x08;
const INFO_PROJECT_OFFSET: usize = 0x10;
const INFO_SCAN_SIZE_BYTES: usize = 0x80;
const ENUM_SIZE_OFFSET: usize = 0x18;
const ENUM_ALIGNMENT_OFFSET: usize = 0x19;
const ENUM_VALUE_COUNT_OFFSET: usize = 0x1c;
const ENUM_VALUES_OFFSET: usize = 0x20;
const ENUM_VALUE_BYTES: usize = 0x20;
const ENUM_VALUE_VALUE_OFFSET: usize = 0x08;
const INTEGER_SIZES: [u8; 4] = [1, 2, 4, 8];
const MAX_ENUM_VALUES: usize = 65_535;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScannedLibrary {
    pub library: GameLibrary,
    pub data_start: Address,
    pub data_size_bytes: usize,
}

struct SchemaInfo {
    address: Address,
    library: GameLibrary,
    name: String,
    project: String,
}

pub(crate) fn declared_types(
    memory: &impl ProcessMemory,
    libraries: &[ScannedLibrary],
    declared_class_vtables: &[Address],
    declared_type_offsets_bytes: (usize, usize),
) -> Result<(SchemaClassLayout, DeclaredTypes), SchemaBuilderError> {
    let mut infos = Vec::new();
    for scanned in libraries {
        infos.extend(schema_infos(memory, scanned)?);
    }
    let addresses: Vec<Address> = infos.iter().map(|info| info.address).collect();
    let (layout, classes) = SchemaClassLayout::find_for_declared_type(
        memory,
        &addresses,
        declared_class_vtables,
        declared_type_offsets_bytes,
    )?;
    let classes: HashSet<Address> = classes.into_iter().collect();
    let mut types = DeclaredTypes::default();
    for info in infos {
        if classes.contains(&info.address) {
            if let Some(wrapper) = wrapper(memory, &layout, &info)? {
                types.wrappers.push(wrapper);
            }
        } else if let Some(enumeration) = enumeration(memory, &info)? {
            types.enums.push(enumeration);
        }
    }
    Ok((layout, types))
}

fn schema_infos(
    memory: &impl ProcessMemory,
    scanned: &ScannedLibrary,
) -> Result<Vec<SchemaInfo>, SchemaBuilderError> {
    let data = memory.region(
        scanned.data_start,
        scanned.data_size_bytes,
        ValveData::SchemaTypeInfo,
    )?;
    let mut infos = Vec::new();
    for offset in (0..data.len().saturating_sub(INFO_SCAN_SIZE_BYTES)).step_by(POINTER_SIZE_BYTES) {
        let address = scanned.data_start + offset;
        if word_at(&data, offset) != address.0 {
            continue;
        }
        let Some(name) = text_at(memory, Address(word_at(&data, offset + INFO_NAME_OFFSET))) else {
            continue;
        };
        let Some(project) = text_at(
            memory,
            Address(word_at(&data, offset + INFO_PROJECT_OFFSET)),
        ) else {
            continue;
        };
        infos.push(SchemaInfo {
            address,
            library: scanned.library,
            name,
            project,
        });
    }
    Ok(infos)
}

fn enumeration(
    memory: &impl ProcessMemory,
    info: &SchemaInfo,
) -> Result<Option<DeclaredEnum>, SchemaBuilderError> {
    let [size_bytes] =
        memory.bytes::<1>(info.address + ENUM_SIZE_OFFSET, ValveData::SchemaTypeInfo)?;
    let [alignment_bytes] = memory.bytes::<1>(
        info.address + ENUM_ALIGNMENT_OFFSET,
        ValveData::SchemaTypeInfo,
    )?;
    if !INTEGER_SIZES.contains(&size_bytes) || !INTEGER_SIZES.contains(&alignment_bytes) {
        return Ok(None);
    }
    let value_count = usize::from(u16::from_le_bytes(memory.bytes(
        info.address + ENUM_VALUE_COUNT_OFFSET,
        ValveData::SchemaTypeInfo,
    )?));
    if value_count > MAX_ENUM_VALUES {
        return Err(SchemaBuilderError::LimitExceeded {
            kind: SchemaBuilderLimitKind::EnumValues,
            value: value_count,
            limit: MAX_ENUM_VALUES,
        });
    }
    let first_value =
        memory.pointer(info.address + ENUM_VALUES_OFFSET, ValveData::SchemaTypeInfo)?;
    if value_count > 0 && first_value.is_null() {
        return Err(SchemaBuilderError::UnexpectedData {
            data: ValveData::SchemaTypeInfo,
            address: info.address,
        });
    }
    let mut values = Vec::with_capacity(value_count);
    for index in 0..value_count {
        let value_address = first_value + index * ENUM_VALUE_BYTES;
        let value_name = required_text(
            memory,
            memory.pointer(value_address, ValveData::SchemaTypeInfo)?,
            info.address,
        )?;
        let value = i64::from_le_bytes(memory.bytes(
            value_address + ENUM_VALUE_VALUE_OFFSET,
            ValveData::SchemaTypeInfo,
        )?);
        values.push(DeclaredEnumValue {
            name: value_name,
            value,
        });
    }
    Ok(Some(DeclaredEnum {
        name: info.name.clone(),
        project: info.project.clone(),
        library: info.library.file_name().to_owned(),
        size_bytes,
        alignment_bytes,
        values,
    }))
}

fn wrapper(
    memory: &impl ProcessMemory,
    layout: &SchemaClassLayout,
    info: &SchemaInfo,
) -> Result<Option<DeclaredWrapper>, SchemaBuilderError> {
    let unexpected = || SchemaBuilderError::UnexpectedData {
        data: ValveData::SchemaTypeInfo,
        address: info.address,
    };
    let address = info.address;
    let metadata = layout.metadata(memory, address).ok_or_else(unexpected)?;
    let mut boxed_kind = None;
    for record in metadata {
        let entry_name = memory
            .named(record, ValveData::SchemaTypeInfo)
            .ok()
            .flatten()
            .ok_or_else(unexpected)?;
        if entry_name.starts_with(WRAPPER_METADATA_PREFIX) {
            boxed_kind = Some(entry_name);
        }
    }
    let Some(boxed_kind) = boxed_kind else {
        return Ok(None);
    };
    let records = layout.fields(memory, address).ok_or_else(unexpected)?;
    let mut fields = Vec::with_capacity(records.len());
    for record in records {
        let name = memory
            .named(record, ValveData::SchemaTypeInfo)
            .ok()
            .flatten()
            .ok_or_else(unexpected)?;
        let type_name = schema_field_type_name(memory, record).ok_or_else(unexpected)?;
        fields.push(DeclaredField { name, type_name });
    }
    Ok(Some(DeclaredWrapper {
        name: info.name.clone(),
        project: info.project.clone(),
        library: info.library.file_name().to_owned(),
        boxed_kind,
        fields,
    }))
}

fn text_at(memory: &impl ProcessMemory, pointer: Address) -> Option<String> {
    memory
        .optional_c_string(pointer, ValveData::SchemaTypeInfo)
        .ok()
        .flatten()
}

fn required_text(
    memory: &impl ProcessMemory,
    pointer: Address,
    info: Address,
) -> Result<String, SchemaBuilderError> {
    text_at(memory, pointer).ok_or(SchemaBuilderError::UnexpectedData {
        data: ValveData::SchemaTypeInfo,
        address: info,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::SyntheticMemory;
    use crate::schema_layout::tests::{BEFORE_MARCH_2026, DECLARED_CLASS_VTABLE, build};

    const DATA_START: usize = 0x10_0000;
    const DATA_SIZE_BYTES: usize = 0x3000;
    const INFO_NAMES: [&str; 3] = ["HeroID_t", "ELaneColor", "GameTick_t"];
    const ENUM_VALUES: [(&str, i64); 2] = [("k_ELaneColor_Invalid", 0), ("k_ELaneColor_Yellow", 1)];

    fn data_section(memory: &mut SyntheticMemory) {
        let infos = build(memory, &BEFORE_MARCH_2026);
        for (index, info) in infos.iter().enumerate() {
            memory.set_word(*info, *info);
            let name = 0x80_0000 + index * 0x40;
            memory.set_string(name, INFO_NAMES[index]);
            memory.set_word(info + INFO_NAME_OFFSET, name);
            if let Ok(declared) = memory.pointer(
                Address(*info) + BEFORE_MARCH_2026.declared_type_offset_bytes,
                ValveData::SchemaTypeInfo,
            ) && !declared.is_null()
            {
                memory.set_word(declared.0 + INFO_NAME_OFFSET, name);
            }
            let project = 0x81_0000 + index * 0x40;
            memory.set_string(project, "server");
            memory.set_word(info + INFO_PROJECT_OFFSET, project);
        }
        let enumeration = infos[1];
        memory.set_bytes(enumeration + ENUM_SIZE_OFFSET, &[4, 4]);
        memory.set_bytes(
            enumeration + ENUM_VALUE_COUNT_OFFSET,
            &u16::try_from(ENUM_VALUES.len()).unwrap().to_le_bytes(),
        );
        memory.set_word(enumeration + ENUM_VALUES_OFFSET, 0x82_0000);
        for (index, (name, value)) in ENUM_VALUES.iter().enumerate() {
            let record = 0x82_0000 + index * ENUM_VALUE_BYTES;
            let name_address = 0x83_0000 + index * 0x40;
            memory.set_string(name_address, name);
            memory.set_word(record, name_address);
            memory.set_bytes(record + ENUM_VALUE_VALUE_OFFSET, &value.to_le_bytes());
        }
    }

    #[test]
    fn the_enums_and_wrapper_types_of_a_data_section_are_read() -> Result<(), SchemaBuilderError> {
        let mut memory = SyntheticMemory::default();
        data_section(&mut memory);
        let scanned = [ScannedLibrary {
            library: GameLibrary::Server,
            data_start: Address(DATA_START),
            data_size_bytes: DATA_SIZE_BYTES,
        }];
        let (layout, types) = declared_types(
            &memory,
            &scanned,
            &[Address(DECLARED_CLASS_VTABLE)],
            (
                BEFORE_MARCH_2026.declared_type_offset_bytes,
                BEFORE_MARCH_2026.declared_type_back_offset_bytes,
            ),
        )?;
        assert_eq!(layout, BEFORE_MARCH_2026);
        let [enumeration] = &types.enums[..] else {
            panic!("one enum: {:?}", types.enums);
        };
        assert_eq!(enumeration.name, "ELaneColor");
        assert_eq!(enumeration.project, "server");
        assert_eq!(
            (enumeration.size_bytes, enumeration.alignment_bytes),
            (4, 4)
        );
        let values: Vec<(&str, i64)> = enumeration
            .values
            .iter()
            .map(|value| (value.name.as_str(), value.value))
            .collect();
        assert_eq!(values, ENUM_VALUES);
        let wrappers: Vec<&str> = types
            .wrappers
            .iter()
            .map(|wrapper| wrapper.name.as_str())
            .collect();
        assert_eq!(wrappers, ["HeroID_t", "GameTick_t"]);
        assert_eq!(types.wrappers[0].boxed_kind, "MIsBoxedIntegerType");
        assert_eq!(types.wrappers[0].fields[0].type_name, "uint32");
        Ok(())
    }
}
