use std::path::Path;

use soular_codegen::{ProtoSetSource, render_proto_sets, write_generated_rust};
use soular_definitions::{DataModule, MessageCatalog, ProtoSetModule, normalize};
use soular_ids::{GameVersion, Sha256};

const FIXTURE_DIRECTORY: &str = "../codegen/tests/codegen/fixture";
const FIXTURE_SETS: [(GameVersion, &str); 2] = [
    (GameVersion(99_901), "set-1"),
    (GameVersion(99_902), "set-2"),
];

pub(crate) fn generate(output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed={FIXTURE_DIRECTORY}");
    let mut sets = Vec::new();
    for (sha256_byte, (game_version, directory)) in (1..).zip(FIXTURE_SETS) {
        let directory = Path::new(FIXTURE_DIRECTORY).join(directory);
        let files = normalize(&protox::compile(
            ["demo.proto", "messages.proto", "netmessages.proto"],
            [&directory],
        )?);
        let catalog_text = std::fs::read_to_string(directory.join("catalog.json"))?;
        let catalog: MessageCatalog = serde_json::from_str(&catalog_text)?;
        sets.push(ProtoSetSource {
            module: ProtoSetModule {
                module: DataModule {
                    module_name: format!("v{game_version}"),
                    sha256: Sha256::from_bytes([sha256_byte; 32]),
                    game_versions: vec![game_version],
                },
                message_catalog_sha256: Sha256::from_content(catalog_text.as_bytes()),
            },
            files,
            catalog,
        });
    }
    let rendered = render_proto_sets(&sets)?;
    let fixture_directory = output.join("fixture");
    std::fs::create_dir_all(&fixture_directory)?;
    write_generated_rust(
        &fixture_directory.join(crate::SETS_FILE_NAME),
        &rendered.sets_source,
    )?;
    crate::prost_config()
        .out_dir(&fixture_directory)
        .compile_fds(rendered.shared)?;
    Ok(())
}
