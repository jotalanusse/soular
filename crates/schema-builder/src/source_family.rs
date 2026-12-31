#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use iced_x86::{FlowControl, Instruction, Mnemonic, OpKind, Register, RoundingControl};
use serde_json::{Value, json};
use soular_ids::Sha256;

use crate::image::Rva;

pub(crate) fn fingerprint(
    function: Rva,
    instructions: &[Instruction],
) -> Result<Sha256, serde_json::Error> {
    let positions: BTreeMap<_, _> = instructions
        .iter()
        .enumerate()
        .map(|(index, instruction)| (instruction.ip(), index))
        .collect();
    let rows: Vec<_> = instructions
        .iter()
        .map(|instruction| {
            let mut row = BTreeMap::<&str, Value>::from([
                ("code", json!(format!("{:?}", instruction.code()))),
                ("mnemonic", json!(format!("{:?}", instruction.mnemonic()))),
                ("op0", json!(format!("{:?}", instruction.op0_register()))),
                ("op1", json!(format!("{:?}", instruction.op1_register()))),
                ("op0_kind", json!(format!("{:?}", instruction.op0_kind()))),
                ("op1_kind", json!(format!("{:?}", instruction.op1_kind()))),
            ]);
            if (0..instruction.op_count()).any(|operand| memory(instruction.op_kind(operand))) {
                row.extend([
                    (
                        "memory_base",
                        json!(format!("{:?}", instruction.memory_base())),
                    ),
                    (
                        "memory_index",
                        json!(format!("{:?}", instruction.memory_index())),
                    ),
                    (
                        "memory_index_scale",
                        json!(instruction.memory_index_scale()),
                    ),
                    ("ip_relative", json!(instruction.is_ip_rel_memory_operand())),
                    (
                        "memory_displacement",
                        if instruction.is_ip_rel_memory_operand() {
                            json!("iprelative")
                        } else {
                            json!(instruction.memory_displacement64())
                        },
                    ),
                ]);
            }
            if instruction.op_count() > 2 {
                let operands = additional_operands(instruction);
                row.insert("additional_operands", json!(operands));
            }
            if instruction.segment_prefix() != Register::None
                && !matches!(instruction.mnemonic(), Mnemonic::Lea | Mnemonic::Nop)
                && (0..instruction.op_count()).any(|operand| memory(instruction.op_kind(operand)))
            {
                row.insert(
                    "segment_prefix",
                    json!(format!("{:?}", instruction.segment_prefix())),
                );
            }
            let modifiers = semantic_modifiers(instruction);
            if !modifiers.is_empty() {
                row.insert("modifiers", json!(modifiers));
            }
            if immediate(instruction.op0_kind()) || immediate(instruction.op1_kind()) {
                let value = if instruction.op0_kind() == OpKind::Immediate64
                    || instruction.op1_kind() == OpKind::Immediate64
                {
                    instruction.immediate64()
                } else {
                    u64::from(instruction.immediate32())
                };
                row.insert("immediate", json!(value));
            }
            if instruction.mnemonic() == Mnemonic::Call {
                row.insert(
                    "target",
                    if instruction.near_branch_target() == u64::from(function.0) {
                        json!("self")
                    } else {
                        positions
                            .get(&instruction.near_branch_target())
                            .map_or_else(|| json!("external"), |index| json!(index))
                    },
                );
            } else if matches!(
                instruction.flow_control(),
                FlowControl::ConditionalBranch
                    | FlowControl::UnconditionalBranch
                    | FlowControl::IndirectBranch
            ) {
                row.insert(
                    "target",
                    positions
                        .get(&instruction.near_branch_target())
                        .map_or_else(|| json!("external"), |index| json!(index)),
                );
            }
            row
        })
        .collect();
    Ok(Sha256::from_content(&serde_json::to_vec(&rows)?))
}

fn additional_operands(instruction: &Instruction) -> Vec<BTreeMap<&'static str, Value>> {
    (2..instruction.op_count())
        .map(|operand| {
            let kind = instruction.op_kind(operand);
            let mut value = BTreeMap::from([
                ("kind", json!(format!("{kind:?}"))),
                (
                    "register",
                    json!(format!("{:?}", instruction.op_register(operand))),
                ),
            ]);
            if immediate(kind) {
                value.insert("immediate", json!(instruction.immediate(operand)));
            }
            value
        })
        .collect()
}

fn semantic_modifiers(instruction: &Instruction) -> BTreeMap<&'static str, Value> {
    let mut modifiers = BTreeMap::new();
    for (name, present) in [
        ("lock", instruction.has_lock_prefix()),
        ("rep", instruction.has_rep_prefix()),
        ("repne", instruction.has_repne_prefix()),
        ("xacquire", instruction.has_xacquire_prefix()),
        ("xrelease", instruction.has_xrelease_prefix()),
        ("zeroing", instruction.zeroing_masking()),
        ("broadcast", instruction.is_broadcast()),
        (
            "suppress_all_exceptions",
            instruction.suppress_all_exceptions(),
        ),
    ] {
        if present {
            modifiers.insert(name, json!(true));
        }
    }
    if instruction.op_mask() != Register::None {
        modifiers.insert("opmask", json!(format!("{:?}", instruction.op_mask())));
    }
    if instruction.rounding_control() != RoundingControl::None {
        modifiers.insert(
            "rounding",
            json!(format!("{:?}", instruction.rounding_control())),
        );
    }
    modifiers
}

const fn memory(kind: OpKind) -> bool {
    matches!(
        kind,
        OpKind::Memory
            | OpKind::MemorySegSI
            | OpKind::MemorySegESI
            | OpKind::MemorySegRSI
            | OpKind::MemorySegDI
            | OpKind::MemorySegEDI
            | OpKind::MemorySegRDI
            | OpKind::MemoryESDI
            | OpKind::MemoryESEDI
            | OpKind::MemoryESRDI
    )
}

const fn immediate(kind: OpKind) -> bool {
    matches!(
        kind,
        OpKind::Immediate8
            | OpKind::Immediate8_2nd
            | OpKind::Immediate16
            | OpKind::Immediate32
            | OpKind::Immediate64
            | OpKind::Immediate8to16
            | OpKind::Immediate8to32
            | OpKind::Immediate8to64
            | OpKind::Immediate32to64
    )
}
