use std::collections::{BTreeMap, BTreeSet, VecDeque};

use std::sync::Arc;

use iced_x86::{
    FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register,
};

use crate::image::Rva;
use crate::image_analysis::ImageAnalysis;

const MAX_FACTORY_STATES: usize = 4096;
const VOLATILE_REGISTERS: [Register; 7] = [
    Register::RAX,
    Register::RCX,
    Register::RDX,
    Register::R8,
    Register::R9,
    Register::R10,
    Register::R11,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Nullness {
    Zero,
    Nonzero,
}

impl Nullness {
    fn inverted(self) -> Self {
        match self {
            Self::Zero => Self::Nonzero,
            Self::Nonzero => Self::Zero,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Zero,
    Result(u64),
    Address(u64),
    Member(u64, u64),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    position: usize,
    values: BTreeMap<Register, Value>,
    writes: BTreeMap<(u64, u64), Value>,
    zero: BTreeMap<u64, Nullness>,
    test: Option<Value>,
}

impl State {
    fn value(&self, register: Register) -> Option<Value> {
        self.values.get(&register.full_register()).copied()
    }

    fn assign(&mut self, register: Register, value: Option<Value>) {
        let value = value.filter(|value| register.size() == 8 || *value == Value::Zero);
        if let Some(value) = value {
            self.values.insert(register.full_register(), value);
        } else {
            self.values.remove(&register.full_register());
        }
    }

    fn write(&mut self, instruction: &Instruction, value: Option<Value>) {
        if instruction.memory_index() != Register::None {
            self.writes.clear();
            return;
        }
        if let Some((result, member_offset)) =
            self.value(instruction.memory_base()).and_then(object)
        {
            let Some(start) = member_offset.checked_add(instruction.memory_displacement64()) else {
                self.writes.clear();
                return;
            };
            let Some(end) = u64::try_from(instruction.memory_size().size())
                .ok()
                .and_then(|size| start.checked_add(size))
            else {
                self.writes.clear();
                return;
            };
            self.writes.retain(|(written_result, offset), _| {
                *written_result != result
                    || *offset >= end
                    || offset
                        .checked_add(8)
                        .is_some_and(|written_end| written_end <= start)
            });
            if instruction.memory_size().size() == 8
                && let Some(value) = value
            {
                self.writes.insert((result, start), value);
            }
        } else if !matches!(instruction.memory_base(), Register::RSP | Register::RBP) {
            self.writes.clear();
        }
    }

    fn constrain(&mut self, required: Nullness) -> bool {
        match self.test {
            Some(Value::Result(result)) => {
                if self
                    .zero
                    .get(&result)
                    .is_some_and(|previous| *previous != required)
                {
                    return false;
                }
                self.zero.insert(result, required);
                true
            }
            Some(Value::Zero) => required == Nullness::Zero,
            Some(Value::Address(_)) => required == Nullness::Nonzero,
            Some(Value::Member(_, _)) | None => true,
        }
    }

    fn split_branch(
        &mut self,
        instruction: &Instruction,
        position: usize,
        pending: &mut VecDeque<Self>,
    ) -> bool {
        let mut branch = self.clone();
        branch.position = position;
        let zero = if instruction.mnemonic() == Mnemonic::Je {
            Some(Nullness::Zero)
        } else if instruction.mnemonic() == Mnemonic::Jne {
            Some(Nullness::Nonzero)
        } else {
            None
        };
        if zero.is_none_or(|zero| branch.constrain(zero)) {
            branch.test = None;
            pending.push_back(branch);
        }
        let continues = zero.is_none_or(|zero| self.constrain(zero.inverted()));
        self.test = None;
        continues
    }

    fn qualified_return(
        &self,
        primary: Rva,
        secondary: Rva,
        offset_bytes: u32,
        receiver: Option<u64>,
    ) -> Option<bool> {
        match self.value(Register::RAX)? {
            Value::Zero => receiver.is_none().then_some(false),
            Value::Result(result) if self.zero.get(&result) == Some(&Nullness::Zero) => {
                receiver.is_none().then_some(false)
            }
            Value::Result(result)
                if receiver.is_none_or(|receiver| receiver == result)
                    && self.writes.get(&(result, 0))
                        == Some(&Value::Address(u64::from(primary.0)))
                    && self.writes.get(&(result, u64::from(offset_bytes)))
                        == Some(&Value::Address(u64::from(secondary.0))) =>
            {
                Some(true)
            }
            Value::Result(_) | Value::Address(_) | Value::Member(_, _) => None,
        }
    }

    fn step(&mut self, instruction: &Instruction) -> bool {
        let mnemonic = instruction.mnemonic();
        if mnemonic == Mnemonic::Mov && instruction.op0_kind() == OpKind::Register {
            let value = if instruction.op1_kind() == OpKind::Register {
                self.value(instruction.op1_register())
            } else if matches!(
                instruction.op1_kind(),
                OpKind::Immediate32 | OpKind::Immediate32to64
            ) && instruction.immediate32() == 0
            {
                Some(Value::Zero)
            } else {
                None
            };
            self.assign(instruction.op0_register(), value);
        } else if mnemonic == Mnemonic::Lea {
            let value = if instruction.is_ip_rel_memory_operand() {
                Some(Value::Address(instruction.ip_rel_memory_address()))
            } else if instruction.memory_index() == Register::None {
                self.value(instruction.memory_base())
                    .and_then(object)
                    .and_then(|(result, offset)| {
                        offset
                            .checked_add(instruction.memory_displacement64())
                            .map(|offset| member(result, offset))
                    })
            } else {
                None
            };
            self.assign(instruction.op0_register(), value);
        } else if mnemonic == Mnemonic::Xor
            && instruction.op0_register() == instruction.op1_register()
        {
            self.assign(instruction.op0_register(), Some(Value::Zero));
            self.test = None;
        } else if mnemonic == Mnemonic::Test
            && instruction.op0_register() == instruction.op1_register()
        {
            self.test = self.value(instruction.op0_register());
        } else if matches!(
            mnemonic,
            Mnemonic::Mov | Mnemonic::Movups | Mnemonic::Or | Mnemonic::And
        ) && instruction.op0_kind() == OpKind::Memory
        {
            let value = (mnemonic == Mnemonic::Mov && instruction.op1_kind() == OpKind::Register)
                .then(|| self.value(instruction.op1_register()))
                .flatten();
            self.write(instruction, value);
            if matches!(mnemonic, Mnemonic::Or | Mnemonic::And) {
                self.test = None;
            }
        } else if matches!(mnemonic, Mnemonic::Add | Mnemonic::Sub)
            && instruction.op0_kind() == OpKind::Register
            && let Some((result, offset)) = self.value(instruction.op0_register()).and_then(object)
        {
            let amount = if instruction.op1_kind() == OpKind::Immediate8to64
                && instruction.immediate8() < 128
            {
                Some(u64::from(instruction.immediate8()))
            } else if instruction.op1_kind() == OpKind::Immediate32to64
                && instruction.immediate32() < 0x8000_0000
            {
                Some(u64::from(instruction.immediate32()))
            } else {
                None
            };
            let value = amount
                .and_then(|amount| {
                    if mnemonic == Mnemonic::Add {
                        offset.checked_add(amount)
                    } else {
                        offset.checked_sub(amount)
                    }
                })
                .map(|offset| member(result, offset));
            self.assign(instruction.op0_register(), value);
            self.test = None;
        } else if matches!(
            mnemonic,
            Mnemonic::Add
                | Mnemonic::Sub
                | Mnemonic::Pop
                | Mnemonic::Xorps
                | Mnemonic::Movups
                | Mnemonic::And
                | Mnemonic::Or
        ) && instruction.op0_kind() == OpKind::Register
        {
            self.assign(instruction.op0_register(), None);
            self.test = None;
        } else if mnemonic == Mnemonic::Cmp {
            self.test = None;
        } else if !matches!(mnemonic, Mnemonic::Push | Mnemonic::Nop | Mnemonic::Endbr64) {
            return false;
        }
        true
    }
}

#[derive(Clone, Copy)]
struct Target {
    primary: Rva,
    secondary: Rva,
    offset_bytes: u32,
}

type Fetch<'a> = dyn FnMut(Rva) -> Option<Arc<[Instruction]>> + 'a;

#[cfg(test)]
pub(super) fn returns_wrapper(
    instructions: &[Instruction],
    primary: Rva,
    secondary: Rva,
    secondary_offset_bytes: u32,
) -> bool {
    evaluate(
        instructions,
        Target {
            primary,
            secondary,
            offset_bytes: secondary_offset_bytes,
        },
        &mut |_| None,
        &mut BTreeSet::new(),
        None,
    )
}

pub(super) fn qualify(
    analysis: &mut ImageAnalysis<'_>,
    function: Rva,
    primary: Rva,
    secondary: Rva,
    offset_bytes: u32,
) -> bool {
    let Some(instructions) = analysis.instructions(function) else {
        return false;
    };
    evaluate(
        &instructions,
        Target {
            primary,
            secondary,
            offset_bytes,
        },
        &mut |function| analysis.instructions(function),
        &mut BTreeSet::from([function]),
        None,
    )
}

fn evaluate(
    instructions: &[Instruction],
    target: Target,
    fetch: &mut Fetch<'_>,
    stack: &mut BTreeSet<Rva>,
    receiver: Option<u64>,
) -> bool {
    let positions: BTreeMap<_, _> = instructions
        .iter()
        .enumerate()
        .map(|(index, instruction)| (instruction.ip(), index))
        .collect();
    let mut initial = State::default();
    if let Some(receiver) = receiver {
        initial
            .values
            .insert(Register::RCX, Value::Result(receiver));
        initial.zero.insert(receiver, Nullness::Nonzero);
    }
    let mut pending = VecDeque::from([initial]);
    let mut visited = BTreeSet::new();
    let mut successful_returns = 0;
    while let Some(mut state) = pending.pop_front() {
        if !visited.insert(state.clone()) {
            continue;
        }
        if visited.len() > MAX_FACTORY_STATES {
            return false;
        }
        let Some(instruction) = instructions.get(state.position) else {
            return false;
        };
        let mut next = state.position + 1;
        match instruction.flow_control() {
            FlowControl::Return => {
                match state.qualified_return(
                    target.primary,
                    target.secondary,
                    target.offset_bytes,
                    receiver,
                ) {
                    Some(true) => successful_returns += 1,
                    Some(false) => {}
                    None => return false,
                }
                continue;
            }
            FlowControl::Call | FlowControl::IndirectCall => {
                apply_call(&mut state, instruction, target, fetch, stack);
            }
            FlowControl::ConditionalBranch => {
                let Some(target) = positions.get(&instruction.near_branch_target()).copied() else {
                    return false;
                };
                if instruction.near_branch_target() <= instruction.ip() {
                    return false;
                }
                if !state.split_branch(instruction, target, &mut pending) {
                    continue;
                }
            }
            FlowControl::UnconditionalBranch if instruction.op0_kind() == OpKind::NearBranch64 => {
                if let Some(position) = positions.get(&instruction.near_branch_target()).copied() {
                    if instruction.near_branch_target() <= instruction.ip() {
                        return false;
                    }
                    next = position;
                } else if let Some((result, 0)) = state.value(Register::RCX).and_then(object) {
                    let Some(function) = u32::try_from(instruction.near_branch_target())
                        .ok()
                        .map(Rva)
                    else {
                        return false;
                    };
                    if receiver.is_some_and(|receiver| result != receiver)
                        || !constructs_receiver(function, target, fetch, stack)
                    {
                        return false;
                    }
                    successful_returns += 1;
                    continue;
                } else {
                    return false;
                }
            }
            FlowControl::Next => {
                if !state.step(instruction) {
                    return false;
                }
            }
            FlowControl::UnconditionalBranch
            | FlowControl::IndirectBranch
            | FlowControl::Interrupt
            | FlowControl::XbeginXabortXend
            | FlowControl::Exception => return false,
        }
        state.position = next;
        pending.push_back(state);
    }
    successful_returns > 0
}

fn apply_call(
    state: &mut State,
    instruction: &Instruction,
    target: Target,
    fetch: &mut Fetch<'_>,
    stack: &mut BTreeSet<Rva>,
) {
    let function = (instruction.op0_kind() == OpKind::NearBranch64)
        .then(|| {
            u32::try_from(instruction.near_branch_target())
                .ok()
                .map(Rva)
        })
        .flatten();
    let receiver = state
        .value(Register::RCX)
        .and_then(object)
        .filter(|(_, offset)| *offset == 0)
        .map(|(result, _)| result);
    let constructed = function.is_some_and(|function| {
        receiver.is_some() && constructs_receiver(function, target, fetch, stack)
    });
    let preserved = function
        .and_then(fetch)
        .map_or_default(|instructions| preserved_registers(&instructions));
    for register in VOLATILE_REGISTERS {
        if !preserved.contains(&register) {
            state.values.remove(&register);
        }
    }
    state.writes.clear();
    let result = if constructed {
        receiver.map(Value::Result)
    } else {
        Some(Value::Result(instruction.ip()))
    };
    state.assign(Register::RAX, result);
    if constructed && let Some(receiver) = receiver {
        state
            .writes
            .insert((receiver, 0), Value::Address(u64::from(target.primary.0)));
        state.writes.insert(
            (receiver, u64::from(target.offset_bytes)),
            Value::Address(u64::from(target.secondary.0)),
        );
    }
    state.test = None;
}

fn constructs_receiver(
    function: Rva,
    target: Target,
    fetch: &mut Fetch<'_>,
    stack: &mut BTreeSet<Rva>,
) -> bool {
    if stack.len() >= 8 || !stack.insert(function) {
        return false;
    }
    let result = fetch(function)
        .is_some_and(|instructions| evaluate(&instructions, target, fetch, stack, Some(u64::MAX)));
    stack.remove(&function);
    result
}

fn preserved_registers(instructions: &[Instruction]) -> BTreeSet<Register> {
    if instructions.iter().any(|instruction| {
        !matches!(
            instruction.flow_control(),
            FlowControl::Next
                | FlowControl::Return
                | FlowControl::ConditionalBranch
                | FlowControl::UnconditionalBranch
        )
    }) {
        return BTreeSet::new();
    }
    if instructions.iter().any(|instruction| {
        matches!(
            instruction.flow_control(),
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
        ) && !instructions
            .iter()
            .any(|target| target.ip() == instruction.near_branch_target())
    }) {
        return BTreeSet::new();
    }
    let mut preserved: BTreeSet<_> = VOLATILE_REGISTERS.into_iter().collect();
    let mut information = InstructionInfoFactory::new();
    for instruction in instructions {
        for register in information.info(instruction).used_registers() {
            if matches!(
                register.access(),
                OpAccess::Write
                    | OpAccess::CondWrite
                    | OpAccess::ReadWrite
                    | OpAccess::ReadCondWrite
            ) {
                preserved.remove(&register.register().full_register());
            }
        }
    }
    preserved
}

fn object(value: Value) -> Option<(u64, u64)> {
    match value {
        Value::Result(result) => Some((result, 0)),
        Value::Member(result, offset) => Some((result, offset)),
        Value::Zero | Value::Address(_) => None,
    }
}
fn member(result: u64, offset: u64) -> Value {
    if offset == 0 {
        Value::Result(result)
    } else {
        Value::Member(result, offset)
    }
}
