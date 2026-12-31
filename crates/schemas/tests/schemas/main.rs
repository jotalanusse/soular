mod accessors;
mod compiled_fixture;
#[expect(
    missing_docs,
    non_camel_case_types,
    non_upper_case_globals,
    reason = "generated fixture types retain Valve's names"
)]
pub mod fixture_types {
    include!(concat!(env!("OUT_DIR"), "/fixture-types.rs"));
}
#[expect(
    non_camel_case_types,
    non_snake_case,
    reason = "generated fixture views retain Valve's names"
)]
#[expect(
    dead_code,
    reason = "the generated table layout and verify tags serve the library's readers, which use the library's own"
)]
mod fixture_views {
    use soular_entities::LayoutFingerprint;
    use soular_schemas::verify;

    use super::ViewSetModule;

    pub(crate) const TABLES: &[u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fixture-tables.bin"));
    const VERIFY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fixture-verify.bin"));

    include!(concat!(env!("OUT_DIR"), "/fixture-views.rs"));
}
mod support;
mod typed_reads;

pub use fixture_views::*;
pub use soular_schemas::{
    Any, Array, CHandle, CStrongHandle, Color, Elements, Family, Level, Root, ValveString, Vector,
    ViewClass, ViewSetModule, class_markers, from_word, location,
};
