use std::path::PathBuf;

use clap::{Args, Parser};
use soular_corpus::GAME_ROOT_VARIABLE;
use soular_ids::{GameVersion, MatchId};
use soular_jobs::{JobCount, JobsError, MemoryLimit, ResourceLimits};

use crate::error::{LibraryError, XtaskError};

const DEFAULT_VERSIONS_PER_BATCH: usize = 100;
const GAMEPLAY_ORACLE_VARIABLE: &str = "SOULAR_GAMEPLAY_ORACLE";

#[derive(Debug, Parser)]
#[command(
    name = "xtask",
    bin_name = "cargo xtask",
    version,
    about = "Maintenance tasks for soular",
    long_about = "Maintenance tasks for soular. Exit status: 0 success, 1 runtime error, 2 usage error, 3 a check found a problem, 130 interrupted."
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) subcommand: Subcommand,
}

#[derive(Debug, clap::Subcommand)]
pub(crate) enum Subcommand {
    #[command(
        subcommand,
        about = "Plan a desktop release and verify signed update packages"
    )]
    Release(crate::release::Command),
    #[command(about = "Run test suites with the local data they require")]
    Test(crate::test_command::TestArguments),
    #[command(
        subcommand,
        about = "Download or import verified replays as Zstandard 22 archives or raw test fixtures"
    )]
    Replay(crate::replay::ReplayCommand),
    #[command(subcommand, about = "Work on the versioned game data in stores/")]
    GameData(GameDataSubcommand),
    #[command(subcommand, about = "Check the repository's documentation")]
    Docs(DocsSubcommand),
    #[command(subcommand, about = "Check workspace conventions")]
    Conventions(ConventionsSubcommand),
}

#[derive(Debug, clap::Subcommand)]
pub(crate) enum ConventionsSubcommand {
    #[command(about = "Check Rust source, manifests and environment variables")]
    Check,
}

#[derive(Debug, clap::Subcommand)]
pub(crate) enum DocsSubcommand {
    #[command(about = "Check links, headings and paths in repository documentation")]
    Check {
        #[arg(
            long,
            value_name = "PATH",
            help = "Also check pages and navigation in a local wiki checkout"
        )]
        wiki: Option<PathBuf>,
    },
}

#[derive(Debug, clap::Subcommand)]
pub(crate) enum GameDataSubcommand {
    #[command(
        about = "Import versioned schemas, types and native message evidence from the library store into stores/"
    )]
    ImportReplay(ImportReplayArguments),
    #[command(
        about = "Refresh exact native descriptors, message bindings and field-path source evidence without running game libraries"
    )]
    RefreshSources(SourceImportArguments),
    #[command(
        about = "Build a game version's entity schema from its game libraries with Valve's builder, under Wine"
    )]
    BuildSchema(BuildSchemaArguments),
    #[command(
        about = "Download the game libraries of chosen game versions (default: the corpus) with DepotDownloader, one or two logins per game version; for many game versions, fetch-history with --depot-fetcher logs in twice per batch"
    )]
    FetchLibraries(FetchLibrariesArguments),
    #[command(
        about = "Download libraries oldest first using recorded Windows manifests. If any are missing, validate the SteamDB publication history against the tracker before downloading. Rerun to resume"
    )]
    FetchHistory(FetchHistoryArguments),
    #[command(
        about = "List newer tracker releases as TSV with game version, source revision, Windows, content and locale manifest IDs, commit Unix time and commit hash"
    )]
    PlanSync {
        #[command(flatten)]
        fork: ForkArguments,
        #[arg(long, value_parser = parse_game_version, help = "Last game version already synced, excluded from the plan")]
        after: GameVersion,
    },
    #[command(
        about = "Download the source libraries that imported game versions still lack, by the depot manifest recorded at import, with the depot fetcher; --check-only lists them without a login"
    )]
    CompleteLibraries(CompleteLibrariesArguments),
    #[command(
        about = "Archive gameplay source files from the Steam content depot; --check-only verifies the local archive without Steam"
    )]
    FetchAssets(FetchAssetsArguments),
    #[command(
        about = "Plan or extract the visual resources of each game version from verified Steam packages"
    )]
    ImportPresentation(ImportPresentationArguments),
    #[command(
        about = "Verify the presentation catalog of each game version and every payload it references"
    )]
    VerifyPresentation(VerifyPresentationArguments),
    #[command(about = "Reproduce the desktop artwork or publish a source-verified release")]
    ExportArtwork(ExportArtworkArguments),
    #[command(
        about = "Compare the desktop artwork with authored sources across supported game versions"
    )]
    VerifyArtwork {
        #[arg(
            long,
            help = "Verify an exported preview directory against the workspace sources"
        )]
        candidate: Option<PathBuf>,
        #[arg(
            long = "offline",
            conflicts_with = "candidate",
            help = "Check only the tracked release and its files, without source archives"
        )]
        is_offline: bool,
    },
    #[command(about = "Build gameplay catalogs from verified local game assets")]
    ImportGameplay(ImportGameplayArguments),
    #[command(about = "Export each game version's JSON inputs for the generated gameplay API")]
    ExportGameplay(ExportGameplayArguments),
    #[command(
        about = "Compare every VData file in a local VPK with the independent gameplay oracle"
    )]
    VerifyVdata(VerifyVdataArguments),
    #[command(about = "Verify stored replay and gameplay definitions, hashes, and references")]
    Verify,
    #[command(about = "Report unreferenced definitions and optionally remove them")]
    Gc {
        #[arg(long = "apply", help = "Remove the reported files")]
        is_applied: bool,
    },
    #[command(about = "Copy a game version's replay definitions or source files to a directory")]
    Checkout(CheckoutArguments),
    #[command(about = "Show what changed in stores/ between two game versions")]
    Diff(DiffArguments),
    #[command(
        about = "List supported and historical game versions with library and artwork availability"
    )]
    List,
    #[command(about = "Print the manifests recorded for one game version")]
    Show {
        #[arg(long, value_parser = parse_game_version, help = "Game version to print")]
        game_version: GameVersion,
    },
}

#[derive(Debug, Args)]
pub(crate) struct CompleteLibrariesArguments {
    #[arg(long, value_delimiter = ',', value_parser = parse_game_version, help = "Imported game versions to complete, comma separated. Default: every version in stores/")]
    pub(crate) game_versions: Vec<GameVersion>,
    #[arg(
        long = "check-only",
        help = "Report missing source inputs without running a download tool or logging in"
    )]
    pub(crate) is_check_only: bool,
    #[command(flatten)]
    pub(crate) steam_login: SteamLoginArguments,
    #[arg(
        long,
        env = "SOULAR_DEPOT_FETCHER",
        hide_env_values = true,
        required_unless_present = "is_check_only",
        help = "Installed depot-fetcher executable, outside the repository"
    )]
    pub(crate) depot_fetcher: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub(crate) struct FetchAssetsArguments {
    #[arg(
        long,
        help = "Text file with one game version and content manifest ID per line"
    )]
    pub(crate) content_manifests: PathBuf,
    #[arg(
        long = "check-only",
        help = "Check the archived files, digests and links without Steam"
    )]
    pub(crate) is_check_only: bool,
    #[command(flatten)]
    pub(crate) steam_login: SteamLoginArguments,
    #[arg(
        long,
        env = "SOULAR_DEPOT_FETCHER",
        hide_env_values = true,
        required_unless_present = "is_check_only",
        help = "Installed depot-fetcher executable, outside the repository"
    )]
    pub(crate) depot_fetcher: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub(crate) struct PresentationVersionArguments {
    #[arg(long, value_delimiter = ',', value_parser = parse_game_version, help = "Game versions, comma separated. Default: every supported game version")]
    pub(crate) game_versions: Vec<GameVersion>,
}

#[derive(Debug, Args)]
pub(crate) struct VerifyPresentationArguments {
    #[command(flatten)]
    pub(crate) versions: PresentationVersionArguments,
    #[command(flatten)]
    pub(crate) resources: ResourceArguments,
}

#[derive(Debug, Args)]
pub(crate) struct ImportPresentationArguments {
    #[command(flatten)]
    pub(crate) versions: PresentationVersionArguments,
    #[arg(
        long,
        help = "Directory with Steam listings/ and SHA-1-named files/. Default: stores/presentation"
    )]
    pub(crate) input: Option<PathBuf>,
    #[arg(
        long,
        env = GAME_ROOT_VARIABLE,
        hide_env_values = true,
        help = "Local installation to reuse when its file hash matches the official listing. Default: game/"
    )]
    pub(crate) game_root: Option<PathBuf>,
    #[arg(
        long,
        help = "Verified pairs of content and locale depot manifest IDs, one pair per line"
    )]
    pub(crate) locale_manifests: Option<PathBuf>,
    #[arg(
        long,
        value_name = "FILE",
        help = "Write a SHA-1-deduplicated depot-fetcher job without publishing catalogs"
    )]
    pub(crate) write_plan: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub(crate) struct ExportArtworkArguments {
    #[arg(long, value_parser = parse_game_version, help = "General artwork version. Defaults to the pin for reproduction or latest supported version for publication")]
    pub(crate) game_version: Option<GameVersion>,
    #[arg(
        long,
        value_name = "DIRECTORY",
        conflicts_with = "should_write_release",
        help = "Keep a verified preview in a new directory under an existing parent"
    )]
    pub(crate) output: Option<PathBuf>,
    #[arg(
        long = "write-release",
        help = "Publish all supported builds and replace the workspace artwork release"
    )]
    pub(crate) should_write_release: bool,
    #[arg(
        long,
        env = "SOULAR_SOURCE2_VIEWER",
        hide_env_values = true,
        default_value = "Source2Viewer-CLI",
        help = "Source 2 Viewer CLI executable"
    )]
    pub(crate) source2_viewer: PathBuf,
}

#[derive(Debug, Args)]
pub(crate) struct ImportGameplayArguments {
    #[arg(long, value_delimiter = ',', value_parser = parse_game_version, help = "Archived game versions, comma separated. Default: every archived version")]
    pub(crate) game_versions: Vec<GameVersion>,
    #[arg(long, help = "Catalog directory. Default: stores/")]
    pub(crate) output: Option<PathBuf>,
    #[arg(
        long,
        env = GAMEPLAY_ORACLE_VARIABLE,
        hide_env_values = true,
        help = "Independent GameplayOracle executable that every decoded value is compared with"
    )]
    pub(crate) gameplay_oracle: PathBuf,
}

#[derive(Debug, Args)]
pub(crate) struct ExportGameplayArguments {
    #[arg(long, value_delimiter = ',', value_parser = parse_game_version, help = "Cataloged game versions, comma separated. Default: every archived version")]
    pub(crate) game_versions: Vec<GameVersion>,
    #[arg(
        long,
        help = "Write the gameplay directory into this directory. Default: stores/"
    )]
    pub(crate) output: Option<PathBuf>,
    #[command(flatten)]
    pub(crate) resources: ResourceArguments,
}

#[derive(Debug, Args)]
pub(crate) struct VerifyVdataArguments {
    #[arg(long, help = "Local VPK directory index")]
    pub(crate) index: PathBuf,
    #[arg(
        long,
        env = GAMEPLAY_ORACLE_VARIABLE,
        hide_env_values = true,
        help = "Independent GameplayOracle executable"
    )]
    pub(crate) gameplay_oracle: PathBuf,
}

#[derive(Debug, Args)]
pub(crate) struct CheckoutArguments {
    #[arg(
        long = "libraries",
        help = "Copy archived DLLs in their original game paths"
    )]
    pub(crate) is_library_checkout: bool,
    #[arg(
        long = "assets",
        help = "Copy archived content and localized source packages in their original game paths"
    )]
    pub(crate) is_asset_checkout: bool,
    #[arg(long, value_parser = parse_game_version, help = "Game version to copy out")]
    pub(crate) game_version: GameVersion,
    #[arg(
        long,
        help = "Directory to copy into; an earlier checkout there is replaced, any other content is refused. Default: target/game-data/<game version>"
    )]
    pub(crate) output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub(crate) struct DiffArguments {
    #[arg(long, value_parser = parse_game_version, help = "Earlier game version")]
    pub(crate) from: GameVersion,
    #[arg(long, value_parser = parse_game_version, help = "Later game version")]
    pub(crate) to: GameVersion,
}

#[derive(Debug, Args)]
pub(crate) struct SourceImportArguments {
    #[arg(long, value_delimiter = ',', value_parser = parse_game_version, help = "Game versions to refresh, comma separated. Default: every version in stores/")]
    pub(crate) game_versions: Vec<GameVersion>,
    #[command(flatten)]
    pub(crate) resources: ResourceArguments,
}

#[derive(Debug, Args)]
pub(crate) struct ImportReplayArguments {
    #[arg(
        long,
        value_delimiter = ',',
        value_parser = parse_game_version,
        help = "Game versions to import, comma separated. Default: every game version in the library store from 6711 on"
    )]
    pub(crate) game_versions: Vec<GameVersion>,
    #[command(flatten)]
    pub(crate) resources: ResourceArguments,
}

/// The two resource controls every subcommand that does parallel work shares.
#[derive(Debug, Clone, Copy, Args)]
pub(crate) struct ResourceArguments {
    #[arg(
        long,
        env = soular_jobs::JOBS_VARIABLE,
        hide_env_values = true,
        value_name = "COUNT",
        allow_negative_numbers = true,
        help = "Jobs run at once, or a negative number of available threads to leave free [default: every available thread]"
    )]
    pub(crate) jobs: Option<JobCount>,
    #[arg(
        long,
        env = soular_jobs::MEMORY_LIMIT_VARIABLE,
        hide_env_values = true,
        value_name = "SIZE",
        help = "Memory the tasks running at once may be estimated to use: bytes with optional K, M, G or T suffix, or percentage of the available memory [default: memory available at the start]"
    )]
    pub(crate) memory_limit: Option<MemoryLimit>,
}

impl ResourceArguments {
    pub(crate) fn resolve(self) -> Result<ResourceLimits, JobsError> {
        ResourceLimits::resolve(self.jobs, self.memory_limit)
    }
}

#[derive(Debug, Args)]
pub(crate) struct BuildSchemaArguments {
    #[arg(
        long,
        required_unless_present = "game_version",
        conflicts_with = "game_version",
        help = "Game's root directory (holding game/bin/win64 and game/citadel), such as an install"
    )]
    pub(crate) game_root: Option<PathBuf>,
    #[arg(
        long,
        value_parser = parse_game_version,
        help = "Game version whose libraries are linked out of the library store instead of a game root; any stored version, also one before 6711"
    )]
    pub(crate) game_version: Option<GameVersion>,
    #[arg(long, help = "Directory the schema files are written to")]
    pub(crate) output: PathBuf,
    #[command(flatten)]
    pub(crate) resources: ResourceArguments,
}

#[derive(Debug, Args)]
pub(crate) struct FetchLibrariesArguments {
    #[command(flatten)]
    pub(crate) fork: ForkArguments,
    #[arg(
        long,
        value_delimiter = ',',
        value_parser = parse_game_version,
        help = "Game versions to fetch, comma separated. Default: every game version of the corpus"
    )]
    pub(crate) game_versions: Vec<GameVersion>,
    #[command(flatten)]
    pub(crate) steam_login: SteamLoginArguments,
}

#[derive(Debug, Args)]
pub(crate) struct ForkArguments {
    #[arg(long, help = "Local clone of GameTracking-Deadlock")]
    pub(crate) fork: PathBuf,
    #[arg(
        long,
        default_value = "origin/master",
        help = "Fork revision whose history is read"
    )]
    pub(crate) revision: String,
}

/// The login name every download subcommand reads; only a download requires it.
#[derive(Debug, Args)]
pub(crate) struct SteamLoginArguments {
    #[arg(
        long,
        env = "SOULAR_STEAM_USERNAME",
        hide_env_values = true,
        help = "Steam account whose saved login the download tool reuses; required to download"
    )]
    pub(crate) steam_username: Option<String>,
}

impl SteamLoginArguments {
    pub(crate) fn steam_username(&self) -> Result<&str, XtaskError> {
        self.steam_username
            .as_deref()
            .ok_or_else(|| LibraryError::SteamLoginRequired.into())
    }
}

#[derive(Debug, Args)]
pub(crate) struct FetchHistoryArguments {
    #[command(flatten)]
    pub(crate) fork: ForkArguments,
    #[arg(
        long,
        help = "Check against publication times for depot 1422452 even when all manifests are recorded. Missing manifests use research-output/steamdb/libraries.txt by default"
    )]
    pub(crate) steamdb_list: Option<PathBuf>,
    #[arg(long, value_parser = parse_game_version, help = "Oldest game version to fetch")]
    pub(crate) first: Option<GameVersion>,
    #[arg(long, value_parser = parse_game_version, help = "Newest game version to fetch")]
    pub(crate) last: Option<GameVersion>,
    #[arg(
        long = "check-only",
        help = "Only map and check the versions and print each one's manifest; download nothing"
    )]
    pub(crate) is_check_only: bool,
    #[arg(
        long,
        env = "SOULAR_DEPOT_FETCHER",
        hide_env_values = true,
        help = "Depot fetcher helper (outside the repository): with it, each batch of versions takes one Steam login for its listings and one for its downloads, instead of DepotDownloader's one or two per version"
    )]
    pub(crate) depot_fetcher: Option<PathBuf>,
    #[arg(
        long,
        default_value_t = DEFAULT_VERSIONS_PER_BATCH,
        help = "Versions per batch with --depot-fetcher"
    )]
    pub(crate) versions_per_batch: usize,
    #[command(flatten)]
    pub(crate) steam_login: SteamLoginArguments,
}

pub(crate) fn parse_game_version(text: &str) -> Result<GameVersion, String> {
    text.parse()
        .map(GameVersion)
        .map_err(|_| format!("{text} is not a game version (a build number, such as 6711)"))
}

pub(crate) fn parse_match_id(text: &str) -> Result<MatchId, String> {
    text.parse()
        .map(MatchId)
        .map_err(|_| format!("{text} is not a match id (a number)"))
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
        let mut pending = vec![Cli::command()];
        while let Some(command) = pending.pop() {
            assert_eq!(
                command.get_all_aliases().next(),
                None,
                "{}",
                command.get_name()
            );
            pending.extend(command.get_subcommands().cloned());
        }
    }

    #[test]
    fn the_help_names_the_command_people_type_and_its_version() {
        let usage = Cli::command().render_usage().to_string();
        assert!(usage.contains("cargo xtask"), "{usage}");
        let version = Cli::try_parse_from(["xtask", "--version"]);
        assert!(
            matches!(&version, Err(error) if error.kind() == clap::error::ErrorKind::DisplayVersion),
            "{version:?}"
        );
    }

    #[test]
    fn a_game_version_is_a_build_number() {
        assert_eq!(parse_game_version("6711"), Ok(GameVersion(6711)));
        assert!(parse_game_version("v6711").is_err());
    }

    #[test]
    fn a_gameplay_import_needs_the_oracle() -> TestResult {
        let command = [
            "xtask",
            "game-data",
            "import-gameplay",
            "--game-versions",
            "6861",
        ];
        let unchecked =
            ImportGameplayArguments::augment_args(clap::Command::new("import-gameplay"))
                .mut_arg("gameplay_oracle", |argument| argument.env(None))
                .try_get_matches_from(&command[2..]);
        assert!(
            matches!(&unchecked, Err(error) if error.kind() == clap::error::ErrorKind::MissingRequiredArgument),
            "{unchecked:?}"
        );
        let cli = Cli::try_parse_from(command.into_iter().chain(["--gameplay-oracle", "oracle"]))?;
        let Subcommand::GameData(GameDataSubcommand::ImportGameplay(arguments)) = cli.subcommand
        else {
            return Err("gameplay import command was not selected".into());
        };
        assert_eq!(arguments.gameplay_oracle, PathBuf::from("oracle"));
        Ok(())
    }

    #[test]
    fn no_help_shows_the_value_of_a_variable() {
        let mut pending = vec![Cli::command()];
        while let Some(command) = pending.pop() {
            for argument in command.get_arguments() {
                assert!(
                    argument.get_env().is_none() || argument.is_hide_env_values_set(),
                    "{} --{} shows its variable's value",
                    command.get_name(),
                    argument.get_id()
                );
            }
            pending.extend(command.get_subcommands().cloned());
        }
    }

    #[test]
    fn preview_and_publication_use_separate_artwork_destinations() -> TestResult {
        let export = ["xtask", "game-data", "export-artwork"];
        Cli::try_parse_from(export.into_iter().chain(["--write-release"]))?;
        Cli::try_parse_from(export.into_iter().chain(["--output", "preview"]))?;
        assert_eq!(
            Cli::try_parse_from(export.into_iter().chain([
                "--output",
                "preview",
                "--write-release"
            ]))
            .unwrap_err()
            .kind(),
            clap::error::ErrorKind::ArgumentConflict,
        );
        assert_eq!(
            Cli::try_parse_from([
                "xtask",
                "game-data",
                "verify-artwork",
                "--candidate",
                "preview",
                "--offline"
            ])
            .unwrap_err()
            .kind(),
            clap::error::ErrorKind::ArgumentConflict,
        );
        Ok(())
    }

    #[test]
    fn the_same_input_has_the_same_flag_everywhere() -> TestResult {
        let commands: [&[&str]; 8] = [
            &["import-replay", "--game-versions", "6711"],
            &[
                "fetch-assets",
                "--content-manifests",
                "pairs.txt",
                "--check-only",
            ],
            &["import-presentation", "--write-plan", "job.txt"],
            &["complete-libraries", "--depot-fetcher", "program"],
            &[
                "fetch-history",
                "--fork",
                "clone",
                "--depot-fetcher",
                "program",
            ],
            &["export-artwork", "--source2-viewer", "program"],
            &["import-gameplay", "--gameplay-oracle", "program"],
            &["export-gameplay", "--output", "directory"],
        ];
        for flags in commands {
            Cli::try_parse_from(["xtask", "game-data"].iter().chain(flags))?;
        }
        let programs = Cli::command();
        let game_data = programs
            .find_subcommand("game-data")
            .ok_or("no game-data subcommand")?;
        for (subcommand, argument, variable) in [
            (
                "import-gameplay",
                "gameplay_oracle",
                "SOULAR_GAMEPLAY_ORACLE",
            ),
            ("verify-vdata", "gameplay_oracle", "SOULAR_GAMEPLAY_ORACLE"),
            ("export-artwork", "source2_viewer", "SOULAR_SOURCE2_VIEWER"),
            ("import-presentation", "game_root", GAME_ROOT_VARIABLE),
        ] {
            let found = game_data
                .find_subcommand(subcommand)
                .and_then(|command| {
                    command
                        .get_arguments()
                        .find(|candidate| candidate.get_id() == argument)
                })
                .and_then(clap::Arg::get_env);
            assert_eq!(found, Some(std::ffi::OsStr::new(variable)), "{subcommand}");
        }
        Ok(())
    }

    #[test]
    fn every_command_that_does_parallel_work_takes_the_resource_limits() -> TestResult {
        let commands: [&[&str]; 5] = [
            &["import-replay"],
            &["refresh-sources"],
            &["verify-presentation"],
            &["export-gameplay"],
            &["build-schema", "--game-version", "6711", "--output", "out"],
        ];
        for command in commands {
            let cli = Cli::try_parse_from(["xtask", "game-data"].iter().chain(command).chain(&[
                "--jobs",
                "3",
                "--memory-limit",
                "1G",
            ]))?;
            let resources = match cli.subcommand {
                Subcommand::GameData(GameDataSubcommand::ImportReplay(arguments)) => {
                    arguments.resources
                }
                Subcommand::GameData(GameDataSubcommand::RefreshSources(arguments)) => {
                    arguments.resources
                }
                Subcommand::GameData(GameDataSubcommand::VerifyPresentation(arguments)) => {
                    arguments.resources
                }
                Subcommand::GameData(GameDataSubcommand::ExportGameplay(arguments)) => {
                    arguments.resources
                }
                Subcommand::GameData(GameDataSubcommand::BuildSchema(arguments)) => {
                    arguments.resources
                }
                Subcommand::Test(_)
                | Subcommand::Release(_)
                | Subcommand::Replay(_)
                | Subcommand::GameData(_)
                | Subcommand::Docs(_)
                | Subcommand::Conventions(_) => return Err("another subcommand was parsed".into()),
            };
            let limits = resources.resolve()?;
            assert_eq!(limits.job_count.get(), 3, "{command:?}");
            assert_eq!(limits.memory_limit_bytes, Some(1 << 30), "{command:?}");
        }
        Ok(())
    }

    #[test]
    fn check_only_needs_no_login_arguments() -> TestResult {
        let cli = Cli::try_parse_from([
            "xtask",
            "game-data",
            "complete-libraries",
            "--check-only",
            "--game-versions",
            "6711,6712",
        ])?;
        let Subcommand::GameData(GameDataSubcommand::CompleteLibraries(arguments)) = cli.subcommand
        else {
            return Err("source completion command was not selected".into());
        };
        assert!(arguments.is_check_only);
        assert_eq!(
            arguments.game_versions,
            [GameVersion(6711), GameVersion(6712)]
        );
        for subcommand in [
            ["fetch-assets", "--content-manifests", "pairs.txt"],
            ["fetch-history", "--fork", "clone"],
        ] {
            Cli::try_parse_from(
                ["xtask", "game-data"]
                    .into_iter()
                    .chain(subcommand)
                    .chain(["--check-only"]),
            )?;
        }
        Ok(())
    }
}
