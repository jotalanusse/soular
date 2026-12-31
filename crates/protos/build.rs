#[cfg(feature = "fixture")]
mod fixture_build;

use std::path::PathBuf;

use soular_codegen::{ProtoSetSource, render_proto_sets, watch_game_data, write_generated_rust};
use soular_definitions::{
    DataKind, ExtractedProtoSet, GameData, MessageCatalog, NamedKind, normalize, workspace_stores,
};

const SHARED_TYPES_FILE_NAME: &str = "shared.rs";
const SETS_FILE_NAME: &str = "sets.rs";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stores = workspace_stores();
    watch_game_data(
        &stores,
        &[
            DataKind::ProtoSet.into(),
            NamedKind::ProtoDescriptor.into(),
            DataKind::MessageCatalog.into(),
        ],
    );
    let game_data = GameData::from_directory(stores.root())?;
    let mut sets = Vec::new();
    for module in game_data.proto_sets {
        let files = normalize(
            &ExtractedProtoSet::from_store(&game_data.store, &module.module.sha256)?
                .descriptor_set()?,
        );
        let catalog = game_data.store.read_json::<MessageCatalog>(
            DataKind::MessageCatalog,
            &module.message_catalog_sha256,
        )?;
        sets.push(ProtoSetSource {
            module,
            files,
            catalog,
        });
    }
    let rendered = render_proto_sets(&sets)?;
    let output_directory = PathBuf::from(std::env::var("OUT_DIR")?);
    write_generated_rust(
        &output_directory.join(SETS_FILE_NAME),
        &rendered.sets_source,
    )?;
    prost_config().compile_fds(rendered.shared)?;
    #[cfg(feature = "fixture")]
    fixture_build::generate(&output_directory)?;
    Ok(())
}

fn prost_config() -> prost_build::Config {
    let mut config = prost_build::Config::new();
    config
        .type_attribute(
            ".",
            "#[cfg_attr(feature = \"serde\", derive(serde::Serialize))]",
        )
        .include_file(SHARED_TYPES_FILE_NAME);
    config
}
