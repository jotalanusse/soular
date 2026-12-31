use std::collections::BTreeSet;

use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};

use crate::image::{LibraryImage, Rva};

const X86_64_BITNESS: u32 = 64;
const MAX_LEAF_FUNCTION_SIZE_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReferenceKind {
    Address,
    Read,
    Write,
    Call,
    TailCall,
    IndirectCall,
    IndirectJump,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reference {
    pub(crate) target: Rva,
    pub(crate) kind: ReferenceKind,
    pub(crate) function: Rva,
}

#[derive(Debug, Clone)]
pub(crate) struct CodeIndex {
    functions: Vec<FunctionPart>,
    references_by_target: Vec<Reference>,
    references_by_function: Vec<Reference>,
}

impl CodeIndex {
    pub(crate) fn build(image: &LibraryImage) -> Self {
        let mut functions: Vec<FunctionPart> = image
            .runtime_functions()
            .iter()
            .map(|entry| FunctionPart {
                start: entry.start,
                end: entry.end,
                function: entry.function_start,
            })
            .collect();
        functions.sort_by_key(|part| part.start);
        let mut references = Vec::new();
        for part in &functions {
            decode_part(image, *part, &mut references);
        }
        let mut pending: BTreeSet<Rva> = image
            .relocated_pointers()
            .iter()
            .map(|pointer| pointer.target)
            .filter(|target| image.is_executable(*target))
            .chain(function_targets(&references).filter(|target| image.is_executable(*target)))
            .collect();
        loop {
            let starts: Vec<Rva> = std::mem::take(&mut pending)
                .into_iter()
                .filter(|start| part_containing(&functions, *start).is_none())
                .collect();
            let external_targets: BTreeSet<_> = functions
                .iter()
                .map(|part| u64::from(part.function.0))
                .collect();
            let leaves: Vec<FunctionPart> = starts
                .iter()
                .enumerate()
                .filter_map(|(index, start)| {
                    leaf_function(
                        image,
                        &functions,
                        *start,
                        starts.get(index + 1).copied(),
                        &external_targets,
                    )
                })
                .flatten()
                .collect();
            if leaves.is_empty() {
                break;
            }
            let first_new_reference = references.len();
            for leaf in &leaves {
                decode_part(image, *leaf, &mut references);
            }
            functions.extend(leaves);
            functions.sort_by_key(|part| part.start);
            pending = starts
                .into_iter()
                .filter(|start| part_containing(&functions, *start).is_none())
                .chain(
                    function_targets(&references[first_new_reference..])
                        .filter(|target| image.is_executable(*target)),
                )
                .collect();
        }
        let mut references_by_target = references.clone();
        references_by_target.sort_by_key(|reference| reference.target);
        let mut references_by_function = references;
        references_by_function.sort_by_key(|reference| reference.function);
        Self {
            functions,
            references_by_target,
            references_by_function,
        }
    }

    pub(crate) fn references_to(&self, target: Rva) -> &[Reference] {
        range_of(&self.references_by_target, target, |reference| {
            reference.target
        })
    }

    pub(crate) fn references_from(&self, function: Rva) -> &[Reference] {
        range_of(&self.references_by_function, function, |reference| {
            reference.function
        })
    }

    pub(crate) fn functions_referencing(&self, target: Rva) -> BTreeSet<Rva> {
        self.references_to(target)
            .iter()
            .map(|reference| reference.function)
            .collect()
    }

    pub(crate) fn callers(&self, function: Rva) -> BTreeSet<Rva> {
        self.references_to(function)
            .iter()
            .filter(|reference| reference.kind == ReferenceKind::Call)
            .map(|reference| reference.function)
            .collect()
    }

    pub(crate) fn callees(&self, function: Rva) -> BTreeSet<Rva> {
        self.references_from(function)
            .iter()
            .filter(|reference| {
                matches!(
                    reference.kind,
                    ReferenceKind::Call | ReferenceKind::TailCall
                )
            })
            .filter_map(|reference| self.function_containing(reference.target))
            .collect()
    }

    pub(crate) fn function_containing(&self, position: Rva) -> Option<Rva> {
        part_containing(&self.functions, position).map(|part| part.function)
    }

    pub(crate) fn instructions(
        &self,
        image: &LibraryImage,
        function: Rva,
    ) -> Option<Vec<Instruction>> {
        let mut instructions = Vec::new();
        for part in self
            .functions
            .iter()
            .filter(|part| part.function == function)
        {
            let size_bytes = usize::try_from(part.end.0.checked_sub(part.start.0)?).ok()?;
            let bytes = image.file_backed_bytes(part.start, size_bytes)?;
            let mut decoder = Decoder::with_ip(
                X86_64_BITNESS,
                bytes,
                u64::from(part.start.0),
                DecoderOptions::NONE,
            );
            while decoder.can_decode() {
                let instruction = decoder.decode();
                if instruction.is_invalid() {
                    return None;
                }
                instructions.push(instruction);
            }
        }
        (!instructions.is_empty()).then_some(instructions)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FunctionPart {
    start: Rva,
    end: Rva,
    function: Rva,
}

pub(crate) fn is_member_address_getter(image: &LibraryImage, function: Rva) -> bool {
    image
        .bytes()
        .get(function.0 as usize..)
        .is_some_and(returns_member_address)
}

fn returns_member_address(code: &[u8]) -> bool {
    let mut decoder = Decoder::new(X86_64_BITNESS, code, DecoderOptions::NONE);
    let address = decoder.decode();
    let return_instruction = decoder.decode();
    address.mnemonic() == Mnemonic::Lea
        && address.op0_register() == Register::RAX
        && address.memory_base() == Register::RCX
        && address.memory_index() == Register::None
        && return_instruction.mnemonic() == Mnemonic::Ret
}

fn decode_part(image: &LibraryImage, part: FunctionPart, references: &mut Vec<Reference>) {
    let Some(code) = image
        .bytes()
        .get(part.start.0 as usize..part.end.0 as usize)
    else {
        return;
    };
    let mut decoder = Decoder::with_ip(
        X86_64_BITNESS,
        code,
        u64::from(part.start.0),
        DecoderOptions::NONE,
    );
    let mut instruction = Instruction::default();
    while decoder.can_decode() {
        decoder.decode_out(&mut instruction);
        if instruction.is_invalid() {
            continue;
        }
        references.extend(
            instruction_references(&instruction, part).map(|(target, kind)| Reference {
                target,
                kind,
                function: part.function,
            }),
        );
    }
}

fn instruction_references(
    instruction: &Instruction,
    part: FunctionPart,
) -> impl Iterator<Item = (Rva, ReferenceKind)> {
    let memory = instruction
        .is_ip_rel_memory_operand()
        .then(|| rva_of(instruction.ip_rel_memory_address()))
        .flatten()
        .map(|target| (target, memory_reference_kind(instruction)));
    let branch = branch_reference(instruction, part);
    memory.into_iter().chain(branch)
}

fn memory_reference_kind(instruction: &Instruction) -> ReferenceKind {
    match instruction.flow_control() {
        FlowControl::IndirectCall => return ReferenceKind::IndirectCall,
        FlowControl::IndirectBranch => return ReferenceKind::IndirectJump,
        FlowControl::Next
        | FlowControl::UnconditionalBranch
        | FlowControl::ConditionalBranch
        | FlowControl::Return
        | FlowControl::Call
        | FlowControl::Interrupt
        | FlowControl::XbeginXabortXend
        | FlowControl::Exception => {}
    }
    let mnemonic = instruction.mnemonic();
    if mnemonic == Mnemonic::Lea {
        ReferenceKind::Address
    } else if mnemonic != Mnemonic::Mov {
        ReferenceKind::Other
    } else if instruction.op0_kind() == OpKind::Memory {
        ReferenceKind::Write
    } else {
        ReferenceKind::Read
    }
}

fn branch_reference(instruction: &Instruction, part: FunctionPart) -> Option<(Rva, ReferenceKind)> {
    if instruction.op0_kind() != OpKind::NearBranch64 {
        return None;
    }
    let target = rva_of(instruction.near_branch_target())?;
    match instruction.flow_control() {
        FlowControl::Call => Some((target, ReferenceKind::Call)),
        FlowControl::UnconditionalBranch if !(part.start..part.end).contains(&target) => {
            Some((target, ReferenceKind::TailCall))
        }
        FlowControl::Next
        | FlowControl::UnconditionalBranch
        | FlowControl::IndirectBranch
        | FlowControl::ConditionalBranch
        | FlowControl::Return
        | FlowControl::IndirectCall
        | FlowControl::Interrupt
        | FlowControl::XbeginXabortXend
        | FlowControl::Exception => None,
    }
}

fn function_targets(references: &[Reference]) -> impl Iterator<Item = Rva> + '_ {
    references
        .iter()
        .filter(|reference| {
            matches!(
                reference.kind,
                ReferenceKind::Address | ReferenceKind::Call | ReferenceKind::TailCall
            )
        })
        .map(|reference| reference.target)
}

fn leaf_function(
    image: &LibraryImage,
    functions: &[FunctionPart],
    start: Rva,
    next_leaf_start: Option<Rva>,
    external_targets: &BTreeSet<u64>,
) -> Option<Vec<FunctionPart>> {
    let section_end = image
        .executable_ranges()
        .find(|range| range.contains(&(start.0 as usize)))?
        .end;
    let next_start = functions
        .get(functions.partition_point(|part| part.start <= start))
        .map_or(section_end, |part| part.start.0 as usize);
    let end = section_end
        .min(next_start)
        .min(next_leaf_start.map_or(usize::MAX, |next| next.0 as usize))
        .min(start.0 as usize + MAX_LEAF_FUNCTION_SIZE_BYTES);
    let bytes = image.bytes().get(start.0 as usize..end)?;
    let instructions = leaf_instructions(bytes, start, external_targets)?;
    let mut parts: Vec<FunctionPart> = Vec::new();
    for instruction in instructions {
        let instruction_start = rva_of(instruction.ip())?;
        image.file_backed_bytes(instruction_start, instruction.len())?;
        let instruction_end = rva_of(instruction.next_ip())?;
        if let Some(previous) = parts.last_mut()
            && previous.end == instruction_start
        {
            previous.end = instruction_end;
        } else {
            parts.push(FunctionPart {
                start: instruction_start,
                end: instruction_end,
                function: start,
            });
        }
    }
    Some(parts)
}

fn leaf_instructions(
    bytes: &[u8],
    start: Rva,
    external_targets: &BTreeSet<u64>,
) -> Option<Vec<Instruction>> {
    let end = u64::from(start.0).checked_add(u64::try_from(bytes.len()).ok()?)?;
    let mut pending = BTreeSet::from([u64::from(start.0)]);
    let mut found = std::collections::BTreeMap::<u64, Instruction>::new();
    while let Some(mut position) = pending.pop_first() {
        loop {
            if found.contains_key(&position) {
                break;
            }
            if found
                .range(..position)
                .next_back()
                .is_some_and(|(_, previous)| previous.next_ip() > position)
            {
                return None;
            }
            let offset = usize::try_from(position.checked_sub(u64::from(start.0))?).ok()?;
            let mut decoder = Decoder::with_ip(
                X86_64_BITNESS,
                bytes.get(offset..)?,
                position,
                DecoderOptions::NONE,
            );
            let instruction = decoder.decode();
            if instruction.is_invalid() || instruction.next_ip() > end {
                return None;
            }
            if found
                .range(position..instruction.next_ip())
                .next()
                .is_some()
            {
                return None;
            }
            found.insert(position, instruction);
            let target = instruction.near_branch_target();
            if instruction.flow_control() == FlowControl::ConditionalBranch
                && (target < u64::from(start.0) || target >= end)
                && !external_targets.contains(&target)
            {
                return None;
            }
            if matches!(
                instruction.flow_control(),
                FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
            ) && target >= u64::from(start.0)
                && target < end
            {
                pending.insert(target);
            }
            match instruction.flow_control() {
                FlowControl::Return
                | FlowControl::UnconditionalBranch
                | FlowControl::IndirectBranch
                | FlowControl::Interrupt
                | FlowControl::Exception => break,
                FlowControl::Next
                | FlowControl::ConditionalBranch
                | FlowControl::Call
                | FlowControl::IndirectCall => {
                    position = instruction.next_ip();
                    if position >= end {
                        return None;
                    }
                }
                FlowControl::XbeginXabortXend => return None,
            }
        }
    }
    (!found.is_empty()).then(|| found.into_values().collect())
}

fn part_containing(functions: &[FunctionPart], position: Rva) -> Option<FunctionPart> {
    let index = functions.partition_point(|part| part.start <= position);
    let part = *functions.get(index.checked_sub(1)?)?;
    (position < part.end).then_some(part)
}

fn range_of(
    references: &[Reference],
    key: Rva,
    key_of: impl Fn(&Reference) -> Rva,
) -> &[Reference] {
    let start = references.partition_point(|reference| key_of(reference) < key);
    let end = references.partition_point(|reference| key_of(reference) <= key);
    &references[start..end]
}

fn rva_of(address: u64) -> Option<Rva> {
    u32::try_from(address).ok().map(Rva)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PART: FunctionPart = FunctionPart {
        start: Rva(0x1000),
        end: Rva(0x1100),
        function: Rva(0x1000),
    };

    fn references_of(bytes: &[u8]) -> Vec<(Rva, ReferenceKind)> {
        let mut decoder = Decoder::with_ip(X86_64_BITNESS, bytes, 0x1000, DecoderOptions::NONE);
        let instruction = decoder.decode();
        instruction_references(&instruction, PART).collect()
    }

    #[test]
    fn function_discovery_includes_code_addresses_and_tail_calls_but_not_data_accesses() {
        let references: Vec<_> = [
            ReferenceKind::Address,
            ReferenceKind::Call,
            ReferenceKind::TailCall,
            ReferenceKind::Read,
            ReferenceKind::Write,
            ReferenceKind::IndirectCall,
        ]
        .into_iter()
        .map(|kind| Reference {
            target: Rva(0x2000),
            function: Rva(0x1000),
            kind,
        })
        .collect();
        assert_eq!(function_targets(&references).count(), 3);
    }

    #[test]
    fn a_rip_relative_lea_is_an_address_of_its_absolute_target() {
        assert_eq!(
            references_of(&[0x48, 0x8d, 0x05, 0x10, 0x00, 0x00, 0x00]),
            vec![(Rva(0x1017), ReferenceKind::Address)]
        );
    }

    #[test]
    fn rip_relative_moves_are_reads_or_writes_by_operand_side() {
        assert_eq!(
            references_of(&[0x48, 0x8b, 0x35, 0x00, 0x01, 0x00, 0x00]),
            vec![(Rva(0x1107), ReferenceKind::Read)]
        );
        assert_eq!(
            references_of(&[0x48, 0x89, 0x0d, 0x00, 0x01, 0x00, 0x00]),
            vec![(Rva(0x1107), ReferenceKind::Write)]
        );
    }

    #[test]
    fn a_call_through_a_rip_relative_slot_is_an_indirect_call() {
        assert_eq!(
            references_of(&[0xff, 0x15, 0x00, 0x02, 0x00, 0x00]),
            vec![(Rva(0x1206), ReferenceKind::IndirectCall)]
        );
    }

    #[test]
    fn a_jump_counts_only_when_it_leaves_its_function() {
        assert_eq!(
            references_of(&[0xe9, 0x10, 0x00, 0x00, 0x00]),
            Vec::<(Rva, ReferenceKind)>::new()
        );
        assert_eq!(
            references_of(&[0xe9, 0x00, 0x10, 0x00, 0x00]),
            vec![(Rva(0x2005), ReferenceKind::TailCall)]
        );
        assert_eq!(
            references_of(&[0xe8, 0x00, 0x10, 0x00, 0x00]),
            vec![(Rva(0x2005), ReferenceKind::Call)]
        );
    }

    #[test]
    fn only_lea_of_a_member_then_ret_is_a_member_address_getter() {
        assert!(returns_member_address(&[
            0x48, 0x8d, 0x81, 0xb8, 0x05, 0x00, 0x00, 0xc3
        ]));
        assert!(!returns_member_address(&[
            0x48, 0x8d, 0x05, 0xb8, 0x05, 0x00, 0x00, 0xc3
        ]));
        assert!(!returns_member_address(&[
            0x48, 0x8b, 0x81, 0xb8, 0x05, 0x00, 0x00, 0xc3
        ]));
        assert!(!returns_member_address(&[
            0x48, 0x8d, 0x81, 0xb8, 0x05, 0x00, 0x00, 0x90, 0xc3
        ]));
    }

    #[test]
    fn a_function_part_is_found_by_any_position_inside_it() {
        let functions = [
            PART,
            FunctionPart {
                start: Rva(0x1200),
                end: Rva(0x1210),
                function: Rva(0x1000),
            },
        ];
        assert_eq!(
            part_containing(&functions, Rva(0x1205)).map(|part| part.function),
            Some(Rva(0x1000))
        );
        assert_eq!(part_containing(&functions, Rva(0x1150)), None);
        assert_eq!(part_containing(&functions, Rva(0x0fff)), None);
    }

    #[test]
    fn a_leaf_includes_conditional_blocks_after_an_earlier_return() {
        let instructions = leaf_instructions(
            &[
                0x85, 0xc0, 0x74, 0x06, 0xb8, 1, 0, 0, 0, 0xc3, 0xb8, 2, 0, 0, 0, 0xc3, 0xcc, 0xcc,
            ],
            Rva(0x1000),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            instructions.iter().map(Instruction::ip).collect::<Vec<_>>(),
            [0x1000, 0x1002, 0x1004, 0x1009, 0x100a, 0x100f]
        );
    }

    #[test]
    fn a_leaf_skips_unreachable_bytes_instead_of_using_them_as_a_boundary() {
        let instructions = leaf_instructions(
            &[0xeb, 4, 0xff, 0xff, 0xff, 0xff, 0x31, 0xc0, 0xc3, 0x90],
            Rva(0x1000),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            instructions.iter().map(Instruction::ip).collect::<Vec<_>>(),
            [0x1000, 0x1006, 0x1008]
        );
    }

    #[test]
    fn overlapping_branch_targets_and_unterminated_leaves_are_rejected() {
        for bytes in [
            &[0x74, 1, 0xb8, 0, 0, 0, 0, 0xc3][..],
            &[0xb8, 1, 0][..],
            &[0x90][..],
        ] {
            assert!(leaf_instructions(bytes, Rva(0x1000), &BTreeSet::new()).is_none());
        }
    }

    #[test]
    fn a_conditional_edge_outside_the_leaf_requires_a_bounded_function_target() {
        let bytes = [0x74, 0x7e, 0xc3];
        assert!(leaf_instructions(&bytes, Rva(0x1000), &BTreeSet::new()).is_none());
        let instructions =
            leaf_instructions(&bytes, Rva(0x1000), &BTreeSet::from([0x1080])).unwrap();
        assert_eq!(
            instructions.iter().map(Instruction::ip).collect::<Vec<_>>(),
            [0x1000, 0x1002]
        );
    }
}
