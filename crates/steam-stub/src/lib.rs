#[expect(
    unsafe_code,
    reason = "exporting unmangled symbols is an unsafe attribute"
)]
mod exports {
    include!(concat!(env!("OUT_DIR"), "/exports.rs"));
}

/// The marker the schema builder looks up to tell this library from Valve's.
#[expect(
    unsafe_code,
    reason = "exporting unmangled symbols is an unsafe attribute"
)]
#[unsafe(no_mangle)]
pub static soular_stub_marker: [u8; 27] = *b"soular stub: no Steam code\0";
