use std::cmp::Reverse;

use super::{NativeFieldPathError, OPERATION_COUNT};

struct Candidate {
    weight: u32,
    order: usize,
    node: Node,
}

enum Node {
    Leaf(usize),
    Branch(Box<Node>, Box<Node>),
}

pub(super) fn build(
    weights: &[i32; OPERATION_COUNT],
) -> Result<Vec<(u32, u8)>, NativeFieldPathError> {
    let mut pending: Vec<_> = weights
        .iter()
        .enumerate()
        .map(|(index, weight)| Candidate {
            weight: (*weight).max(1).cast_unsigned(),
            order: index + 1,
            node: Node::Leaf(index),
        })
        .collect();
    let mut order = OPERATION_COUNT + 1;
    while pending.len() > 1 {
        pending.sort_by_key(|candidate| (candidate.weight, Reverse(candidate.order)));
        let left = pending.remove(0);
        let right = pending.remove(0);
        let weight = left
            .weight
            .checked_add(right.weight)
            .filter(|weight| *weight <= i32::MAX.cast_unsigned())
            .ok_or(NativeFieldPathError::InvalidWeights)?;
        pending.push(Candidate {
            weight,
            order,
            node: Node::Branch(Box::new(left.node), Box::new(right.node)),
        });
        order += 1;
    }
    let mut codes = vec![(0, 0); OPERATION_COUNT];
    let root = pending.pop().ok_or(NativeFieldPathError::InvalidWeights)?;
    visit(&root.node, 0, 0, &mut codes)?;
    Ok(codes)
}

fn visit(
    node: &Node,
    code_bits: u32,
    code_size_bits: u8,
    codes: &mut [(u32, u8)],
) -> Result<(), NativeFieldPathError> {
    match node {
        Node::Leaf(index) => codes[*index] = (code_bits, code_size_bits),
        Node::Branch(left, right) => {
            if u32::from(code_size_bits) >= u32::BITS {
                return Err(NativeFieldPathError::InvalidWeights);
            }
            visit(left, code_bits, code_size_bits + 1, codes)?;
            visit(
                right,
                code_bits | (1 << code_size_bits),
                code_size_bits + 1,
                codes,
            )?;
        }
    }
    Ok(())
}
