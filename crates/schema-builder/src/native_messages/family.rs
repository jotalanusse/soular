use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{FlowControl, Instruction, Mnemonic, OpKind, Register};
use serde::Deserialize;
use soular_ids::Sha256;

use crate::image::{LibraryImage, Rva, ThreadLocalStorage};
use crate::image_analysis::ImageAnalysis;
use crate::source_family::fingerprint;

const SOURCE: &str = include_str!("../../data/native-message-source-family.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub(super) enum Role {
    TypeName,
    MetadataGetter,
    MetadataHelper,
    MetadataConsumer,
    Postorder,
    TransportReader,
    TransportWriter,
    ProtoParser,
    ProtoSerializer,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Family {
    source_sha256: Sha256,
    functions: Vec<Function>,
}

impl Family {
    pub(super) fn read() -> Option<Self> {
        let family: Self = serde_json::from_str(SOURCE).ok()?;
        let mut unique = BTreeSet::new();
        if family.functions.iter().any(|entry| {
            !unique.insert((entry.role, entry.sha256))
                || (entry.role == Role::TransportReader) != entry.source_sha256.is_some()
        }) || family
            .functions
            .iter()
            .map(|entry| entry.role)
            .collect::<BTreeSet<_>>()
            .len()
            != 9
        {
            return None;
        }
        Some(family)
    }

    pub(super) fn sha256() -> Sha256 {
        Sha256::from_content(SOURCE.as_bytes())
    }

    pub(super) fn source_sha256(&self) -> Sha256 {
        self.source_sha256
    }

    pub(super) fn linked_callee(
        &self,
        analysis: &mut ImageAnalysis<'_>,
        function: Rva,
        parent_role: Role,
        callee_role: Role,
    ) -> Option<(Rva, &Function)> {
        let instructions = analysis.instructions(function)?;
        let entry = self.matching_function(analysis.image, parent_role, function, &instructions)?;
        let positions: Vec<_> = entry
            .callees
            .iter()
            .filter(|(_, role)| **role == callee_role)
            .map(|(position, _)| *position)
            .collect();
        let mut candidates = BTreeSet::new();
        for position in positions {
            let instruction = instructions.get(position)?;
            if instruction.flow_control() != FlowControl::Call
                || instruction.op0_kind() != OpKind::NearBranch64
            {
                return None;
            }
            candidates.insert(Rva(u32::try_from(instruction.near_branch_target()).ok()?));
        }
        let [candidate] = candidates.into_iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        let instructions = analysis.instructions(candidate)?;
        self.accepts(analysis.image, callee_role, candidate, &instructions)
            .then_some((candidate, entry))
    }

    pub(super) fn accepts(
        &self,
        image: &LibraryImage,
        role: Role,
        function: Rva,
        instructions: &[Instruction],
    ) -> bool {
        self.matching_function(image, role, function, instructions)
            .is_some()
    }

    fn matching_function(
        &self,
        image: &LibraryImage,
        role: Role,
        function: Rva,
        instructions: &[Instruction],
    ) -> Option<&Function> {
        let normalized;
        let instructions = if role == Role::MetadataConsumer {
            tls_operand(image, instructions)?;
            normalized = {
                let mut instructions = instructions.to_vec();
                instructions[19].set_immediate32(0);
                instructions
            };
            normalized.as_slice()
        } else {
            instructions
        };
        self.functions.iter().find(|entry| {
            entry.role == role
                && entry.instruction_count == instructions.len()
                && fingerprint(function, instructions).ok() == Some(entry.sha256)
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Function {
    pub(super) source_sha256: Option<Sha256>,
    role: Role,
    sha256: Sha256,
    instruction_count: usize,
    callees: BTreeMap<usize, Role>,
}

pub(super) fn tls_operand(
    image: &LibraryImage,
    instructions: &[Instruction],
) -> Option<(ThreadLocalStorage, u32)> {
    let tls = image.thread_local_storage()?;
    let index_load = instructions.get(17)?;
    let thread_array = instructions.get(18)?;
    let offset = instructions.get(19)?;
    if index_load.mnemonic() != Mnemonic::Mov
        || index_load.op0_register() != Register::R8D
        || !index_load.is_ip_rel_memory_operand()
        || index_load.ip_rel_memory_address() != u64::from(tls.index.0)
        || thread_array.mnemonic() != Mnemonic::Mov
        || thread_array.op0_register() != Register::RAX
        || thread_array.memory_segment() != Register::GS
        || thread_array.memory_displacement64() != 88
        || offset.mnemonic() != Mnemonic::Mov
        || offset.op0_register() != Register::ECX
        || offset.op1_kind() != OpKind::Immediate32
    {
        return None;
    }
    let offset = offset.immediate32();
    if offset.checked_add(4)? > tls.size_bytes || tls.zero_fill_size_bytes != 0 {
        return None;
    }
    let word = image.file_backed_bytes(tls.template.checked_add(offset)?, 4)?;
    if word != i32::MIN.to_le_bytes() {
        return None;
    }
    Some((tls, offset))
}
