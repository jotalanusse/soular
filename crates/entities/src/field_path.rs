#[cfg(test)]
mod tests;

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::fmt;
use std::sync::LazyLock;

use soular_bitstream::{BitError, BitReader};

use crate::error::{EntityLimitKind, FieldPathProblem};
use crate::usize_from_u64;

const MAX_DEPTH: usize = 10;
const LOOKUP_BITS: usize = 8;
const OPERATION_COUNT: usize = 40;
const OPERATIONS: [(Operation, u32); OPERATION_COUNT] = [
    (Operation::PlusOne, 36271),
    (Operation::PlusTwo, 10334),
    (Operation::PlusThree, 1375),
    (Operation::PlusFour, 646),
    (Operation::PlusN, 4128),
    (Operation::PushOneLeftDeltaZeroRightZero, 35),
    (Operation::PushOneLeftDeltaZeroRightNonZero, 3),
    (Operation::PushOneLeftDeltaOneRightZero, 521),
    (Operation::PushOneLeftDeltaOneRightNonZero, 2942),
    (Operation::PushOneLeftDeltaNRightZero, 560),
    (Operation::PushOneLeftDeltaNRightNonZero, 471),
    (Operation::PushOneLeftDeltaNRightNonZeroPack6Bits, 10530),
    (Operation::PushOneLeftDeltaNRightNonZeroPack8Bits, 251),
    (Operation::PushTwoLeftDeltaZero, 0),
    (Operation::PushTwoPack5LeftDeltaZero, 0),
    (Operation::PushThreeLeftDeltaZero, 0),
    (Operation::PushThreePack5LeftDeltaZero, 0),
    (Operation::PushTwoLeftDeltaOne, 0),
    (Operation::PushTwoPack5LeftDeltaOne, 0),
    (Operation::PushThreeLeftDeltaOne, 0),
    (Operation::PushThreePack5LeftDeltaOne, 0),
    (Operation::PushTwoLeftDeltaN, 0),
    (Operation::PushTwoPack5LeftDeltaN, 0),
    (Operation::PushThreeLeftDeltaN, 0),
    (Operation::PushThreePack5LeftDeltaN, 0),
    (Operation::PushN, 0),
    (Operation::PushNAndNonTopological, 310),
    (Operation::PopOnePlusOne, 2),
    (Operation::PopOnePlusN, 0),
    (Operation::PopAllButOnePlusOne, 1837),
    (Operation::PopAllButOnePlusN, 149),
    (Operation::PopAllButOnePlusNPack3Bits, 300),
    (Operation::PopAllButOnePlusNPack6Bits, 634),
    (Operation::PopNPlusOne, 0),
    (Operation::PopNPlusN, 0),
    (Operation::PopNAndNonTopological, 1),
    (Operation::NonTopologicalComplex, 76),
    (Operation::NonTopologicalPenultimatePlusOne, 271),
    (Operation::NonTopologicalComplexPack4Bits, 99),
    (Operation::FieldPathEncodeFinish, 25474),
];

static OPERATION_TREE: LazyLock<OperationTree> = LazyLock::new(OperationTree::build);

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[repr(align(8))]
pub struct FieldPath {
    components: [u16; MAX_DEPTH],
    component_count: u8,
}

impl FieldPath {
    pub const MAX_DEPTH: usize = MAX_DEPTH;
    /// The number of operations a path is read with.
    pub const OPERATION_COUNT: usize = OPERATION_COUNT;

    pub(crate) fn new(components: &[u16]) -> Option<Self> {
        if components.is_empty() || components.len() > MAX_DEPTH {
            return None;
        }
        let mut path = Self::default();
        path.components[..components.len()].copy_from_slice(components);
        path.component_count = u8::try_from(components.len()).ok()?;
        Some(path)
    }

    /// Outermost first.
    pub fn components(&self) -> &[u16] {
        &self.components[..usize::from(self.component_count)]
    }

    pub fn starts_with(&self, other: &FieldPath) -> bool {
        self.components().starts_with(other.components())
    }
}

impl fmt::Debug for FieldPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "FieldPath({self})")
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (position, component) in self.components().iter().enumerate() {
            if position > 0 {
                formatter.write_str("/")?;
            }
            write!(formatter, "{component}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    PlusOne,
    PlusTwo,
    PlusThree,
    PlusFour,
    PlusN,
    PushOneLeftDeltaZeroRightZero,
    PushOneLeftDeltaZeroRightNonZero,
    PushOneLeftDeltaOneRightZero,
    PushOneLeftDeltaOneRightNonZero,
    PushOneLeftDeltaNRightZero,
    PushOneLeftDeltaNRightNonZero,
    PushOneLeftDeltaNRightNonZeroPack6Bits,
    PushOneLeftDeltaNRightNonZeroPack8Bits,
    PushTwoLeftDeltaZero,
    PushTwoPack5LeftDeltaZero,
    PushThreeLeftDeltaZero,
    PushThreePack5LeftDeltaZero,
    PushTwoLeftDeltaOne,
    PushTwoPack5LeftDeltaOne,
    PushThreeLeftDeltaOne,
    PushThreePack5LeftDeltaOne,
    PushTwoLeftDeltaN,
    PushTwoPack5LeftDeltaN,
    PushThreeLeftDeltaN,
    PushThreePack5LeftDeltaN,
    PushN,
    PushNAndNonTopological,
    PopOnePlusOne,
    PopOnePlusN,
    PopAllButOnePlusOne,
    PopAllButOnePlusN,
    PopAllButOnePlusNPack3Bits,
    PopAllButOnePlusNPack6Bits,
    PopNPlusOne,
    PopNPlusN,
    PopNAndNonTopological,
    NonTopologicalComplex,
    NonTopologicalPenultimatePlusOne,
    NonTopologicalComplexPack4Bits,
    FieldPathEncodeFinish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Child {
    Node(u16),
    Leaf(Operation),
}

#[derive(Debug)]
struct OperationTree {
    nodes: Vec<[Child; 2]>,
    root: u16,
    lookup_table: [LookupEntry; 1 << LOOKUP_BITS],
}

impl OperationTree {
    fn build() -> Self {
        let mut heap: BinaryHeap<HuffmanCandidate> = OPERATIONS
            .iter()
            .enumerate()
            .map(|(position, (_, weight))| HuffmanCandidate {
                weight: (*weight).max(1),
                order: position,
                child: Child::Leaf(OPERATIONS[position].0),
            })
            .collect();
        let mut nodes: Vec<[Child; 2]> = Vec::with_capacity(OPERATION_COUNT);
        let mut node_count: u16 = 0;
        let mut next_order = OPERATION_COUNT;
        while heap.len() > 1 {
            let (Some(left), Some(right)) = (heap.pop(), heap.pop()) else {
                break;
            };
            nodes.push([left.child, right.child]);
            heap.push(HuffmanCandidate {
                weight: left.weight + right.weight,
                order: next_order,
                child: Child::Node(node_count),
            });
            node_count += 1;
            next_order += 1;
        }
        let root = node_count.saturating_sub(1);
        let mut tree = Self {
            nodes,
            root,
            lookup_table: [LookupEntry::Continue { node: root }; 1 << LOOKUP_BITS],
        };
        tree.lookup_table = std::array::from_fn(|peeked_bits| tree.lookup_entry(peeked_bits));
        tree
    }

    fn lookup_entry(&self, peeked_bits: usize) -> LookupEntry {
        let mut node = self.root;
        for (bit_index, code_size_bits) in (0..LOOKUP_BITS).zip(1_u8..) {
            match self.nodes[usize::from(node)][(peeked_bits >> bit_index) & 1] {
                Child::Leaf(operation) => {
                    return LookupEntry::Operation {
                        operation,
                        code_size_bits,
                    };
                }
                Child::Node(child) => node = child,
            }
        }
        LookupEntry::Continue { node }
    }

    fn read_operation(&self, reader: &mut BitReader<'_>) -> Result<Operation, BitError> {
        let peeked_bits = usize_from_u64(reader.peek_bits(LOOKUP_BITS));
        match self.lookup_table[peeked_bits] {
            LookupEntry::Operation {
                operation,
                code_size_bits,
            } => {
                reader.skip_bits(usize::from(code_size_bits))?;
                Ok(operation)
            }
            LookupEntry::Continue { mut node } => {
                reader.skip_bits(LOOKUP_BITS)?;
                loop {
                    let side = usize::from(reader.read_bit()?);
                    match self.nodes[usize::from(node)][side] {
                        Child::Leaf(operation) => return Ok(operation),
                        Child::Node(child) => node = child,
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum LookupEntry {
    Operation {
        operation: Operation,
        code_size_bits: u8,
    },
    Continue {
        node: u16,
    },
}

#[derive(Debug, PartialEq, Eq)]
struct HuffmanCandidate {
    weight: u32,
    order: usize,
    child: Child,
}

impl Ord for HuffmanCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .weight
            .cmp(&self.weight)
            .then_with(|| self.order.cmp(&other.order))
    }
}

impl PartialOrd for HuffmanCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct RunningPath {
    path: FieldPath,
    is_root_unstarted: bool,
    has_invalid_component: bool,
}

impl RunningPath {
    fn new() -> Self {
        Self {
            path: FieldPath {
                component_count: 1,
                ..FieldPath::default()
            },
            is_root_unstarted: true,
            has_invalid_component: false,
        }
    }

    fn last_index(&self) -> usize {
        usize::from(self.path.component_count) - 1
    }

    fn add(&mut self, delta: i64) {
        self.add_at(self.last_index(), delta);
    }

    fn add_at(&mut self, index: usize, delta: i64) {
        let old = if index == 0 && self.is_root_unstarted {
            self.is_root_unstarted = false;
            -1
        } else {
            i64::from(self.path.components[index])
        };
        self.set_component(index, old + delta);
    }

    fn set_component(&mut self, index: usize, component: i64) {
        if let Ok(component) = u16::try_from(component) {
            self.path.components[index] = component;
        } else {
            self.has_invalid_component = true;
        }
    }

    fn push(&mut self, component: i64) -> Result<(), FieldPathProblem> {
        let index = usize::from(self.path.component_count);
        if index >= MAX_DEPTH {
            return Err(FieldPathProblem::DepthOutOfRange);
        }
        self.set_component(index, component);
        self.path.component_count += 1;
        Ok(())
    }

    fn pop(&mut self, component_count: usize) -> Result<(), FieldPathProblem> {
        let previous_count = usize::from(self.path.component_count);
        if component_count >= previous_count {
            return Err(FieldPathProblem::PopPastRoot);
        }
        let remaining = self.path.component_count
            - u8::try_from(component_count).map_err(|_| FieldPathProblem::PopPastRoot)?;
        self.path.components[usize::from(remaining)..previous_count].fill(0);
        self.path.component_count = remaining;
        Ok(())
    }

    fn to_field_path(&self) -> Result<FieldPath, FieldPathProblem> {
        if self.is_root_unstarted || self.has_invalid_component {
            return Err(FieldPathProblem::ComponentOutOfRange);
        }
        Ok(self.path)
    }
}

pub(crate) fn read_field_paths(
    max_field_paths: usize,
    reader: &mut BitReader<'_>,
    paths: &mut Vec<FieldPath>,
) -> Result<(), FieldPathProblem> {
    let tree = &*OPERATION_TREE;
    let paths_start = paths.len();
    let mut path = RunningPath::new();
    loop {
        let operation = tree.read_operation(reader)?;
        if operation == Operation::FieldPathEncodeFinish {
            return Ok(());
        }
        if operation == Operation::PlusOne {
            path.add(1);
        } else {
            apply_operation(operation, &mut path, reader)?;
        }
        let path_count = paths.len() - paths_start;
        if path_count >= max_field_paths {
            return Err(FieldPathProblem::LimitExceeded {
                kind: EntityLimitKind::FieldPaths,
                value: path_count + 1,
                limit: max_field_paths,
            });
        }
        paths.push(path.to_field_path()?);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one arm per field path operation keeps the table readable"
)]
fn apply_operation(
    operation: Operation,
    path: &mut RunningPath,
    reader: &mut BitReader<'_>,
) -> Result<(), FieldPathProblem> {
    match operation {
        Operation::PlusOne => path.add(1),
        Operation::PlusTwo => path.add(2),
        Operation::PlusThree => path.add(3),
        Operation::PlusFour => path.add(4),
        Operation::PlusN => path.add(read_field_path_value(reader)? + 5),
        Operation::PushOneLeftDeltaZeroRightZero => path.push(0)?,
        Operation::PushOneLeftDeltaZeroRightNonZero => path.push(read_field_path_value(reader)?)?,
        Operation::PushOneLeftDeltaOneRightZero => {
            path.add(1);
            path.push(0)?;
        }
        Operation::PushOneLeftDeltaOneRightNonZero => {
            path.add(1);
            path.push(read_field_path_value(reader)?)?;
        }
        Operation::PushOneLeftDeltaNRightZero => {
            path.add(read_field_path_value(reader)?);
            path.push(0)?;
        }
        Operation::PushOneLeftDeltaNRightNonZero => {
            path.add(read_field_path_value(reader)? + 2);
            path.push(read_field_path_value(reader)? + 1)?;
        }
        Operation::PushOneLeftDeltaNRightNonZeroPack6Bits => {
            path.add(read_bits_as_i64(reader, 3)? + 2);
            path.push(read_bits_as_i64(reader, 3)? + 1)?;
        }
        Operation::PushOneLeftDeltaNRightNonZeroPack8Bits => {
            path.add(read_bits_as_i64(reader, 4)? + 2);
            path.push(read_bits_as_i64(reader, 4)? + 1)?;
        }
        Operation::PushTwoLeftDeltaZero => push_values(path, reader, 2)?,
        Operation::PushTwoPack5LeftDeltaZero => push_packed(path, reader, 2)?,
        Operation::PushThreeLeftDeltaZero => push_values(path, reader, 3)?,
        Operation::PushThreePack5LeftDeltaZero => push_packed(path, reader, 3)?,
        Operation::PushTwoLeftDeltaOne => {
            path.add(1);
            push_values(path, reader, 2)?;
        }
        Operation::PushTwoPack5LeftDeltaOne => {
            path.add(1);
            push_packed(path, reader, 2)?;
        }
        Operation::PushThreeLeftDeltaOne => {
            path.add(1);
            push_values(path, reader, 3)?;
        }
        Operation::PushThreePack5LeftDeltaOne => {
            path.add(1);
            push_packed(path, reader, 3)?;
        }
        Operation::PushTwoLeftDeltaN => {
            path.add(read_ubitvar(reader)? + 2);
            push_values(path, reader, 2)?;
        }
        Operation::PushTwoPack5LeftDeltaN => {
            path.add(read_ubitvar(reader)? + 2);
            push_packed(path, reader, 2)?;
        }
        Operation::PushThreeLeftDeltaN => {
            path.add(read_ubitvar(reader)? + 2);
            push_values(path, reader, 3)?;
        }
        Operation::PushThreePack5LeftDeltaN => {
            path.add(read_ubitvar(reader)? + 2);
            push_packed(path, reader, 3)?;
        }
        Operation::PushN => {
            let value_count = read_ubitvar(reader)?;
            path.add(read_ubitvar(reader)?);
            push_values(path, reader, value_count)?;
        }
        Operation::PushNAndNonTopological => {
            add_where_flagged(path, reader, read_signed_plus_one)?;
            let value_count = read_ubitvar(reader)?;
            push_values(path, reader, value_count)?;
        }
        Operation::PopOnePlusOne => {
            path.pop(1)?;
            path.add(1);
        }
        Operation::PopOnePlusN => {
            path.pop(1)?;
            path.add(read_field_path_value(reader)? + 1);
        }
        Operation::PopAllButOnePlusOne => {
            path.pop(path.last_index())?;
            path.add(1);
        }
        Operation::PopAllButOnePlusN => {
            path.pop(path.last_index())?;
            path.add(read_field_path_value(reader)? + 1);
        }
        Operation::PopAllButOnePlusNPack3Bits => {
            path.pop(path.last_index())?;
            path.add(read_bits_as_i64(reader, 3)? + 1);
        }
        Operation::PopAllButOnePlusNPack6Bits => {
            path.pop(path.last_index())?;
            path.add(read_bits_as_i64(reader, 6)? + 1);
        }
        Operation::PopNPlusOne => {
            path.pop(reader.read_ubitvar_field_path()? as usize)?;
            path.add(1);
        }
        Operation::PopNPlusN => {
            path.pop(reader.read_ubitvar_field_path()? as usize)?;
            path.add(i64::from(reader.read_signed_varint32()?));
        }
        Operation::PopNAndNonTopological => {
            path.pop(reader.read_ubitvar_field_path()? as usize)?;
            add_where_flagged(path, reader, read_signed)?;
        }
        Operation::NonTopologicalComplex => add_where_flagged(path, reader, read_signed)?,
        Operation::NonTopologicalPenultimatePlusOne => {
            if path.last_index() == 0 {
                return Err(FieldPathProblem::PopPastRoot);
            }
            path.add_at(path.last_index() - 1, 1);
        }
        Operation::NonTopologicalComplexPack4Bits => {
            add_where_flagged(path, reader, |reader| Ok(read_bits_as_i64(reader, 4)? - 7))?;
        }
        Operation::FieldPathEncodeFinish => {}
    }
    Ok(())
}

fn push_values(
    path: &mut RunningPath,
    reader: &mut BitReader<'_>,
    value_count: i64,
) -> Result<(), FieldPathProblem> {
    for _ in 0..value_count {
        path.push(read_field_path_value(reader)?)?;
    }
    Ok(())
}

fn push_packed(
    path: &mut RunningPath,
    reader: &mut BitReader<'_>,
    value_count: i64,
) -> Result<(), FieldPathProblem> {
    for _ in 0..value_count {
        path.push(read_bits_as_i64(reader, 5)?)?;
    }
    Ok(())
}

fn add_where_flagged(
    path: &mut RunningPath,
    reader: &mut BitReader<'_>,
    mut read_delta: impl FnMut(&mut BitReader<'_>) -> Result<i64, FieldPathProblem>,
) -> Result<(), FieldPathProblem> {
    for component_index in 0..=path.last_index() {
        if reader.read_bit()? {
            path.add_at(component_index, read_delta(reader)?);
        }
    }
    Ok(())
}

fn read_signed(reader: &mut BitReader<'_>) -> Result<i64, FieldPathProblem> {
    Ok(i64::from(reader.read_signed_varint32()?))
}

fn read_signed_plus_one(reader: &mut BitReader<'_>) -> Result<i64, FieldPathProblem> {
    Ok(read_signed(reader)? + 1)
}

fn read_field_path_value(reader: &mut BitReader<'_>) -> Result<i64, FieldPathProblem> {
    Ok(i64::from(reader.read_ubitvar_field_path()?))
}

fn read_ubitvar(reader: &mut BitReader<'_>) -> Result<i64, FieldPathProblem> {
    Ok(i64::from(reader.read_ubitvar()?))
}

fn read_bits_as_i64(
    reader: &mut BitReader<'_>,
    width_bits: usize,
) -> Result<i64, FieldPathProblem> {
    Ok(reader.read_bits(width_bits)?.cast_signed())
}
