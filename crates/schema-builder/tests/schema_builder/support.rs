use std::path::PathBuf;

use soular_schema_builder::{GameLibrary, LibraryImage};
use soular_test_support::{TestResult, game_is_required};

const VERSION_FILE: &str = "game/citadel/steam.inf";
const VERSION_KEY: &str = "ServerVersion=";

pub(crate) struct InstalledGame {
    pub(crate) root: PathBuf,
    pub(crate) game_version: Option<u32>,
}

impl InstalledGame {
    #[expect(
        clippy::print_stderr,
        reason = "a test says on the terminal which game libraries it skipped"
    )]
    pub(crate) fn find() -> TestResult<Option<Self>> {
        let root = soular_corpus::game_root();
        let complete = GameLibrary::SCHEMA
            .iter()
            .all(|library| root.join(library.relative_path()).is_file());
        if !complete {
            if game_is_required() {
                return Err(
                    format!("the game libraries are missing under {}", root.display()).into(),
                );
            }
            eprintln!("skipping: no game libraries under {}", root.display());
            return Ok(None);
        }
        let game_version = std::fs::read_to_string(root.join(VERSION_FILE))
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|line| line.trim().strip_prefix(VERSION_KEY)?.parse().ok())
            });
        Ok(Some(Self { root, game_version }))
    }

    pub(crate) fn image(&self, library: GameLibrary) -> TestResult<LibraryImage> {
        Ok(LibraryImage::open(
            &self.root.join(library.relative_path()),
        )?)
    }
}
