#[cfg(test)]
mod catalog_qualification;
mod cli;
mod conventions_command;
mod depot_downloader;
mod depot_fetcher;
mod depot_manifest;
mod docs_command;
mod error;
#[cfg(test)]
mod field_path_qualification;
mod files;
mod fork;
mod game_data;
mod library_store;
#[cfg(test)]
mod native_layout_qualification;
#[cfg(test)]
mod native_message_qualification;
#[cfg(test)]
mod native_oracle_qualification;
mod paths;
mod qualification_inventory;
mod release;
mod replay;
mod schema_builder;
mod schema_import;
mod schema_messages;
mod test_command;

use std::io::Write;
use std::process::ExitCode;

use clap::Parser as _;
use soular_definitions::{ErrorChain, GameDataStore};

use crate::cli::{Cli, ConventionsSubcommand, DocsSubcommand, GameDataSubcommand, Subcommand};
use crate::error::{
    GameDataError, LibraryError, SchemaImportError, TestError, TestSelectionError, XtaskError,
};
use crate::game_data::GcMode;
use crate::library_store::LibraryStore;
use crate::paths::{workspace_root, workspace_stores};

const USAGE_ERROR_EXIT_CODE: u8 = 2;
const CHECK_FAILED_EXIT_CODE: u8 = 3;
const INTERRUPTED_EXIT_CODE: u8 = 130;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli, &mut std::io::stdout().lock(), &mut std::io::stderr()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report_error(&error);
            exit_code(&error)
        }
    }
}

fn run(cli: &Cli, output: &mut impl Write, progress: &mut impl Write) -> Result<(), XtaskError> {
    let workspace_root = workspace_root();
    let game_data = GameDataStore::new(workspace_stores().root());
    let libraries = LibraryStore::new(game_data.stores().root());
    let _store_lock = lock_for_subcommand(&cli.subcommand, &game_data)?;
    match &cli.subcommand {
        Subcommand::Release(command) => Ok(release::run(command, &workspace_root, output)?),
        Subcommand::Replay(command) => replay::run(command, output),
        Subcommand::Test(arguments) => test_command::run(arguments, output),
        Subcommand::Docs(DocsSubcommand::Check { wiki }) => {
            docs_command::check(&workspace_root, wiki.as_deref(), output)
        }
        Subcommand::Conventions(ConventionsSubcommand::Check) => {
            conventions_command::check(&workspace_root, output)
        }
        Subcommand::GameData(GameDataSubcommand::Verify) => game_data::verify(&game_data, output),
        Subcommand::GameData(GameDataSubcommand::Gc { is_applied }) => {
            let mode = if *is_applied {
                GcMode::Apply
            } else {
                GcMode::Report
            };
            game_data::remove_unreferenced(&game_data, mode, output)
        }
        Subcommand::GameData(GameDataSubcommand::Checkout(arguments)) => {
            game_data::checkout(&workspace_root, &game_data, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::Diff(arguments)) => {
            game_data::diff(&game_data, arguments.from, arguments.to, output)
        }
        Subcommand::GameData(GameDataSubcommand::List) => game_data::list(&game_data, output),
        Subcommand::GameData(GameDataSubcommand::Show { game_version }) => {
            game_data::show(&game_data, *game_version, output)
        }
        Subcommand::GameData(GameDataSubcommand::ImportReplay(arguments)) => {
            game_data::import_replay(&workspace_root, &game_data, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::RefreshSources(arguments)) => {
            game_data::refresh_sources(&game_data, &libraries, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::BuildSchema(arguments)) => {
            game_data::build_schema(&workspace_root, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::PlanSync { fork, after }) => {
            game_data::plan_sync(fork, *after, output)
        }
        Subcommand::GameData(GameDataSubcommand::FetchHistory(arguments)) => {
            game_data::fetch_history(&workspace_root, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::CompleteLibraries(arguments)) => {
            game_data::complete_libraries(
                &libraries,
                &game_data,
                &workspace_root,
                arguments,
                output,
            )
        }
        Subcommand::GameData(GameDataSubcommand::FetchAssets(arguments)) => {
            game_data::fetch_assets(&workspace_root, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::ImportPresentation(arguments)) => {
            game_data::import_presentation(&workspace_root, &game_data, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::VerifyPresentation(arguments)) => {
            game_data::verify_presentation(&workspace_root, &game_data, arguments, output)
                .map_err(XtaskError::into_check_failure)
        }
        Subcommand::GameData(GameDataSubcommand::VerifyArtwork {
            candidate,
            is_offline,
        }) => if *is_offline {
            game_data::verify_tracked_artwork(&workspace_root, output)
        } else {
            game_data::verify_artwork(&workspace_root, candidate.as_deref(), output)
        }
        .map_err(XtaskError::into_check_failure),
        Subcommand::GameData(GameDataSubcommand::ExportArtwork(arguments)) => {
            game_data::export_artwork(&workspace_root, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::ImportGameplay(arguments)) => {
            game_data::import_gameplay(&workspace_root, &game_data, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::ExportGameplay(arguments)) => {
            game_data::export_gameplay(&workspace_root, &game_data, arguments, progress)
        }
        Subcommand::GameData(GameDataSubcommand::VerifyVdata(arguments)) => {
            game_data::verify_vdata(arguments, output).map_err(XtaskError::into_check_failure)
        }
        Subcommand::GameData(GameDataSubcommand::FetchLibraries(arguments)) => {
            game_data::fetch_libraries(&workspace_root, arguments, progress)
        }
    }
}

fn lock_for_subcommand(
    subcommand: &Subcommand,
    game_data: &GameDataStore,
) -> Result<Option<std::fs::File>, XtaskError> {
    if matches!(
        subcommand,
        Subcommand::GameData(
            GameDataSubcommand::ImportReplay(_)
                | GameDataSubcommand::RefreshSources(_)
                | GameDataSubcommand::BuildSchema(_)
                | GameDataSubcommand::FetchLibraries(_)
                | GameDataSubcommand::FetchHistory(_)
                | GameDataSubcommand::CompleteLibraries(_)
                | GameDataSubcommand::Gc { .. }
        )
    ) {
        Ok(Some(game_data.stores().lock()?))
    } else {
        Ok(None)
    }
}

fn exit_code(error: &XtaskError) -> ExitCode {
    match error {
        XtaskError::Check(_)
        | XtaskError::Test(TestError::FailedTests { .. } | TestError::ReplayHashMismatch { .. })
        | XtaskError::Library(
            LibraryError::LibraryMismatch { .. }
            | LibraryError::LibrarySizeMismatch { .. }
            | LibraryError::InvalidLibraryManifest { .. }
            | LibraryError::UnreferencedLibrary { .. }
            | LibraryError::InvalidManifestRule { .. }
            | LibraryError::IncompleteSourceLibraries { .. },
        ) => ExitCode::from(CHECK_FAILED_EXIT_CODE),
        XtaskError::SchemaImport(SchemaImportError::NoGameRoot)
        | XtaskError::GameData(GameDataError::UnknownGameVersion { .. })
        | XtaskError::Library(
            LibraryError::SteamLoginRequired | LibraryError::DepotFetcherRequired,
        )
        | XtaskError::TestSelection(
            TestSelectionError::UnknownGameVersion { .. }
            | TestSelectionError::UnknownMatch { .. }
            | TestSelectionError::NoReplayCases
            | TestSelectionError::InvalidReplayFilters,
        ) => ExitCode::from(USAGE_ERROR_EXIT_CODE),
        XtaskError::Test(TestError::TestInterrupted) => ExitCode::from(INTERRUPTED_EXIT_CODE),
        XtaskError::File(_)
        | XtaskError::Program(_)
        | XtaskError::Test(
            TestError::TestCancellationHandler { .. }
            | TestError::UnknownTestSuite { .. }
            | TestError::UnknownPackage { .. }
            | TestError::StaleTestClassification { .. }
            | TestError::IgnoreMarkerMismatch { .. }
            | TestError::TestTimeout { .. }
            | TestError::ReplayScratchSpace { .. }
            | TestError::PrepareReplay { .. }
            | TestError::InvalidQualificationReport { .. },
        )
        | XtaskError::TestSelection(
            TestSelectionError::NoTestBinaries
            | TestSelectionError::NoSuiteTests { .. }
            | TestSelectionError::MissingSourceRebuildTest,
        )
        | XtaskError::GameData(
            GameDataError::NoGameVersions { .. }
            | GameDataError::CheckoutDirectoryNotEmpty { .. }
            | GameDataError::InvalidGameFile { .. }
            | GameDataError::InvalidInstalledVersion { .. }
            | GameDataError::SteamRunning { .. },
        )
        | XtaskError::Library(
            LibraryError::LibraryNotInManifest { .. }
            | LibraryError::MissingLibraries { .. }
            | LibraryError::MissingSourceLibrary { .. }
            | LibraryError::InvalidDepotManifest { .. }
            | LibraryError::NoForkCommit { .. }
            | LibraryError::DepotListingManifestMismatch { .. }
            | LibraryError::IncompleteLibraryFetch { .. }
            | LibraryError::InvalidSteamDbList { .. },
        )
        | XtaskError::SchemaImport(
            SchemaImportError::MissingStubExports { .. }
            | SchemaImportError::SchemaBuildFailed { .. }
            | SchemaImportError::InvalidSchemaMessage { .. }
            | SchemaImportError::UnknownSchemaSymbol { .. }
            | SchemaImportError::MissingSchemaSymbol { .. }
            | SchemaImportError::UnknownSchemaField { .. }
            | SchemaImportError::InvalidClassIds { .. }
            | SchemaImportError::CoordinateSettingsDisagree { .. }
            | SchemaImportError::InvalidNativeProtoSet { .. }
            | SchemaImportError::InvalidDescriptorOptions { .. }
            | SchemaImportError::InvalidNativeMessageSource { .. }
            | SchemaImportError::InvalidMessageCatalog { .. }
            | SchemaImportError::InvalidFieldPathSource { .. }
            | SchemaImportError::InvalidTypeSet { .. },
        )
        | XtaskError::InvalidObjectName(_)
        | XtaskError::SchemaBuilder(_)
        | XtaskError::Definitions(_)
        | XtaskError::Codegen(_)
        | XtaskError::StoreRead(_)
        | XtaskError::StoreWrite(_)
        | XtaskError::Release(_)
        | XtaskError::Replay(_)
        | XtaskError::Corpus(_)
        | XtaskError::Jobs(_) => ExitCode::FAILURE,
    }
}

fn report_error(error: &XtaskError) {
    let _ = writeln!(std::io::stderr().lock(), "error: {}", ErrorChain(error));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use soular_ids::{GameVersion, MatchId, Sha256};

    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;
    use crate::depot_manifest::Sha1;
    use crate::error::{CheckError, FileError};

    #[test]
    fn a_check_that_finds_a_problem_exits_with_3() {
        let path = PathBuf::from("checked");
        for error in [
            CheckError::Conventions { problem_count: 1 }.into(),
            CheckError::Docs { problem_count: 1 }.into(),
            CheckError::GameData { problem_count: 1 }.into(),
            XtaskError::from(GameDataError::InvalidGameFile {
                path: path.clone(),
                problem: "damaged".to_owned(),
            })
            .into_check_failure(),
            TestError::FailedTests {
                failed: vec!["soular-example example".to_owned()],
            }
            .into(),
            TestError::ReplayHashMismatch {
                path: path.clone(),
                expected_sha256: Sha256::from_content(b"expected"),
                found_sha256: Sha256::from_content(b"found"),
            }
            .into(),
            LibraryError::LibraryMismatch {
                path: path.clone(),
                expected_sha1: Sha1::from_content(b"expected"),
                found_sha1: Sha1::from_content(b"found"),
            }
            .into(),
            LibraryError::LibrarySizeMismatch {
                path: path.clone(),
                expected_size_bytes: 1,
                found_size_bytes: 2,
            }
            .into(),
            LibraryError::InvalidLibraryManifest { path: path.clone() }.into(),
            LibraryError::UnreferencedLibrary { path }.into(),
            LibraryError::InvalidManifestRule {
                mismatches: Vec::new(),
            }
            .into(),
            LibraryError::IncompleteSourceLibraries {
                game_versions: vec![GameVersion(1)],
            }
            .into(),
        ] {
            let error: XtaskError = error;
            assert_eq!(exit_code(&error), ExitCode::from(3), "{error}");
        }
    }

    #[test]
    fn a_usage_error_exits_with_2() {
        for error in [
            TestSelectionError::UnknownGameVersion {
                game_version: GameVersion(1),
            }
            .into(),
            TestSelectionError::UnknownMatch {
                match_id: MatchId(1),
            }
            .into(),
            TestSelectionError::NoReplayCases.into(),
            TestSelectionError::InvalidReplayFilters.into(),
            SchemaImportError::NoGameRoot.into(),
            GameDataError::UnknownGameVersion {
                game_version: GameVersion(1),
            }
            .into(),
            LibraryError::SteamLoginRequired.into(),
            LibraryError::DepotFetcherRequired.into(),
        ] {
            let error: XtaskError = error;
            assert_eq!(exit_code(&error), ExitCode::from(2), "{error}");
        }
    }

    #[test]
    fn game_data_progress_goes_to_standard_error_and_its_data_to_standard_output() -> TestResult {
        let directory = TemporaryDirectory::new("xtask-progress-stream")?;
        let versions = soular_definitions::VersionTable::from_directory(workspace_stores().root())?;
        let game_version = versions
            .entries()
            .keys()
            .next_back()
            .ok_or("no game version")?;
        let output = directory.path().join("checkout").display().to_string();
        let game_version = game_version.to_string();
        for (arguments, is_data) in [
            (vec!["game-data", "list"], true),
            (
                vec![
                    "game-data",
                    "checkout",
                    "--game-version",
                    &game_version,
                    "--output",
                    &output,
                ],
                false,
            ),
        ] {
            let cli =
                Cli::try_parse_from(std::iter::once("soular-xtask").chain(arguments.clone()))?;
            let (mut data, mut progress) = (Vec::new(), Vec::new());
            run(&cli, &mut data, &mut progress)?;
            assert_eq!(data.is_empty(), !is_data, "{arguments:?}");
            assert_eq!(progress.is_empty(), is_data, "{arguments:?}");
        }
        Ok(())
    }

    #[test]
    fn an_interrupted_run_exits_with_130() {
        assert_eq!(
            exit_code(&TestError::TestInterrupted.into()),
            ExitCode::from(130)
        );
    }

    #[test]
    fn a_runtime_error_exits_with_1() {
        for error in [
            LibraryError::IncompleteLibraryFetch {
                game_versions: vec![GameVersion(1)],
            }
            .into(),
            TestSelectionError::NoTestBinaries.into(),
            TestSelectionError::NoSuiteTests {
                suite: test_command::Suite::Logic,
            }
            .into(),
            TestSelectionError::MissingSourceRebuildTest.into(),
            GameDataError::InvalidGameFile {
                path: PathBuf::from("imported"),
                problem: "damaged".to_owned(),
            }
            .into(),
            FileError::FileUnreadable {
                path: PathBuf::from("unreadable"),
                source: std::io::Error::from(std::io::ErrorKind::NotFound),
            }
            .into(),
        ] {
            let error: XtaskError = error;
            assert_eq!(exit_code(&error), ExitCode::FAILURE, "{error}");
        }
    }
}
