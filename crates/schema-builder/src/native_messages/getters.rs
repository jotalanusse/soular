use std::collections::BTreeSet;

use iced_x86::{FlowControl, Instruction, Mnemonic, OpKind, Register};
use soular_definitions::{NativeMessageIdGetter, NativeMessageRegistration};

use crate::image::Rva;
use crate::image_analysis::ImageAnalysis;

const MAX_JUMP_DEPTH: usize = 8;
const REGISTRATION_INTERFACE_OFFSET_BYTES: u64 = 160;

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "The bounded getter grammar rejects every other x86 instruction."
)]
pub(super) fn constant(analysis: &mut ImageAnalysis<'_>, entry: Rva) -> Option<(u32, Vec<u32>)> {
    let mut current = entry;
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    for _ in 0..MAX_JUMP_DEPTH {
        if !visited.insert(current) {
            return None;
        }
        chain.push(current.0);
        let instructions = analysis.instructions(current)?;
        let mut value = None;
        let mut jump = None;
        for (index, instruction) in instructions.iter().enumerate() {
            match instruction.mnemonic() {
                Mnemonic::Nop | Mnemonic::Endbr64 => {}
                Mnemonic::Mov
                    if instruction.op0_register() == Register::EAX
                        && instruction.op1_kind() == OpKind::Immediate32 =>
                {
                    value = Some(instruction.immediate32());
                }
                Mnemonic::Xor
                    if instruction.op0_register() == Register::EAX
                        && instruction.op1_register() == Register::EAX =>
                {
                    value = Some(0);
                }
                Mnemonic::Ret if index + 1 == instructions.len() => return Some((value?, chain)),
                Mnemonic::Jmp
                    if index + 1 == instructions.len()
                        && instruction.op0_kind() == OpKind::NearBranch64 =>
                {
                    jump = Some(Rva(u32::try_from(instruction.near_branch_target()).ok()?));
                }
                _ => return None,
            }
        }
        current = jump?;
    }
    None
}

pub(super) fn id_getter(
    analysis: &mut ImageAnalysis<'_>,
    function: Rva,
) -> Option<NativeMessageIdGetter> {
    let (value, jump_chain_rvas) = constant(analysis, function)?;
    Some(NativeMessageIdGetter {
        vtable_slot: 5,
        function_rva: function.0,
        jump_chain_rvas,
        value,
    })
}

pub(super) fn registrations(
    function: Rva,
    instructions: &[Instruction],
) -> Vec<NativeMessageRegistration> {
    let branch_targets: BTreeSet<_> = instructions
        .iter()
        .filter(|instruction| {
            matches!(
                instruction.flow_control(),
                FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
            )
        })
        .map(Instruction::near_branch_target)
        .collect();
    let mut id = None;
    let mut factory = None;
    let mut rows = Vec::new();
    for instruction in instructions {
        if branch_targets.contains(&instruction.ip()) {
            id = None;
            factory = None;
        }
        if instruction.mnemonic() == Mnemonic::Call
            && instruction.op0_kind() == OpKind::Memory
            && instruction.memory_displacement64() == REGISTRATION_INTERFACE_OFFSET_BYTES
            && instruction.memory_index() == Register::None
            && let (Some(message_id), Some(factory_rva), Ok(call_rva)) =
                (id, factory, u32::try_from(instruction.ip()))
        {
            rows.push(NativeMessageRegistration {
                function_rva: function.0,
                call_rva,
                interface_vtable_offset_bytes: 160,
                message_id,
                factory_rva,
            });
        }
        if instruction.flow_control() != FlowControl::Next {
            id = None;
            factory = None;
        }
        match (
            instruction.mnemonic(),
            instruction.op0_register(),
            instruction.op1_kind(),
        ) {
            (Mnemonic::Mov, Register::EDX, OpKind::Immediate32) => {
                id = Some(instruction.immediate32());
            }
            (Mnemonic::Xor, Register::EDX, _) if instruction.op1_register() == Register::EDX => {
                id = Some(0);
            }
            (Mnemonic::Lea, Register::R8, OpKind::Memory)
                if instruction.is_ip_rel_memory_operand() =>
            {
                factory = u32::try_from(instruction.ip_rel_memory_address()).ok();
            }
            (_, Register::EDX | Register::RDX, _) => id = None,
            (_, Register::R8 | Register::R8D, _) => factory = None,
            _ => {}
        }
    }
    rows
}

pub(super) fn address(analysis: &mut ImageAnalysis<'_>, function: Rva) -> Option<Rva> {
    let instructions = analysis.instructions(function)?;
    let [load, return_instruction] = instructions.as_ref() else {
        return None;
    };
    if load.mnemonic() != Mnemonic::Lea
        || load.op0_register() != Register::RAX
        || !load.is_ip_rel_memory_operand()
        || return_instruction.mnemonic() != Mnemonic::Ret
    {
        return None;
    }
    Some(Rva(u32::try_from(load.ip_rel_memory_address()).ok()?))
}
