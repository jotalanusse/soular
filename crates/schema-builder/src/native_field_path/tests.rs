use soular_test_support::TestResult;
use soular_test_support::field_path_codes::NATIVE_OPERATIONS;

use super::*;

#[test]
fn native_weight_and_tie_rules_reconstruct_all_independent_codewords() -> TestResult {
    let mut weights = [0; OPERATION_COUNT];
    for (destination, (_, weight, _)) in weights.iter_mut().zip(NATIVE_OPERATIONS) {
        *destination = i32::try_from(weight)?;
    }
    let codes = codebook::build(&weights)?;
    for ((code_bits, code_size_bits), (name, _, expected)) in
        codes.into_iter().zip(NATIVE_OPERATIONS)
    {
        let actual: String = (0..code_size_bits)
            .map(|index| {
                if code_bits & (1 << index) == 0 {
                    '0'
                } else {
                    '1'
                }
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
    }
    weights[1] = 1;
    let changed = codebook::build(&weights)?;
    let different = changed
        .iter()
        .zip(NATIVE_OPERATIONS)
        .filter(|((code_bits, code_size_bits), (_, _, expected))| {
            usize::from(*code_size_bits) != expected.len()
                || expected
                    .bytes()
                    .enumerate()
                    .any(|(index, bit)| (code_bits >> index) & 1 != u32::from(bit - b'0'))
        })
        .count();
    assert_eq!(different, 39);
    assert!(matches!(
        codebook::build(&[i32::MAX; OPERATION_COUNT]),
        Err(NativeFieldPathError::InvalidWeights)
    ));
    Ok(())
}

#[test]
fn an_unrecognized_instruction_shape_does_not_select_a_native_role() -> TestResult {
    let family = Family::read()?;
    let mut reader = iced_x86::Decoder::with_ip(
        64,
        &[0x31, 0xc0, 0xc3],
        0x1000,
        iced_x86::DecoderOptions::NONE,
    );
    let instructions: Vec<_> = reader.iter().collect();
    assert!(
        family
            .role(family::fingerprint(Rva(0x1000), &instructions)?)
            .is_none()
    );
    Ok(())
}
