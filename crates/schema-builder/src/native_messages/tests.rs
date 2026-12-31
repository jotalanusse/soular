use iced_x86::{Decoder, DecoderOptions, Instruction};

use super::{factory, getters, payload};
use crate::image::Rva;

fn decode(bytes: &[u8]) -> Vec<Instruction> {
    Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

#[test]
fn registration_arguments_cannot_cross_calls_or_branch_entries() {
    let prefix = [0xba, 0x38, 1, 0, 0, 0x4c, 0x8d, 5, 0xf4, 0x0f, 0, 0];
    let call = [0xff, 0x90, 0xa0, 0, 0, 0];
    let mut bytes = prefix.to_vec();
    bytes.extend(call);
    let registrations = getters::registrations(Rva(0x1000), &decode(&bytes));
    assert_eq!(registrations.len(), 1);
    assert_eq!(registrations[0].message_id, 312);
    assert_eq!(registrations[0].factory_rva, 0x2000);

    let mut bytes = prefix.to_vec();
    bytes.extend([0xe8, 0, 0, 0, 0]);
    bytes.extend(call);
    assert_eq!(
        getters::registrations(Rva(0x1000), &decode(&bytes)).len(),
        0
    );

    let mut bytes = vec![0x74, 12];
    bytes.extend(prefix);
    bytes.extend(call);
    assert_eq!(
        getters::registrations(Rva(0x1000), &decode(&bytes)).len(),
        0
    );
}

fn factory_bytes() -> Vec<u8> {
    vec![
        0xe8, 0, 0, 0, 0, 0x48, 0x89, 0xc7, 0x48, 0x8d, 5, 0xf1, 0x0f, 0, 0, 0x48, 0x89, 7, 0x48,
        0x8d, 5, 0xff, 0x0f, 0, 0, 0x48, 0x89, 0x47, 0x30, 0x48, 0x89, 0xf8, 0xc3,
    ]
}

#[test]
fn the_returned_factory_object_must_receive_both_exact_vtables() {
    let bytes = factory_bytes();
    let qualified =
        |bytes: &[u8]| factory::returns_wrapper(&decode(bytes), Rva(0x2000), Rva(0x2018), 48);
    assert!(qualified(&bytes));
    assert!(!factory::returns_wrapper(
        &decode(&bytes),
        Rva(0x2018),
        Rva(0x2000),
        48
    ));
    let mut changed = bytes.clone();
    changed[27] = 0x38;
    assert!(!qualified(&changed));
    let mut changed = bytes;
    changed.splice(28..28, [0xe8, 0, 0, 0, 0]);
    assert!(!qualified(&changed));
}

#[test]
fn a_factory_branch_that_returns_an_unconstructed_object_is_refused() {
    let mut bytes = factory_bytes();
    bytes.splice(8..8, [0x74, 20]);
    assert!(!factory::returns_wrapper(
        &decode(&bytes),
        Rva(0x2002),
        Rva(0x201a),
        48
    ));
}

#[test]
fn the_proto_getter_preserves_null_and_the_exact_secondary_offset() {
    let bytes = [
        0x31, 0xd2, 0x48, 0x8d, 0x41, 0x30, 0x48, 0x85, 0xc9, 0x48, 0x0f, 0x44, 0xc2, 0xc3,
    ];
    assert!(payload::proto_offset(&decode(&bytes), 48));
    assert!(!payload::proto_offset(&decode(&bytes), 56));
    let mut changed = bytes;
    changed[12] = 0xc1;
    assert!(!payload::proto_offset(&decode(&changed), 48));
}
