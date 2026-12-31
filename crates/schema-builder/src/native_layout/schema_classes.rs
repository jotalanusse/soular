use std::collections::BTreeSet;

use iced_x86::{Code, Instruction, OpKind, Register};
use serde::Deserialize;
use soular_ids::Sha256;

use crate::address::POINTER_SIZE_BYTES;
use crate::code::CodeIndex;
use crate::error::{Anchor, SchemaBuilderError};
use crate::image::{LibraryImage, Rva};
use crate::source_family::fingerprint;
use crate::valve_names::DECLARED_CLASS_TYPE;

const SOURCE: &str = include_str!("../../data/schema-class-source-family.json");
const TYPE_SCOPE: &str = "CSchemaSystemTypeScope";
const BASE_REGISTRATION: &str = "%s:%s needs base %s:%s to be registered\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaClassSource {
    pub declared_type_offset_bytes: usize,
    pub declared_type_back_offset_bytes: usize,
    pub registration: Rva,
    pub declared_type_store: Rva,
    pub factory_call: Rva,
    pub factory: Rva,
    pub scope_registration: Rva,
    pub setter: Rva,
    pub back_pointer_store: Rva,
}

impl SchemaClassSource {
    pub fn find(image: &LibraryImage) -> Result<Self, SchemaBuilderError> {
        let profiles: Vec<Profile> = serde_json::from_str(SOURCE).map_err(|_| not_found(image))?;
        let code = CodeIndex::build(image);
        let class_tables = image.rtti_vtables(DECLARED_CLASS_TYPE);
        let scopes = image.rtti_vtables(TYPE_SCOPE);
        let registrations: BTreeSet<_> = image
            .find_c_strings(BASE_REGISTRATION)
            .into_iter()
            .flat_map(|diagnostic| code.functions_referencing(diagnostic))
            .collect();
        let mut candidates = Vec::new();
        for registration in registrations {
            let Some(instructions) = code.instructions(image, registration) else {
                continue;
            };
            for profile in &profiles {
                if profile.registration.matches(registration, &instructions) {
                    for &scope in &scopes {
                        if let Some(binding) =
                            profile.bind(image, &code, &class_tables, scope, &instructions)
                        {
                            candidates.push(binding);
                        }
                    }
                }
            }
        }
        let first = candidates
            .first()
            .copied()
            .ok_or_else(|| not_found(image))?;
        if candidates.iter().any(|binding| {
            binding.declared_type_offset_bytes != first.declared_type_offset_bytes
                || binding.declared_type_back_offset_bytes != first.declared_type_back_offset_bytes
        }) {
            return Err(SchemaBuilderError::AnchorsDisagree {
                path: image.path().to_path_buf(),
                anchor: Anchor::SchemaDeclaredClass,
            });
        }
        Ok(first)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    #[serde(rename = "source_sha256")]
    _source_sha256: Sha256,
    registration: Shape,
    scope_registration: Shape,
    factory: Shape,
    setter: Shape,
    scope_registration_slot: usize,
    registration_name_load_index: usize,
    registration_call_index: usize,
    declared_type_store_index: usize,
    scope_name_load_index: usize,
    scope_factory_call_index: usize,
    setter_call_index: usize,
    class_table_load_index: usize,
    class_table_store_index: usize,
    back_pointer_init_index: usize,
    back_pointer_store_index: usize,
}

impl Profile {
    fn bind(
        &self,
        image: &LibraryImage,
        code: &CodeIndex,
        class_tables: &[Rva],
        scope: Rva,
        registration: &[Instruction],
    ) -> Option<SchemaClassSource> {
        let name = registration.get(self.registration_name_load_index)?;
        let call = registration.get(self.registration_call_index)?;
        let store = registration.get(self.declared_type_store_index)?;
        let slot = virtual_slot(call)?;
        let functions = image.vtable_functions(scope);
        let factory = *functions.get(slot)?;
        let scope_registration = *functions.get(self.scope_registration_slot)?;
        let scoped = self
            .scope_registration
            .read(image, code, scope_registration)?;
        let scope_name = scoped.get(self.scope_name_load_index)?;
        let scope_call = scoped.get(self.scope_factory_call_index)?;
        let setter_call = scoped.get(self.setter_call_index)?;
        let setter = direct_target(setter_call)?;
        if !loads_name(name)
            || !loads_name(scope_name)
            || name.memory_displacement64() != scope_name.memory_displacement64()
            || virtual_slot(scope_call)? != slot
            || !stores_pointer(store, name.memory_base(), Register::RAX)
        {
            return None;
        }
        let factory_body = self.factory.read(image, code, factory)?;
        let setter_body = self.setter.read(image, code, setter)?;
        let table_load = factory_body.get(self.class_table_load_index)?;
        let table_store = factory_body.get(self.class_table_store_index)?;
        let back_init = factory_body.get(self.back_pointer_init_index)?;
        let back_store = setter_body.get(self.back_pointer_store_index)?;
        if table_load.code() != Code::Lea_r64_m
            || !table_load.is_ip_rel_memory_operand()
            || !class_tables
                .iter()
                .any(|table| u64::from(table.0) == table_load.ip_rel_memory_address())
            || !stores_pointer(table_store, Register::RAX, table_load.op0_register())
            || table_store.memory_displacement64() != 0
            || !stores_pointer(back_init, Register::RAX, Register::RBX)
            || !stores_pointer(back_store, Register::RCX, Register::RDX)
            || back_init.memory_displacement64() != back_store.memory_displacement64()
        {
            return None;
        }
        Some(SchemaClassSource {
            declared_type_offset_bytes: usize::try_from(store.memory_displacement64()).ok()?,
            declared_type_back_offset_bytes: usize::try_from(back_store.memory_displacement64())
                .ok()?,
            registration: position(registration.first()?)?,
            declared_type_store: position(store)?,
            factory_call: position(call)?,
            factory,
            scope_registration,
            setter,
            back_pointer_store: position(back_store)?,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shape {
    sha256: Sha256,
    instruction_count: usize,
}

impl Shape {
    fn matches(&self, function: Rva, instructions: &[Instruction]) -> bool {
        instructions.len() == self.instruction_count
            && fingerprint(function, instructions).ok() == Some(self.sha256)
    }

    fn read(
        &self,
        image: &LibraryImage,
        code: &CodeIndex,
        function: Rva,
    ) -> Option<Vec<Instruction>> {
        let instructions = code.instructions(image, function)?;
        self.matches(function, &instructions)
            .then_some(instructions)
    }
}

fn loads_name(instruction: &Instruction) -> bool {
    instruction.code() == Code::Mov_r64_rm64
        && instruction.op0_register() == Register::R8
        && instruction.op1_kind() == OpKind::Memory
        && instruction.memory_index() == Register::None
        && !instruction.is_ip_rel_memory_operand()
}

fn virtual_slot(instruction: &Instruction) -> Option<usize> {
    let offset = usize::try_from(instruction.memory_displacement64()).ok()?;
    (instruction.code() == Code::Call_rm64
        && instruction.op0_kind() == OpKind::Memory
        && instruction.memory_base() == Register::RAX
        && instruction.memory_index() == Register::None
        && offset.is_multiple_of(POINTER_SIZE_BYTES))
    .then_some(offset / POINTER_SIZE_BYTES)
}

fn direct_target(instruction: &Instruction) -> Option<Rva> {
    if instruction.code() != Code::Call_rel32_64 {
        return None;
    }
    u32::try_from(instruction.near_branch_target())
        .ok()
        .map(Rva)
}

fn stores_pointer(instruction: &Instruction, base: Register, source: Register) -> bool {
    instruction.code() == Code::Mov_rm64_r64
        && instruction.op0_kind() == OpKind::Memory
        && instruction.memory_base() == base
        && instruction.memory_index() == Register::None
        && instruction.op1_register() == source
}

fn position(instruction: &Instruction) -> Option<Rva> {
    u32::try_from(instruction.ip()).ok().map(Rva)
}

fn not_found(image: &LibraryImage) -> SchemaBuilderError {
    SchemaBuilderError::AnchorNotFound {
        path: image.path().to_path_buf(),
        anchor: Anchor::SchemaDeclaredClass,
        match_count: 0,
    }
}
