use std::io::Write;

use soular_definitions::GameDataStore;
use soular_ids::GameVersion;
use soular_store::{ManifestKind, Stores};

use super::fetch_assets_command::invalid;
use crate::error::{FileError, GameDataError, XtaskError};
use crate::files::write_line;

pub(crate) fn show(
    store: &GameDataStore,
    build: GameVersion,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let mut result = serde_json::Map::new();
    for (name, kind) in [
        ("libraries", ManifestKind::Libraries),
        ("assets", ManifestKind::Assets),
        ("artwork", ManifestKind::Artwork),
        ("definitions", ManifestKind::Definitions),
    ] {
        let path = Stores::new(store.stores().root()).manifest(build, kind);
        if path.is_file() {
            let value: serde_json::Value =
                serde_json::from_slice(&crate::files::read_bytes(&path)?).map_err(|source| {
                    FileError::InvalidJson {
                        path: path.clone(),
                        source,
                    }
                })?;
            if value
                .get("game_version")
                .and_then(serde_json::Value::as_u64)
                != Some(u64::from(build.0))
            {
                return Err(invalid(&path, "conflicting build identity"));
            }
            result.insert(name.to_owned(), value);
        }
    }
    if result.is_empty() {
        return Err(GameDataError::UnknownGameVersion {
            game_version: build,
        }
        .into());
    }
    write_line(
        output,
        soular_definitions::canonical_json(&result)?.trim_end(),
    )
}
