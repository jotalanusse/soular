use std::path::{Path, PathBuf};

pub(crate) use soular_corpus::{game_root, workspace_root};
pub(crate) use soular_definitions::workspace_stores;

pub(crate) const CRATES_DIRECTORY: &str = "crates";
pub(crate) const PACKAGE_PREFIX: &str = "soular-";
pub(crate) const STEAM_INFO: &str = "game/citadel/steam.inf";
pub(crate) const STEAMDB_LIST_FILE_NAME: &str = "research-output/steamdb/libraries.txt";
pub(crate) const LIBRARY_STAGING_DIRECTORY: &str = "target/xtask/libraries/downloads";
pub(crate) const LINKED_LIBRARIES_DIRECTORY: &str = "target/xtask/libraries/linked";
pub(crate) const SCHEMA_BUILD_DIRECTORY: &str = "target/xtask/schemas";
pub(crate) const FETCHER_WORK_DIRECTORY: &str = "target/xtask/libraries/fetcher";
pub(crate) const CHECKOUT_DIRECTORY: &str = "target/game-data";

pub(crate) fn corpus_manifest_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(soular_corpus::MANIFEST_PATH)
}
