mod codebook;
mod family;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use iced_x86::{FlowControl, Instruction, Mnemonic, OpKind, Register};
use soular_definitions::{NativeFieldPathCodebook, NativeFieldPathOperation};
use soular_entities::FieldPath;

use crate::image::{LibraryImage, Rva};
use crate::image_analysis::ImageAnalysis;

use family::{Family, Role};

const OPERATION_COUNT: usize = FieldPath::OPERATION_COUNT;
const NAME_RECORD_SIZE_BYTES: u32 = 16;
const HANDLER_RECORD_SIZE_BYTES: u32 = 16;
const MAX_NAME_SIZE_BYTES: usize = 128;

#[derive(Debug, thiserror::Error)]
pub enum NativeFieldPathError {
    #[error("the field-path source family metadata is invalid")]
    InvalidFamily,
    #[error("the field-path source family metadata cannot be encoded or decoded")]
    Metadata {
        #[from]
        source: serde_json::Error,
    },
    #[error("the native field-path {role} has {candidate_count} candidates, expected one")]
    Candidates {
        role: &'static str,
        candidate_count: usize,
    },
    #[error("native field-path {role} at {function:?} has an unqualified instruction structure")]
    UnsupportedFunction { role: &'static str, function: Rva },
    #[error(
        "native field-path decoder {operation_id} at {function:?} has an unqualified instruction structure"
    )]
    UnsupportedDecoder { operation_id: u32, function: Rva },
    #[error("the native field-path weights exceed the qualified integer or code-width domain")]
    InvalidWeights,
}

struct Analysis<'image> {
    native: ImageAnalysis<'image>,
    family: Family,
    roles: BTreeMap<Role, Rva>,
}

impl<'image> Analysis<'image> {
    fn new(image: &'image LibraryImage) -> Result<Self, NativeFieldPathError> {
        Ok(Self {
            native: ImageAnalysis::new(image),
            family: Family::read()?,
            roles: BTreeMap::new(),
        })
    }

    fn instructions(&mut self, function: Rva) -> Option<Arc<[Instruction]>> {
        self.native.instructions(function)
    }

    fn role(&mut self, function: Rva) -> Result<Option<Role>, NativeFieldPathError> {
        let Some(instructions) = self.instructions(function) else {
            return Ok(None);
        };
        Ok(self
            .family
            .role(family::fingerprint(function, &instructions)?))
    }

    fn add_role(&mut self, role: Role, function: Rva) -> Result<(), NativeFieldPathError> {
        if let Some(previous) = self.roles.insert(role, function)
            && previous != function
        {
            return Err(NativeFieldPathError::Candidates {
                role: role.name(),
                candidate_count: 2,
            });
        }
        Ok(())
    }

    fn table_role(
        &mut self,
        table: Rva,
        expected: Role,
    ) -> Result<Option<Rva>, NativeFieldPathError> {
        let mut matches = Vec::new();
        for function in self.native.code.functions_referencing(table) {
            if self.role(function)? == Some(expected) {
                matches.push(function);
            }
        }
        match matches.as_slice() {
            [] => Ok(None),
            [function] => Ok(Some(*function)),
            _ => Err(NativeFieldPathError::Candidates {
                role: expected.name(),
                candidate_count: matches.len(),
            }),
        }
    }

    fn names(&mut self) -> Result<(Rva, Vec<String>), NativeFieldPathError> {
        let mut matches = Vec::new();
        let pointers = self.native.image.relocated_pointers().to_vec();
        for pointer in pointers {
            if self
                .native
                .image
                .c_string(pointer.target, MAX_NAME_SIZE_BYTES)
                != Some("PlusOne")
            {
                continue;
            }
            let Some(names) = name_table(self.native.image, pointer.slot) else {
                continue;
            };
            if let Some(function) = self.table_role(pointer.slot, Role::Names)? {
                matches.push((pointer.slot, names, function));
            }
        }
        if matches.len() != 1 {
            return Err(NativeFieldPathError::Candidates {
                role: "name table",
                candidate_count: matches.len(),
            });
        }
        let (table, names, function) = matches.remove(0);
        self.add_role(Role::Names, function)?;
        Ok((table, names))
    }

    fn weights(&mut self) -> Result<(Rva, [i32; OPERATION_COUNT]), NativeFieldPathError> {
        let functions: BTreeSet<_> = self
            .native
            .image
            .runtime_functions()
            .iter()
            .map(|function| function.function_start)
            .collect();
        let mut matches = Vec::new();
        for function in functions {
            let Some(instructions) = self.native.code.instructions(self.native.image, function)
            else {
                continue;
            };
            let Some(weights) = weight_stores(&instructions) else {
                continue;
            };
            if self
                .family
                .role(family::fingerprint(function, &instructions)?)
                != Some(Role::Weights)
            {
                return Err(NativeFieldPathError::UnsupportedFunction {
                    role: "weight initializer",
                    function,
                });
            }
            matches.push((function, weights));
        }
        if matches.len() != 1 {
            return Err(NativeFieldPathError::Candidates {
                role: "weight initializer",
                candidate_count: matches.len(),
            });
        }
        let (function, weights) = matches.remove(0);
        self.add_role(Role::Weights, function)?;
        Ok((function, weights))
    }

    fn handlers(&mut self) -> Result<(Rva, Vec<(Rva, Rva)>), NativeFieldPathError> {
        let pointers = self.native.image.relocated_pointers().to_vec();
        let mut matches = Vec::new();
        for pointer in pointers {
            if !self.native.image.is_executable(pointer.target) {
                continue;
            }
            let Some(handlers) = handler_table(self.native.image, pointer.slot) else {
                continue;
            };
            let Some(writer) = self.table_role(pointer.slot, Role::Writer)? else {
                continue;
            };
            let Some(reader_slot) = offset(pointer.slot, 8) else {
                continue;
            };
            let Some(reader) = self.table_role(reader_slot, Role::Reader)? else {
                continue;
            };
            matches.push((pointer.slot, handlers, reader, writer));
        }
        if matches.len() != 1 {
            return Err(NativeFieldPathError::Candidates {
                role: "handler table",
                candidate_count: matches.len(),
            });
        }
        let (table, handlers, reader, writer) = matches.remove(0);
        self.add_role(Role::Reader, reader)?;
        self.add_role(Role::Writer, writer)?;
        Ok((table, handlers))
    }

    fn complete_roles(&mut self) -> Result<(), NativeFieldPathError> {
        let mut pending: VecDeque<_> = self.roles.values().copied().collect();
        let mut visited = BTreeSet::new();
        while let Some(function) = pending.pop_front() {
            if !visited.insert(function) {
                continue;
            }
            for callee in self.native.code.callees(function) {
                if let Some(role) = self.role(callee)? {
                    self.add_role(role, callee)?;
                    pending.push_back(callee);
                }
            }
        }
        for role in Role::ALL {
            if !self.roles.contains_key(&role) {
                return Err(NativeFieldPathError::Candidates {
                    role: role.name(),
                    candidate_count: 0,
                });
            }
        }
        Ok(())
    }

    fn validate_decoder(
        &mut self,
        index: usize,
        function: Rva,
    ) -> Result<(), NativeFieldPathError> {
        let operation_id =
            u32::try_from(index).map_err(|_| NativeFieldPathError::InvalidWeights)?;
        let invalid = || NativeFieldPathError::UnsupportedDecoder {
            operation_id,
            function,
        };
        let instructions = self.instructions(function).ok_or_else(invalid)?;
        if family::fingerprint(function, &instructions)? != self.family.decoders[index] {
            return Err(invalid());
        }
        let positions: BTreeSet<_> = instructions.iter().map(Instruction::ip).collect();
        let mut callees = Vec::new();
        for instruction in instructions.iter() {
            if !matches!(
                instruction.flow_control(),
                FlowControl::Call
                    | FlowControl::ConditionalBranch
                    | FlowControl::UnconditionalBranch
            ) || !matches!(
                instruction.op0_kind(),
                OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
            ) || positions.contains(&instruction.near_branch_target())
            {
                continue;
            }
            let target =
                Rva(u32::try_from(instruction.near_branch_target()).map_err(|_| invalid())?);
            let role = self.role(target)?.ok_or_else(invalid)?;
            if !matches!(role, Role::Ubitvar | Role::Uvarint32 | Role::ReadError) {
                return Err(invalid());
            }
            self.add_role(role, target)?;
            callees.push(role);
        }
        if callees != self.family.decoder_callees[index] {
            return Err(invalid());
        }
        Ok(())
    }
}

pub fn qualify_field_path_codebook(
    image: &LibraryImage,
) -> Result<NativeFieldPathCodebook, NativeFieldPathError> {
    let mut analysis = Analysis::new(image)?;
    let (name_table, names) = analysis.names()?;
    let (weight_initializer, weights) = analysis.weights()?;
    let (handler_table, handlers) = analysis.handlers()?;
    let codes = codebook::build(&weights)?;
    let mut operations = Vec::with_capacity(OPERATION_COUNT);
    for (index, ((name, raw_weight), (encoder, decoder))) in
        names.into_iter().zip(weights).zip(handlers).enumerate()
    {
        let id = u32::try_from(index).map_err(|_| NativeFieldPathError::InvalidWeights)?;
        analysis.validate_decoder(index, decoder)?;
        operations.push(NativeFieldPathOperation {
            id,
            name,
            raw_weight,
            code_bits: codes[index].0,
            code_size_bits: codes[index].1,
            encoder_rva: encoder.0,
            decoder_rva: decoder.0,
        });
    }
    analysis.complete_roles()?;
    Ok(NativeFieldPathCodebook {
        source_sha256: image.source_sha256(),
        family_sha256: Family::sha256(),
        family_source_sha256: analysis.family.source_sha256(),
        name_table_rva: name_table.0,
        handler_table_rva: handler_table.0,
        weight_initializer_rva: weight_initializer.0,
        max_depth: analysis.family.max_depth,
        functions: analysis
            .roles
            .into_iter()
            .map(|(role, function)| (role, function.0))
            .collect(),
        operations,
    })
}

fn name_table(image: &LibraryImage, start: Rva) -> Option<Vec<String>> {
    let mut names = Vec::with_capacity(OPERATION_COUNT);
    for index in 0..u32::try_from(OPERATION_COUNT).ok()? {
        let slot = offset(start, index * NAME_RECORD_SIZE_BYTES)?;
        let target = image.pointer_in_slot(slot)?;
        let id = u32::from_le_bytes(
            image
                .file_backed_bytes(offset(slot, 8)?, 4)?
                .try_into()
                .ok()?,
        );
        if id != index {
            return None;
        }
        names.push(image.c_string(target, MAX_NAME_SIZE_BYTES)?.to_owned());
    }
    let sentinel = offset(
        start,
        u32::try_from(OPERATION_COUNT).ok()? * NAME_RECORD_SIZE_BYTES,
    )?;
    let bytes = image.file_backed_bytes(sentinel, 12)?;
    if bytes[..8] != [0; 8]
        || u32::from_le_bytes(bytes[8..12].try_into().ok()?)
            != u32::try_from(OPERATION_COUNT).ok()?
    {
        return None;
    }
    Some(names)
}

fn handler_table(image: &LibraryImage, start: Rva) -> Option<Vec<(Rva, Rva)>> {
    (0..u32::try_from(OPERATION_COUNT).ok()?)
        .map(|index| {
            let slot = offset(start, index * HANDLER_RECORD_SIZE_BYTES)?;
            let encoder = image.pointer_in_slot(slot)?;
            let decoder = image.pointer_in_slot(offset(slot, 8)?)?;
            (image.is_executable(encoder) && image.is_executable(decoder))
                .then_some((encoder, decoder))
        })
        .collect()
}

fn weight_stores(instructions: &[Instruction]) -> Option<[i32; OPERATION_COUNT]> {
    let mut weights = BTreeMap::new();
    let mut zero_registers = BTreeSet::new();
    for (index, instruction) in instructions.iter().enumerate() {
        if instruction.mnemonic() == Mnemonic::Xor
            && instruction.op0_kind() == OpKind::Register
            && instruction.op0_register() == instruction.op1_register()
        {
            zero_registers.insert(instruction.op0_register());
        } else if instruction.op0_kind() == OpKind::Register {
            zero_registers.remove(&instruction.op0_register());
        }
        if instruction.mnemonic() != Mnemonic::Mov
            || instruction.op0_kind() != OpKind::Memory
            || instruction.memory_base() != Register::RAX
            || instruction.memory_index() != Register::None
        {
            continue;
        }
        let previous = index
            .checked_sub(1)
            .and_then(|index| instructions.get(index))?;
        if previous.mnemonic() != Mnemonic::Mov
            || previous.op0_register() != Register::RAX
            || previous.op1_kind() != OpKind::Memory
            || previous.memory_base() != Register::RDI
            || previous.memory_displacement64() != 16
        {
            continue;
        }
        let displacement = usize::try_from(instruction.memory_displacement64()).ok()?;
        if displacement >= OPERATION_COUNT * 4 || displacement % 4 != 0 {
            return None;
        }
        let value = if instruction.op1_kind() == OpKind::Immediate32 {
            instruction.immediate32().cast_signed()
        } else if instruction.op1_kind() == OpKind::Register
            && zero_registers.contains(&instruction.op1_register())
        {
            0
        } else {
            return None;
        };
        if weights.insert(displacement / 4, value).is_some() {
            return None;
        }
    }
    if weights.len() != OPERATION_COUNT {
        return None;
    }
    let mut result = [0; OPERATION_COUNT];
    for (index, value) in weights {
        result[index] = value;
    }
    Some(result)
}

fn offset(start: Rva, size_bytes: u32) -> Option<Rva> {
    start.0.checked_add(size_bytes).map(Rva)
}
