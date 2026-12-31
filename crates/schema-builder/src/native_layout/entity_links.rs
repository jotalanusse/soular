use std::collections::BTreeMap;

use iced_x86::{Code, Instruction, OpKind, Register};
use serde::Deserialize;
use soular_ids::Sha256;

use crate::code::CodeIndex;
use crate::error::{Anchor, SchemaBuilderError};
use crate::image::{LibraryImage, Rva};
use crate::source_family::fingerprint;

const SOURCE: &str = include_str!("../../data/entity-class-link-source-family.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityClassLink {
    pub next_offset_bytes: usize,
    pub constructor: Rva,
    pub old_head_load: Rva,
    pub next_store: Rva,
    pub head_store: Rva,
    pub iterator: Rva,
    pub iterator_head_load: Rva,
    pub iterator_next_load: Rva,
}

impl EntityClassLink {
    pub fn find(image: &LibraryImage, head: Rva) -> Result<Self, SchemaBuilderError> {
        let family: Family = serde_json::from_str(SOURCE).map_err(|_| not_found(image, 0))?;
        let code = CodeIndex::build(image);
        let mut constructors = BTreeMap::new();
        let mut iterators = BTreeMap::new();
        for function in code.functions_referencing(head) {
            let Some(instructions) = code.instructions(image, function) else {
                continue;
            };
            for profile in &family.constructors {
                if profile.shape.accepts(function, &instructions)
                    && let Some(binding) = profile.bind(&instructions, head)
                {
                    constructors.insert(function, binding);
                }
            }
            for profile in &family.iterators {
                if profile.shape.accepts(function, &instructions)
                    && let Some(binding) = profile.bind(&instructions, head)
                {
                    iterators.insert(function, binding);
                }
            }
        }
        let offsets: std::collections::BTreeSet<_> = constructors
            .values()
            .map(|binding| binding.offset_bytes)
            .chain(iterators.values().map(|binding| binding.offset_bytes))
            .collect();
        if offsets.len() > 1 {
            return Err(SchemaBuilderError::AnchorsDisagree {
                path: image.path().to_path_buf(),
                anchor: Anchor::EntityClassList,
            });
        }
        let ((constructor, registration), (iterator, traversal)) = constructors
            .first_key_value()
            .zip(iterators.first_key_value())
            .ok_or_else(|| not_found(image, constructors.len() + iterators.len()))?;
        Ok(Self {
            next_offset_bytes: registration.offset_bytes,
            constructor: *constructor,
            old_head_load: registration.load,
            next_store: registration.member,
            head_store: registration.store,
            iterator: *iterator,
            iterator_head_load: traversal.load,
            iterator_next_load: traversal.member,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Family {
    constructors: Vec<Constructor>,
    iterators: Vec<Iterator>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shape {
    #[serde(rename = "source_sha256")]
    _source_sha256: Sha256,
    sha256: Sha256,
    instruction_count: usize,
}

impl Shape {
    fn accepts(&self, function: Rva, instructions: &[Instruction]) -> bool {
        self.instruction_count == instructions.len()
            && fingerprint(function, instructions).ok() == Some(self.sha256)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Constructor {
    #[serde(flatten)]
    shape: Shape,
    old_head_load_index: usize,
    next_store_index: usize,
    head_store_index: usize,
}

impl Constructor {
    fn bind(&self, instructions: &[Instruction], head: Rva) -> Option<Binding> {
        let load = instructions.get(self.old_head_load_index)?;
        let member = instructions.get(self.next_store_index)?;
        let store = instructions.get(self.head_store_index)?;
        if load.code() != Code::Mov_r64_rm64
            || load.op0_kind() != OpKind::Register
            || !head_memory(load, head)
            || member.code() != Code::Mov_rm64_r64
            || member.op0_kind() != OpKind::Memory
            || member.memory_base() != Register::RCX
            || member.memory_index() != Register::None
            || member.op1_register() != load.op0_register()
            || store.code() != Code::Mov_rm64_r64
            || !head_memory(store, head)
            || store.op1_register() != member.memory_base()
        {
            return None;
        }
        Some(Binding {
            offset_bytes: usize::try_from(member.memory_displacement64()).ok()?,
            load: position(load)?,
            member: position(member)?,
            store: position(store)?,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Iterator {
    #[serde(flatten)]
    shape: Shape,
    head_load_index: usize,
    next_load_index: usize,
}

impl Iterator {
    fn bind(&self, instructions: &[Instruction], head: Rva) -> Option<Binding> {
        let load = instructions.get(self.head_load_index)?;
        let member = instructions.get(self.next_load_index)?;
        if load.code() != Code::Mov_r64_rm64
            || load.op0_kind() != OpKind::Register
            || !head_memory(load, head)
            || member.code() != Code::Mov_r64_rm64
            || member.op1_kind() != OpKind::Memory
            || member.op0_register() != load.op0_register()
            || member.memory_base() != load.op0_register()
            || member.memory_index() != Register::None
        {
            return None;
        }
        Some(Binding {
            offset_bytes: usize::try_from(member.memory_displacement64()).ok()?,
            load: position(load)?,
            member: position(member)?,
            store: position(member)?,
        })
    }
}

#[derive(Clone, Copy)]
struct Binding {
    offset_bytes: usize,
    load: Rva,
    member: Rva,
    store: Rva,
}

fn head_memory(instruction: &Instruction, head: Rva) -> bool {
    instruction.is_ip_rel_memory_operand()
        && instruction.ip_rel_memory_address() == u64::from(head.0)
}

fn position(instruction: &Instruction) -> Option<Rva> {
    u32::try_from(instruction.ip()).ok().map(Rva)
}

fn not_found(image: &LibraryImage, match_count: usize) -> SchemaBuilderError {
    SchemaBuilderError::AnchorNotFound {
        path: image.path().to_path_buf(),
        anchor: Anchor::EntityClassList,
        match_count,
    }
}
