use iced_x86::{Decoder, DecoderOptions};

use soular_test_support::TestResult;

use super::*;

fn push_call(bytes: &mut Vec<u8>, target: u32) -> TestResult {
    let next = 0x1000 + u32::try_from(bytes.len())? + 5;
    let relative = i32::try_from(i64::from(target) - i64::from(next))?;
    bytes.push(0xe8);
    bytes.extend_from_slice(&relative.to_le_bytes());
    Ok(())
}

fn consumer_instructions(parsers: &[u32]) -> TestResult<Vec<Instruction>> {
    let mut bytes = vec![
        0x48, 0x89, 0xcf, 0x80, 0x39, 0, 0xc6, 1, 1, 0x48, 0x8b, 0x47, 0x20, 0x48, 0x63, 0x77, 0x28,
    ];
    push_call(&mut bytes, 0x1000)?;
    for parser in parsers {
        bytes.extend_from_slice(&[0x8b, 0x57, 4, 0x48, 0x8b, 0x4f, 8]);
        push_call(&mut bytes, *parser)?;
    }
    bytes.push(0xc3);
    Ok(Decoder::with_ip(64, &bytes, 0x1000, DecoderOptions::NONE)
        .into_iter()
        .collect())
}

#[test]
fn contradictory_decoded_consumers_are_refused_instead_of_selecting_the_first() -> TestResult {
    let instructions = consumer_instructions(&[0x2000, 0x3000])?;
    let consumers = recognize_consumers(Rva(0x1000), &instructions);
    assert_eq!(consumers.len(), 2);
    assert_eq!(
        qualify_consumer_identities(
            consumers
                .iter()
                .map(|consumer| (consumer.function.0, consumer.parser.0)),
        ),
        Err(NativeProtoProblem::AmbiguousConsumers { candidate_count: 2 })
    );
    Ok(())
}

#[test]
fn equivalent_decoded_consumers_retain_both_witnesses() -> TestResult {
    let instructions = consumer_instructions(&[0x2000, 0x2000])?;
    let consumers = recognize_consumers(Rva(0x1000), &instructions);
    assert_eq!(consumers.len(), 2);
    qualify_consumer_identities(
        consumers
            .iter()
            .map(|consumer| (consumer.function.0, consumer.parser.0)),
    )?;
    assert_ne!(consumers[0].call, consumers[1].call);
    Ok(())
}

#[test]
fn a_call_clobbered_table_argument_does_not_qualify_a_consumer() -> TestResult {
    let mut instructions = consumer_instructions(&[0x2000])?;
    for instruction in &mut instructions {
        instruction.set_ip(instruction.ip() + 5);
    }
    let mut bytes = Vec::new();
    push_call(&mut bytes, 0x4000)?;
    let mut clobber = Decoder::with_ip(64, &bytes, 0x1000, DecoderOptions::NONE)
        .into_iter()
        .collect::<Vec<_>>();
    clobber.append(&mut instructions);
    assert_eq!(recognize_consumers(Rva(0x1000), &clobber).len(), 0);
    Ok(())
}
