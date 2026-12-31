mod operations;

use soular_bitstream::BITS_PER_BYTE;
use soular_test_support::TestResult;
use soular_test_support::field_path_codes::NATIVE_OPERATIONS;

use super::*;
use operations::FIXTURES;

const INITIAL_PATH: [u16; 4] = [10, 20, 30, 40];
const INITIAL_PATH_CODES: &str = concat!(
    "11010 01 0110 ",
    "11011000110010010 ",
    "001 0010100000 001 0111100000 001 0001010000"
);

fn starting_path() -> RunningPath {
    let mut path = RunningPath::new();
    path.add(11);
    for &component in &INITIAL_PATH[1..] {
        assert!(path.push(i64::from(component)).is_ok());
    }
    path
}

fn size_bits(bits: &str) -> usize {
    bits.bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .count()
}

fn code_of(target: Operation) -> String {
    fn search(tree: &OperationTree, node: u16, code: &mut String, target: Operation) -> bool {
        for side in 0..2 {
            code.push(if side == 0 { '0' } else { '1' });
            match tree.nodes[usize::from(node)][side] {
                Child::Leaf(operation) if operation == target => return true,
                Child::Leaf(_) => {}
                Child::Node(child) => {
                    if search(tree, child, code, target) {
                        return true;
                    }
                }
            }
            code.pop();
        }
        false
    }
    let tree = &*OPERATION_TREE;
    let mut code = String::new();
    assert!(search(tree, tree.root, &mut code, target));
    code
}

fn bytes_from_codes(codes: &[&str]) -> Vec<u8> {
    let bits = codes.join("");
    let mut bytes = vec![0; size_bits(&bits).div_ceil(8)];
    for (index, bit) in bits
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .enumerate()
    {
        assert!(matches!(bit, b'0' | b'1'));
        bytes[index / BITS_PER_BYTE] |= (bit - b'0') << (index % BITS_PER_BYTE);
    }
    bytes
}

#[test]
fn every_native_code_routes_to_its_operation_at_every_bit_alignment() -> TestResult {
    for (fixture, (name, weight, code)) in FIXTURES.iter().zip(NATIVE_OPERATIONS) {
        assert_eq!(code_of(fixture.operation), code, "{name}");
        let actual_weight = OPERATIONS
            .iter()
            .find(|(operation, _)| *operation == fixture.operation)
            .ok_or("fixture operation is missing")?
            .1;
        assert_eq!(actual_weight, weight, "{name}");
        for alignment_bits in 0..8 {
            let prefix = "0".repeat(alignment_bits);
            let bytes = bytes_from_codes(&[&prefix, code]);
            let mut reader = BitReader::new(&bytes);
            reader.skip_bits(alignment_bits)?;
            assert_eq!(
                OPERATION_TREE.read_operation(&mut reader)?,
                fixture.operation,
                "{name}"
            );
            assert_eq!(
                reader.position_bits(),
                alignment_bits + code.len(),
                "{name}"
            );
        }
    }
    Ok(())
}

#[test]
fn changed_codewords_and_incomplete_prefixes_fail_the_native_contract() -> TestResult {
    for (fixture, (name, _, code)) in FIXTURES.iter().zip(NATIVE_OPERATIONS) {
        let mut changed = bytes_from_codes(&[code]);
        changed[0] ^= 1;
        let mut reader = BitReader::new(&changed);
        let accepted = OPERATION_TREE
            .read_operation(&mut reader)
            .is_ok_and(|operation| {
                operation == fixture.operation && reader.position_bits() == code.len()
            });
        assert!(!accepted, "{name}: changed first bit");
        let prefix = &code[..code.len() - 1];
        let alignment_bits = (8 - prefix.len() % 8) % 8;
        let padding = "0".repeat(alignment_bits);
        let bytes = bytes_from_codes(&[&padding, prefix]);
        let mut reader = BitReader::new(&bytes);
        reader.skip_bits(alignment_bits)?;
        assert!(
            OPERATION_TREE.read_operation(&mut reader).is_err(),
            "{name}: incomplete prefix"
        );
    }
    Ok(())
}

#[test]
fn every_operation_has_independent_operand_path_and_consumption_witnesses() -> TestResult {
    for (fixture, (name, _, _)) in FIXTURES.iter().zip(NATIVE_OPERATIONS) {
        let bytes = bytes_from_codes(&[fixture.operands]);
        let mut reader = BitReader::new(&bytes);
        let mut path = starting_path();
        apply_operation(fixture.operation, &mut path, &mut reader)?;
        assert_eq!(
            path.to_field_path()?.components(),
            fixture.expected,
            "{name}"
        );
        assert_eq!(
            reader.position_bits(),
            size_bits(fixture.operands),
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn native_code_and_operand_sequences_emit_the_expected_paths_and_stop_exactly() -> TestResult {
    for (fixture, (name, _, code)) in FIXTURES.iter().zip(NATIVE_OPERATIONS) {
        let codes = if fixture.operation == Operation::FieldPathEncodeFinish {
            vec![INITIAL_PATH_CODES, code]
        } else {
            vec![INITIAL_PATH_CODES, code, fixture.operands, "10"]
        };
        let bytes = bytes_from_codes(&codes);
        let mut reader = BitReader::new(&bytes);
        let mut paths = Vec::new();
        read_field_paths(3, &mut reader, &mut paths)?;
        assert_eq!(paths[0].components(), &[10], "{name}");
        assert_eq!(paths[1].components(), &[10, 20, 30, 40], "{name}");
        if fixture.operation == Operation::FieldPathEncodeFinish {
            assert_eq!(paths.len(), 2, "{name}: finish emits no path");
        } else {
            assert_eq!(paths.len(), 3, "{name}");
            assert_eq!(paths[2].components(), fixture.expected, "{name}");
        }
        assert_eq!(
            reader.position_bits(),
            codes.iter().map(|code| size_bits(code)).sum::<usize>(),
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn plus_one_operations_walk_the_top_level() -> TestResult {
    let bytes = bytes_from_codes(&["0", "0", "1110", "10"]);
    let mut paths = Vec::new();
    read_field_paths(16, &mut BitReader::new(&bytes), &mut paths)?;
    let rendered: Vec<String> = paths.iter().map(ToString::to_string).collect();
    assert_eq!(rendered, ["0", "1", "3"]);
    Ok(())
}

#[test]
fn pack6_pushes_into_a_nested_field_and_pop_returns() -> TestResult {
    let bytes = bytes_from_codes(&["0", "1111", "100", "010", "110011", "10"]);
    let mut paths = Vec::new();
    read_field_paths(16, &mut BitReader::new(&bytes), &mut paths)?;
    let rendered: Vec<String> = paths.iter().map(ToString::to_string).collect();
    assert_eq!(rendered, ["0", "3/3", "4"]);
    Ok(())
}

#[test]
fn popping_past_the_root_is_an_error() {
    let bytes = bytes_from_codes(&["0", "110110001100001"]);
    let mut paths = Vec::new();
    assert_eq!(
        read_field_paths(16, &mut BitReader::new(&bytes), &mut paths),
        Err(FieldPathProblem::PopPastRoot)
    );
}

#[test]
fn a_path_list_longer_than_the_limit_is_an_error() {
    let bytes = bytes_from_codes(&["0", "0", "0", "10"]);
    let mut paths = Vec::new();
    assert_eq!(
        read_field_paths(2, &mut BitReader::new(&bytes), &mut paths),
        Err(FieldPathProblem::LimitExceeded {
            kind: EntityLimitKind::FieldPaths,
            value: 3,
            limit: 2,
        })
    );
}

#[test]
fn a_component_error_waits_for_the_remaining_operands_and_path_limit() -> TestResult {
    let prefix = "0 110111011 1 11000000 100000";
    let alignment_bits = (8 - size_bits(prefix) % 8) % 8;
    let alignment = "0".repeat(alignment_bits);
    let incomplete = bytes_from_codes(&[&alignment, prefix]);
    let mut reader = BitReader::new(&incomplete);
    reader.skip_bits(alignment_bits)?;
    let mut paths = Vec::new();
    assert!(matches!(
        read_field_paths(16, &mut reader, &mut paths),
        Err(FieldPathProblem::Bits(BitError::ReadPastEnd { .. }))
    ));
    assert_eq!(paths.len(), 1);

    let complete = bytes_from_codes(&[prefix, "100"]);
    for (max_paths, expected) in [
        (16, FieldPathProblem::ComponentOutOfRange),
        (
            1,
            FieldPathProblem::LimitExceeded {
                kind: EntityLimitKind::FieldPaths,
                value: 2,
                limit: 1,
            },
        ),
    ] {
        let mut reader = BitReader::new(&complete);
        paths.clear();
        assert_eq!(
            read_field_paths(max_paths, &mut reader, &mut paths),
            Err(expected)
        );
        assert_eq!(reader.position_bits(), size_bits(prefix) + 3);
        assert_eq!(paths.len(), 1);
    }
    Ok(())
}

#[test]
fn native_ten_component_paths_are_supported_and_an_eleventh_is_rejected() -> TestResult {
    let mut codes = vec!["0"];
    codes.extend(["110110001101"; 9]);
    codes.push("10");
    let bytes = bytes_from_codes(&codes);
    let mut paths = Vec::new();
    let mut reader = BitReader::new(&bytes);
    read_field_paths(10, &mut reader, &mut paths)?;
    assert_eq!(paths.len(), 10);
    assert_eq!(paths[9].components(), &[0; 10]);
    assert_eq!(reader.position_bits(), 111);
    codes.insert(10, "110110001101");
    let bytes = bytes_from_codes(&codes);
    let mut paths = Vec::new();
    assert_eq!(
        read_field_paths(11, &mut BitReader::new(&bytes), &mut paths),
        Err(FieldPathProblem::DepthOutOfRange)
    );
    assert_eq!(paths.len(), 10);
    assert!(FieldPath::new(&[0; 10]).is_some());
    assert!(FieldPath::new(&[0; 11]).is_none());
    Ok(())
}

#[test]
fn field_path_operands_keep_each_native_selector_width_and_value() -> TestResult {
    for (bits, expected, expected_size_bits) in [
        ("1 11", 3, 3),
        ("01 1001", 9, 6),
        ("001 1001000011", 777, 13),
        ("0001 00000110010101110", 60000, 21),
        ("0000 0000011001010111000000000000000", 60000, 35),
    ] {
        for alignment_bits in 0..8 {
            let padding = "0".repeat(alignment_bits);
            let bytes = bytes_from_codes(&[&padding, bits]);
            let mut reader = BitReader::new(&bytes);
            reader.skip_bits(alignment_bits)?;
            let mut path = starting_path();
            apply_operation(
                Operation::PushOneLeftDeltaZeroRightNonZero,
                &mut path,
                &mut reader,
            )?;
            assert_eq!(
                path.to_field_path()?.components(),
                &[10, 20, 30, 40, expected]
            );
            assert_eq!(reader.position_bits(), alignment_bits + expected_size_bits);
        }
    }
    Ok(())
}

#[test]
fn push_counts_and_deltas_keep_the_native_ubitvar_selector_grammar() -> TestResult {
    for (delta_bits, expected, expected_size_bits) in [
        ("110100", 51, 12),
        ("110110 0101", 211, 16),
        ("001101 11010101", 2788, 20),
        ("010111 0101010101010000000000000000", 43730, 40),
    ] {
        let bytes = bytes_from_codes(&["000000", delta_bits]);
        let mut reader = BitReader::new(&bytes);
        let mut path = starting_path();
        apply_operation(Operation::PushN, &mut path, &mut reader)?;
        assert_eq!(path.to_field_path()?.components(), &[10, 20, 30, expected]);
        assert_eq!(reader.position_bits(), expected_size_bits);
    }
    Ok(())
}

#[test]
fn non_topological_operands_preserve_multibyte_signed_deltas() -> TestResult {
    let bytes = bytes_from_codes(&["1 10000001 01000000 1 00100001 01000000 0 0"]);
    let mut reader = BitReader::new(&bytes);
    let mut path = starting_path();
    path.path.components[..2].copy_from_slice(&[1000, 2000]);
    apply_operation(Operation::NonTopologicalComplex, &mut path, &mut reader)?;
    assert_eq!(path.to_field_path()?.components(), &[871, 2130, 30, 40]);
    assert_eq!(reader.position_bits(), 36);
    Ok(())
}

#[test]
fn incomplete_operands_are_rejected_at_every_native_operation() -> TestResult {
    for (fixture, (name, _, _)) in FIXTURES.iter().zip(NATIVE_OPERATIONS) {
        let bits: String = fixture
            .operands
            .chars()
            .filter(|value| !value.is_ascii_whitespace())
            .collect();
        if bits.is_empty() {
            continue;
        }
        let prefix = &bits[..bits.len() - 1];
        let alignment_bits = (8 - prefix.len() % 8) % 8;
        let padding = "0".repeat(alignment_bits);
        let bytes = bytes_from_codes(&[&padding, prefix]);
        let mut reader = BitReader::new(&bytes);
        reader.skip_bits(alignment_bits)?;
        assert!(
            apply_operation(fixture.operation, &mut starting_path(), &mut reader).is_err(),
            "{name}"
        );
    }
    Ok(())
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(4096))]

    #[test]
    fn random_bits_never_panic_and_respect_the_limit(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..64)) {
        let mut paths = Vec::new();
        let _ = read_field_paths(32, &mut BitReader::new(&bytes), &mut paths);
        proptest::prop_assert!(paths.len() <= 32);
        for path in &paths {
            proptest::prop_assert!(!path.components().is_empty() && path.components().len() <= MAX_DEPTH);
        }
    }
}
