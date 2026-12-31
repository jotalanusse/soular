#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use iced_x86::{FlowControl, Instruction, Mnemonic, OpKind, Register};

use soular_definitions::{
    DefinitionsError, ExtractedProtoFile, ExtractedProtoSet, ProtoDescriptorConsumer,
    ProtoDescriptorEvidence, ProtoDescriptorLayout, ProtoSourceEvidence,
    descriptor_message_postorder,
};
use soular_ids::Sha256;

use crate::image::{LibraryImage, Rva};
use crate::image_analysis::ImageAnalysis;

const MAX_PROTO_NAME_SIZE_BYTES: usize = 512;
const MAX_PROTO_DESCRIPTOR_SIZE_BYTES: usize = 16 * 1024 * 1024;
const MAX_CONSUMER_CALL_DEPTH: usize = 8;
const MAX_CONSUMER_STATES: usize = 4096;
const TABLE_NAME_OFFSET_BYTES: u32 = 16;
const TABLE_LENGTH_OFFSET_BYTES: u32 = 4;
const TABLE_POINTER_OFFSET_BYTES: u32 = 8;
const GENERAL_REGISTERS: [Register; 16] = [
    Register::RAX,
    Register::RCX,
    Register::RDX,
    Register::RBX,
    Register::RSP,
    Register::RBP,
    Register::RSI,
    Register::RDI,
    Register::R8,
    Register::R9,
    Register::R10,
    Register::R11,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

#[derive(Debug)]
pub struct NativeProtoExtraction {
    pub proto_set: ExtractedProtoSet,
    pub sources: Vec<ProtoSourceEvidence>,
}

#[derive(Debug)]
pub struct NativeProtoLibrary {
    pub descriptors: Vec<ExtractedProtoFile>,
    pub source: ProtoSourceEvidence,
}

#[derive(Debug, thiserror::Error)]
pub enum NativeProtoError {
    #[error("descriptor table {table_rva:?} in {library_name} is invalid: {problem}")]
    InvalidTable {
        library_name: String,
        table_rva: Rva,
        problem: NativeProtoProblem,
    },
    #[error("the exact native descriptor set is invalid")]
    InvalidSet { source: DefinitionsError },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NativeProtoProblem {
    #[error("the descriptor pointer has no bounded DIR64 relocation")]
    MissingDescriptorPointer,
    #[error("the descriptor length {size_bytes} is outside 1..={limit}")]
    InvalidLength { size_bytes: i32, limit: usize },
    #[error("the native table or descriptor is outside file-backed sections")]
    SpanPastEnd,
    #[error("no bounded native table-to-byte-consumer path was found")]
    MissingConsumer,
    #[error("{candidate_count} contradictory native descriptor consumers were found")]
    AmbiguousConsumers { candidate_count: usize },
}

#[derive(Debug, Clone, Copy)]
struct Consumer {
    function: Rva,
    length_load: Rva,
    pointer_load: Rva,
    call: Rva,
    parser: Rva,
}

struct Analysis<'image> {
    native: ImageAnalysis<'image>,
    consumers: BTreeMap<Rva, Vec<Consumer>>,
}

impl<'image> Analysis<'image> {
    fn new(image: &'image LibraryImage) -> Self {
        Self {
            native: ImageAnalysis::new(image),
            consumers: BTreeMap::new(),
        }
    }

    fn consumers(&mut self, function: Rva) -> Vec<Consumer> {
        if let Some(consumers) = self.consumers.get(&function) {
            return consumers.clone();
        }
        let consumers = self
            .native
            .instructions(function)
            .map_or_default(|instructions| recognize_consumers(function, &instructions))
            .into_iter()
            .filter(|consumer| self.native.image.is_executable(consumer.parser))
            .collect::<Vec<_>>();
        self.consumers.insert(function, consumers.clone());
        consumers
    }

    fn witnesses(&mut self, table: Rva) -> Vec<ProtoDescriptorConsumer> {
        let functions = self.native.code.functions_referencing(table);
        let mut witnesses = Vec::new();
        for function in functions {
            let Some(instructions) = self.native.instructions(function) else {
                continue;
            };
            for (index, instruction) in instructions.iter().enumerate() {
                if instruction.mnemonic() != Mnemonic::Lea
                    || instruction.op0_kind() != OpKind::Register
                    || instruction.op0_register().size() != 8
                    || !instruction.is_ip_rel_memory_operand()
                    || instruction.ip_rel_memory_address() != u64::from(table.0)
                {
                    continue;
                }
                let Some(reference) = instruction_rva(instruction) else {
                    continue;
                };
                self.trace(
                    &Trace {
                        function,
                        position: index,
                        aliases: 0,
                        reference,
                        reference_function: function,
                        path: vec![function.0],
                    },
                    &mut witnesses,
                );
            }
        }
        witnesses.sort_by_key(|witness| (witness.reference_rva, witness.parse_call_rva));
        witnesses.dedup();
        witnesses
    }

    fn trace(&mut self, trace: &Trace, witnesses: &mut Vec<ProtoDescriptorConsumer>) {
        if trace.position == 0 && trace.aliases & register_mask(Register::RCX) != 0 {
            let consumers = self.consumers(trace.function);
            if !consumers.is_empty() {
                for consumer in consumers {
                    witnesses.push(ProtoDescriptorConsumer {
                        reference_rva: trace.reference.0,
                        reference_function_rva: trace.reference_function.0,
                        consumer_function_rva: consumer.function.0,
                        length_load_rva: consumer.length_load.0,
                        pointer_load_rva: consumer.pointer_load.0,
                        parse_call_rva: consumer.call.0,
                        parser_function_rva: consumer.parser.0,
                        call_path_rvas: trace.path.clone(),
                    });
                }
                return;
            }
        }
        let Some(instructions) = self.native.instructions(trace.function) else {
            return;
        };
        let indices: BTreeMap<u64, usize> = instructions
            .iter()
            .enumerate()
            .map(|(index, instruction)| (instruction.ip(), index))
            .collect();
        let mut pending = VecDeque::from([(trace.position, trace.aliases)]);
        let mut visited = BTreeSet::new();
        while let Some((position, mut aliases)) = pending.pop_front() {
            if visited.len() >= MAX_CONSUMER_STATES || !visited.insert((position, aliases)) {
                continue;
            }
            let Some(instruction) = instructions.get(position) else {
                continue;
            };
            match instruction.flow_control() {
                FlowControl::Call | FlowControl::UnconditionalBranch => {
                    if let Some(target) = branch_rva(instruction)
                        && !indices.contains_key(&u64::from(target.0))
                    {
                        self.trace_call(trace, target, aliases, witnesses);
                    }
                    if instruction.flow_control() == FlowControl::Call {
                        aliases &= !volatile_registers();
                        pending.push_back((position + 1, aliases));
                    } else if let Some(target) = indices.get(&instruction.near_branch_target()) {
                        pending.push_back((*target, aliases));
                    }
                }
                FlowControl::ConditionalBranch => {
                    if let Some(target) = indices.get(&instruction.near_branch_target()) {
                        pending.push_back((*target, aliases));
                    }
                    pending.push_back((position + 1, aliases));
                }
                FlowControl::Next => {
                    update_aliases(instruction, &mut aliases, Some(trace.reference));
                    pending.push_back((position + 1, aliases));
                }
                FlowControl::IndirectBranch
                | FlowControl::Return
                | FlowControl::IndirectCall
                | FlowControl::Interrupt
                | FlowControl::XbeginXabortXend
                | FlowControl::Exception => {}
            }
        }
    }

    fn trace_call(
        &mut self,
        trace: &Trace,
        target: Rva,
        aliases: u16,
        witnesses: &mut Vec<ProtoDescriptorConsumer>,
    ) {
        if aliases & argument_registers() == 0 || trace.path.len() >= MAX_CONSUMER_CALL_DEPTH {
            return;
        }
        let Some(function) = self.native.code.function_containing(target) else {
            return;
        };
        if function != target || trace.path.contains(&function.0) {
            return;
        }
        let mut path = trace.path.clone();
        path.push(function.0);
        self.trace(
            &Trace {
                function,
                position: 0,
                aliases: aliases & argument_registers(),
                reference: trace.reference,
                reference_function: trace.reference_function,
                path,
            },
            witnesses,
        );
    }
}

struct Trace {
    function: Rva,
    position: usize,
    aliases: u16,
    reference: Rva,
    reference_function: Rva,
    path: Vec<u32>,
}

pub fn extract_proto_set(
    libraries: &[(&str, &LibraryImage)],
) -> Result<NativeProtoExtraction, NativeProtoError> {
    let mut descriptors = Vec::new();
    let mut sources = Vec::new();
    for (library_name, image) in libraries {
        let library = extract_proto_library(library_name, image)?;
        descriptors.extend(library.descriptors);
        sources.push(library.source);
    }
    let proto_set = ExtractedProtoSet::from_descriptors(descriptors)
        .map_err(|source| NativeProtoError::InvalidSet { source })?;
    Ok(NativeProtoExtraction { proto_set, sources })
}

pub fn extract_proto_library(
    library_name: &str,
    image: &LibraryImage,
) -> Result<NativeProtoLibrary, NativeProtoError> {
    let mut descriptors = Vec::new();
    let mut analysis = Analysis::new(image);
    let mut evidence = Vec::new();
    for pointer in image.relocated_pointers() {
        let Some(file_name) = image.c_string(pointer.target, MAX_PROTO_NAME_SIZE_BYTES) else {
            continue;
        };
        if !is_proto_name(file_name) {
            continue;
        }
        let Some(table) = pointer.slot.0.checked_sub(TABLE_NAME_OFFSET_BYTES).map(Rva) else {
            continue;
        };
        let invalid = |problem| NativeProtoError::InvalidTable {
            library_name: library_name.to_owned(),
            table_rva: table,
            problem,
        };
        let (descriptor, descriptor_rva) = descriptor_span(image, table).map_err(invalid)?;
        let consumers = analysis.witnesses(table);
        qualify_consumer_identities(
            consumers
                .iter()
                .map(|consumer| (consumer.consumer_function_rva, consumer.parser_function_rva)),
        )
        .map_err(invalid)?;
        evidence.push(ProtoDescriptorEvidence {
            file_name: file_name.to_owned(),
            table_rva: table.0,
            descriptor_rva: descriptor_rva.0,
            file_name_rva: pointer.target.0,
            descriptor_size_bytes: descriptor.len(),
            descriptor_sha256: Sha256::from_content(descriptor),
            consumers,
        });
        descriptors.push(ExtractedProtoFile {
            name: file_name.to_owned(),
            library: library_name.to_owned(),
            descriptor: descriptor.to_vec(),
        });
    }
    evidence.sort_by_key(|descriptor| descriptor.table_rva);
    let source = ProtoSourceEvidence {
        library_name: library_name.to_owned(),
        library_sha256: image.source_sha256(),
        layout: ProtoDescriptorLayout::MsvcProtobufX64,
        descriptors: evidence,
    };
    for descriptor in &descriptors {
        descriptor_message_postorder(descriptor)
            .map_err(|source| NativeProtoError::InvalidSet { source })?;
    }
    Ok(NativeProtoLibrary {
        descriptors,
        source,
    })
}

fn descriptor_span(image: &LibraryImage, table: Rva) -> Result<(&[u8], Rva), NativeProtoProblem> {
    let record = image
        .file_backed_bytes(table, TABLE_NAME_OFFSET_BYTES as usize + 8)
        .ok_or(NativeProtoProblem::SpanPastEnd)?;
    let raw_size_bytes = record
        .get(TABLE_LENGTH_OFFSET_BYTES as usize..TABLE_POINTER_OFFSET_BYTES as usize)
        .and_then(|bytes| bytes.try_into().ok())
        .map(i32::from_le_bytes)
        .ok_or(NativeProtoProblem::SpanPastEnd)?;
    let size_bytes = usize::try_from(raw_size_bytes)
        .ok()
        .filter(|size| *size > 0 && *size <= MAX_PROTO_DESCRIPTOR_SIZE_BYTES)
        .ok_or(NativeProtoProblem::InvalidLength {
            size_bytes: raw_size_bytes,
            limit: MAX_PROTO_DESCRIPTOR_SIZE_BYTES,
        })?;
    let slot = table
        .checked_add(TABLE_POINTER_OFFSET_BYTES)
        .ok_or(NativeProtoProblem::SpanPastEnd)?;
    let descriptor = image
        .pointer_in_slot(slot)
        .ok_or(NativeProtoProblem::MissingDescriptorPointer)?;
    let bytes = image
        .file_backed_bytes(descriptor, size_bytes)
        .ok_or(NativeProtoProblem::SpanPastEnd)?;
    Ok((bytes, descriptor))
}

fn recognize_consumers(function: Rva, instructions: &[Instruction]) -> Vec<Consumer> {
    if !instructions.iter().any(|instruction| {
        instruction.mnemonic() == Mnemonic::Call && branch_rva(instruction) == Some(function)
    }) {
        return Vec::new();
    }
    let mut consumers = Vec::new();
    for (position, triple) in instructions.windows(3).enumerate() {
        let [size_load, pointer, call] = triple else {
            continue;
        };
        let base = size_load.memory_base();
        if size_load.mnemonic() != Mnemonic::Mov
            || size_load.op0_register() != Register::EDX
            || size_load.op1_kind() != OpKind::Memory
            || size_load.memory_displacement64() != u64::from(TABLE_LENGTH_OFFSET_BYTES)
            || pointer.mnemonic() != Mnemonic::Mov
            || pointer.op0_register() != Register::RCX
            || pointer.op1_kind() != OpKind::Memory
            || pointer.memory_displacement64() != u64::from(TABLE_POINTER_OFFSET_BYTES)
            || pointer.memory_base() != base
            || size_load.memory_index() != Register::None
            || pointer.memory_index() != Register::None
            || !has_table_origin(instructions, position, base)
            || call.mnemonic() != Mnemonic::Call
        {
            continue;
        }
        let has_dependency_pointer = instructions.iter().any(|instruction| {
            instruction.mnemonic() == Mnemonic::Mov
                && instruction.op1_kind() == OpKind::Memory
                && instruction.memory_base() == base
                && instruction.memory_displacement64() == 0x20
        });
        let has_dependency_count = instructions.iter().any(|instruction| {
            instruction.mnemonic() == Mnemonic::Movsxd
                && instruction.memory_base() == base
                && instruction.memory_displacement64() == 0x28
        });
        if has_dependency_pointer
            && has_dependency_count
            && has_initialization_guard(instructions, base)
            && let (Some(length_load), Some(pointer_load), Some(call_rva), Some(parser)) = (
                instruction_rva(size_load),
                instruction_rva(pointer),
                instruction_rva(call),
                branch_rva(call),
            )
        {
            consumers.push(Consumer {
                function,
                length_load,
                pointer_load,
                call: call_rva,
                parser,
            });
        }
    }
    consumers
}

fn qualify_consumer_identities(
    identities: impl Iterator<Item = (u32, u32)>,
) -> Result<(), NativeProtoProblem> {
    let unique: BTreeSet<_> = identities.collect();
    match unique.len() {
        0 => Err(NativeProtoProblem::MissingConsumer),
        1 => Ok(()),
        candidate_count => Err(NativeProtoProblem::AmbiguousConsumers { candidate_count }),
    }
}

fn has_initialization_guard(instructions: &[Instruction], base: Register) -> bool {
    let mut has_read = false;
    let mut has_write = false;
    for instruction in instructions {
        if instruction.op0_kind() != OpKind::Memory
            || !matches!(instruction.memory_base(), Register::RCX)
                && instruction.memory_base() != base
            || instruction.memory_index() != Register::None
            || instruction.memory_displacement64() != 0
            || instruction.op1_kind() != OpKind::Immediate8
        {
            continue;
        }
        has_read |= instruction.mnemonic() == Mnemonic::Cmp && instruction.immediate8() == 0;
        has_write |= instruction.mnemonic() == Mnemonic::Mov && instruction.immediate8() == 1;
    }
    has_read && has_write
}

fn has_table_origin(instructions: &[Instruction], position: usize, base: Register) -> bool {
    if !matches!(
        base,
        Register::RBX
            | Register::RSI
            | Register::RDI
            | Register::R12
            | Register::R13
            | Register::R14
            | Register::R15
    ) {
        return false;
    }
    let indices: BTreeMap<u64, usize> = instructions
        .iter()
        .enumerate()
        .map(|(index, instruction)| (instruction.ip(), index))
        .collect();
    let mut pending = VecDeque::from([(0, register_mask(Register::RCX))]);
    let mut visited = BTreeSet::new();
    while let Some((index, mut aliases)) = pending.pop_front() {
        if visited.len() >= MAX_CONSUMER_STATES || !visited.insert((index, aliases)) {
            continue;
        }
        if index == position && aliases & register_mask(base) != 0 {
            return true;
        }
        let Some(instruction) = instructions.get(index) else {
            continue;
        };
        match instruction.flow_control() {
            FlowControl::Next => {
                update_aliases(instruction, &mut aliases, None);
                pending.push_back((index + 1, aliases));
            }
            FlowControl::Call | FlowControl::IndirectCall => {
                pending.push_back((index + 1, aliases & !volatile_registers()));
            }
            FlowControl::UnconditionalBranch => {
                if let Some(target) = indices.get(&instruction.near_branch_target()) {
                    pending.push_back((*target, aliases));
                }
            }
            FlowControl::ConditionalBranch => {
                if let Some(target) = indices.get(&instruction.near_branch_target()) {
                    pending.push_back((*target, aliases));
                }
                pending.push_back((index + 1, aliases));
            }
            FlowControl::IndirectBranch
            | FlowControl::Return
            | FlowControl::Interrupt
            | FlowControl::XbeginXabortXend
            | FlowControl::Exception => {}
        }
    }
    false
}

fn update_aliases(instruction: &Instruction, aliases: &mut u16, reference: Option<Rva>) {
    if instruction.op0_kind() != OpKind::Register
        || matches!(
            instruction.mnemonic(),
            Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push | Mnemonic::Nop
        )
    {
        return;
    }
    let destination = register_mask(instruction.op0_register());
    let is_pointer_move = instruction.mnemonic() == Mnemonic::Mov
        && instruction.op0_register().size() == 8
        && instruction.op1_kind() == OpKind::Register
        && instruction.op1_register().size() == 8
        && *aliases & register_mask(instruction.op1_register()) != 0;
    let is_reference = reference.is_some() && instruction_rva(instruction) == reference;
    *aliases &= !destination;
    if is_pointer_move || is_reference {
        *aliases |= destination;
    }
}

fn register_mask(register: Register) -> u16 {
    GENERAL_REGISTERS
        .iter()
        .position(|candidate| *candidate == register.full_register())
        .map_or(0, |position| 1 << position)
}

fn volatile_registers() -> u16 {
    argument_registers()
        | register_mask(Register::RAX)
        | register_mask(Register::R10)
        | register_mask(Register::R11)
}

fn argument_registers() -> u16 {
    register_mask(Register::RCX)
        | register_mask(Register::RDX)
        | register_mask(Register::R8)
        | register_mask(Register::R9)
}

fn instruction_rva(instruction: &Instruction) -> Option<Rva> {
    u32::try_from(instruction.ip()).ok().map(Rva)
}

fn branch_rva(instruction: &Instruction) -> Option<Rva> {
    if !matches!(
        instruction.op0_kind(),
        OpKind::NearBranch64 | OpKind::NearBranch32 | OpKind::NearBranch16
    ) {
        return None;
    }
    u32::try_from(instruction.near_branch_target())
        .ok()
        .map(Rva)
}

fn is_proto_name(name: &str) -> bool {
    name.len() > ".proto".len()
        && name.as_bytes()[name.len() - ".proto".len()..].eq_ignore_ascii_case(b".proto")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_/.\\-".contains(&byte))
}
