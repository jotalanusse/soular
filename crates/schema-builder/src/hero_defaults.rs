#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use iced_x86::{Code, FlowControl, Instruction, OpKind, Register};

use crate::code::CodeIndex;
use crate::{Anchor, LibraryImage, Rva, SchemaBuilderError};

const SCHEMA_CLASS_NAME: &str = "CitadelHeroData_t";
const CLASS_FIELD_COUNT: u32 = 28;
const CLASS_FIELDS: u32 = 40;
const FIELD_SIZE: u32 = 32;
const FIELD_OFFSET: u32 = 16;

pub fn hero_float_defaults<const N: usize>(
    image: &LibraryImage,
    fields: [&str; N],
) -> Result<[f32; N], SchemaBuilderError> {
    let error = |match_count| SchemaBuilderError::AnchorNotFound {
        path: image.path().to_path_buf(),
        anchor: Anchor::HeroDefaults,
        match_count,
    };
    let offsets = image
        .relocated_pointers()
        .iter()
        .filter(|pointer| {
            image.c_string(pointer.target, SCHEMA_CLASS_NAME.len() + 1) == Some(SCHEMA_CLASS_NAME)
        })
        .filter_map(|pointer| field_offsets(image, pointer.slot, &fields))
        .collect::<BTreeSet<_>>();
    let [offsets] = offsets
        .into_iter()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|v: Vec<_>| error(v.len()))?;
    let code = CodeIndex::build(image);
    let mut defaults = BTreeSet::new();
    for table in image.named_rtti_vtables(".?AUCitadelHeroData_t@@") {
        for function in code.functions_referencing(table) {
            if let Some(body) = code.instructions(image, function)
                && let Some(bits) = constructor_defaults(&body, table, &offsets)
            {
                defaults.insert(bits);
            }
        }
    }
    let [bits] = defaults
        .into_iter()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|v: Vec<_>| error(v.len()))?;
    Ok(bits.map(f32::from_bits))
}

fn field_offsets<const N: usize>(
    image: &LibraryImage,
    binding: Rva,
    names: &[&str; N],
) -> Option<[u32; N]> {
    let field_count = u16::from_le_bytes(
        image
            .file_backed_bytes(binding.checked_add(CLASS_FIELD_COUNT)?, 2)?
            .try_into()
            .ok()?,
    );
    let fields = image.pointer_in_slot(binding.checked_add(CLASS_FIELDS)?)?;
    let mut offsets = [None; N];
    for i in 0..u32::from(field_count) {
        let field = fields.checked_add(i * FIELD_SIZE)?;
        let name = image.c_string(image.pointer_in_slot(field)?, 1024)?;
        if let Some(index) = names.iter().position(|&wanted| wanted == name) {
            let offset = u32::from_le_bytes(
                image
                    .file_backed_bytes(field.checked_add(FIELD_OFFSET)?, 4)?
                    .try_into()
                    .ok()?,
            );
            if offsets[index].replace(offset).is_some() {
                return None;
            }
        }
    }
    offsets
        .into_iter()
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

fn constructor_defaults<const N: usize>(
    body: &[Instruction],
    table: Rva,
    offsets: &[u32; N],
) -> Option<[u32; N]> {
    let install = body.windows(2).position(|pair| {
        let [load, store] = pair else { return false };
        load.code() == Code::Lea_r64_m
            && load.is_ip_rel_memory_operand()
            && load.ip_rel_memory_address() == u64::from(table.0)
            && store.code() == Code::Mov_rm64_r64
            && store.op0_kind() == OpKind::Memory
            && store.memory_base() == Register::RCX
            && store.memory_index() == Register::None
            && store.memory_displacement64() == 0
            && store.op1_register() == load.op0_register()
    })?;
    let mut values = [None; N];
    for instruction in &body[install + 2..] {
        if instruction.flow_control() != FlowControl::Next
            || instruction.op0_register().full_register() == Register::RCX
        {
            break;
        }
        if instruction.op0_kind() != OpKind::Memory || instruction.memory_base() != Register::RCX {
            continue;
        }
        if instruction.memory_index() != Register::None {
            return None;
        }
        let start = instruction.memory_displacement64();
        let end = start.checked_add(u64::try_from(instruction.memory_size().size()).ok()?)?;
        for (offset, value) in offsets.iter().copied().map(u64::from).zip(&mut values) {
            if start >= offset + 4 || end <= offset {
                continue;
            }
            if start != offset || instruction.code() != Code::Mov_rm32_imm32 || value.is_some() {
                return None;
            }
            *value = Some(instruction.immediate32());
        }
    }
    values
        .into_iter()
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}
