use iced_x86::{Decoder, DecoderOptions};

use super::{Rva, constructor_defaults};

#[test]
fn a_default_requires_an_unambiguous_store_to_the_reflected_field() {
    let mut body = vec![
        0x48, 0x8d, 0x05, 0xf9, 0, 0, 0, 0x48, 0x89, 0x01, 0xc7, 0x41, 0x10, 0, 0, 0x7a, 0x44,
    ];
    let read = |bytes: &[u8], table, offset| {
        let code: Vec<_> = Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE)
            .into_iter()
            .collect();
        constructor_defaults(&code, Rva(table), &[offset])
    };
    assert_eq!(read(&body, 0x1100, 16), Some([1000_f32.to_bits()]));
    assert_eq!(read(&body, 0x1200, 16), None);
    assert_eq!(read(&body, 0x1100, 20), None);
    body.extend_from_slice(&[0x89, 0x41, 0x12]);
    assert_eq!(read(&body, 0x1100, 16), None);
}
