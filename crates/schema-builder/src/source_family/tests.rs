use iced_x86::{Decoder, DecoderOptions};
use soular_test_support::TestResult;

use super::*;

fn digest(bytes: &[u8]) -> TestResult<Sha256> {
    let instructions: Vec<_> = Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE)
        .into_iter()
        .collect();
    assert!(
        instructions
            .iter()
            .all(|instruction| !instruction.is_invalid())
    );
    Ok(fingerprint(Rva(0x1000), &instructions)?)
}

#[test]
fn third_operand_immediates_registers_and_memory_offsets_are_distinct() -> TestResult {
    for (left, right) in [
        (&[0x6b, 0xca, 1][..], &[0x6b, 0xca, 2][..]),
        (&[0xc5, 0xf2, 0x58, 0xc2][..], &[0xc5, 0xf2, 0x58, 0xc3][..]),
        (
            &[0xc5, 0xf2, 0x58, 0x40, 8][..],
            &[0xc5, 0xf2, 0x58, 0x40, 16][..],
        ),
    ] {
        assert_ne!(digest(left)?, digest(right)?);
    }
    Ok(())
}

#[test]
fn thread_segment_overrides_are_distinct_but_lea_and_nop_decoration_is_irrelevant() -> TestResult {
    let fs = [0x64, 0x48, 0x8b, 4, 0x25, 0x58, 0, 0, 0];
    let gs = [0x65, 0x48, 0x8b, 4, 0x25, 0x58, 0, 0, 0];
    assert_ne!(digest(&fs)?, digest(&gs)?);
    assert_eq!(
        digest(&[0x64, 0x48, 0x8d, 1])?,
        digest(&[0x65, 0x48, 0x8d, 1])?
    );
    assert_eq!(
        digest(&[0x64, 0x0f, 0x1f, 0])?,
        digest(&[0x65, 0x0f, 0x1f, 0])?
    );
    Ok(())
}

#[test]
fn repetition_and_lock_modifiers_cannot_be_removed_without_changing_the_hash() -> TestResult {
    assert_ne!(digest(&[0xf3, 0xa4])?, digest(&[0xa4])?);
    assert_ne!(digest(&[0xf2, 0xa6])?, digest(&[0xa6])?);
    assert_ne!(digest(&[0xf0, 1, 1])?, digest(&[1, 1])?);
    assert_ne!(digest(&[0xf3, 0x64, 0xa4])?, digest(&[0xf3, 0x65, 0xa4])?);
    Ok(())
}

#[test]
fn evex_masks_broadcast_rounding_and_exceptions_are_canonicalized() -> TestResult {
    let mut decoder = Decoder::with_ip(
        64,
        &[0x62, 0xf1, 0x7c, 0x48, 0x58, 0xc1],
        0x1000,
        DecoderOptions::NONE,
    );
    let original = decoder.decode();
    assert!(!original.is_invalid());
    let original_hash = fingerprint(Rva(0x1000), &[original])?;
    let mut modified = original;
    modified.set_op_mask(Register::K1);
    assert_ne!(original_hash, fingerprint(Rva(0x1000), &[modified])?);
    modified.set_zeroing_masking(true);
    let masked = fingerprint(Rva(0x1000), &[modified])?;
    modified.set_zeroing_masking(false);
    assert_ne!(masked, fingerprint(Rva(0x1000), &[modified])?);
    modified = original;
    modified.set_is_broadcast(true);
    assert_ne!(original_hash, fingerprint(Rva(0x1000), &[modified])?);
    modified = original;
    modified.set_rounding_control(RoundingControl::RoundDown);
    assert_ne!(original_hash, fingerprint(Rva(0x1000), &[modified])?);
    modified = original;
    modified.set_suppress_all_exceptions(true);
    assert_ne!(original_hash, fingerprint(Rva(0x1000), &[modified])?);
    Ok(())
}
