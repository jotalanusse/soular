mod build_script;
mod error;
mod families;
mod gameplay_render;
mod normalize;
mod render;
mod set_enum;
mod type_render;
mod valve_names;

pub use build_script::{
    GENERATED_MARKER, GENERATED_MARKER_WORD, watch_game_data, write_generated_rust,
    write_if_changed,
};
pub use error::{CodegenError, ProtoRenderProblem, TypeRenderProblem};
pub use families::protocol_message_ids;
pub(crate) use families::{MessageRow, message_rows};
pub use gameplay_render::render_gameplay;
pub(crate) use normalize::top_level_hashes;
pub use render::{ProtoSetSource, RenderedCode, render_proto_sets};
pub use set_enum::{SetEnum, render_set_enum, variant_name};
pub use type_render::{RenderedTypeSets, TypeSetSource, render_type_sets, rust_identifier};

#[cfg(test)]
pub(crate) fn compile_set(
    directory: &std::path::Path,
) -> Result<prost_types::FileDescriptorSet, protox::Error> {
    let root_file_names: Vec<String> = soular_definitions::ROOT_PROTO_FILES
        .iter()
        .map(|name| format!("{name}.proto"))
        .filter(|file_name| directory.join(file_name).exists())
        .collect();
    protox::compile(&root_file_names, [directory])
}
