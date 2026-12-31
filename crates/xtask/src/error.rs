use std::fmt;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::Arc;

use soular_codegen::CodegenError;
use soular_corpus::CorpusError;
use soular_definitions::DefinitionsError;
use soular_ids::{DepotManifestId, GameVersion, MatchId, Sha256};
use soular_schema_builder::{GameLibrary, Import, SchemaBuilderError};

use crate::depot_manifest::Sha1;
use crate::test_command::Suite;

#[derive(Debug, thiserror::Error)]
pub(crate) enum XtaskError {
    #[error(transparent)]
    Release(#[from] crate::release::CommandError),
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Program(#[from] ProgramError),
    #[error(transparent)]
    Check(#[from] CheckError),
    #[error(transparent)]
    Test(#[from] TestError),
    #[error(transparent)]
    TestSelection(#[from] TestSelectionError),
    #[error(transparent)]
    GameData(#[from] GameDataError),
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    SchemaImport(#[from] SchemaImportError),
    #[error(transparent)]
    InvalidObjectName(#[from] soular_store::InvalidObjectName),
    #[error(transparent)]
    SchemaBuilder(#[from] SchemaBuilderError),
    #[error(transparent)]
    Definitions(#[from] DefinitionsError),
    #[error(transparent)]
    Codegen(#[from] CodegenError),
    #[error(transparent)]
    StoreRead(#[from] soular_store::ReadError),
    #[error(transparent)]
    StoreWrite(#[from] soular_store::WriteError),
    #[error(transparent)]
    Corpus(#[from] CorpusError),
    #[error(transparent)]
    Replay(#[from] crate::replay::ReplayError),
    #[error("cannot read the job count or the memory limit")]
    Jobs(#[from] soular_jobs::JobsError),
}

impl XtaskError {
    pub(crate) fn into_check_failure(self) -> Self {
        if let Self::GameData(GameDataError::InvalidGameFile { path, problem }) = self {
            CheckError::GameFile { path, problem }.into()
        } else {
            self
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum FileError {
    #[error("cannot read {path}")]
    FileUnreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot write {path}")]
    FileUnwritable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} is not valid JSON of the expected shape")]
    InvalidJson {
        path: PathBuf,
        source: serde_json::Error,
    },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ProgramError {
    #[error("cannot run {program}")]
    ProgramUnavailable {
        program: String,
        source: std::io::Error,
    },
    #[error("{program} failed ({status})")]
    ProgramFailed { program: String, status: ExitStatus },
    #[error("{program} failed ({status}); captured output is in {path}")]
    CapturedProgramFailed {
        program: String,
        status: ExitStatus,
        path: PathBuf,
    },
    #[error("the output of {program} is not valid JSON of the expected shape")]
    InvalidProgramOutput {
        program: &'static str,
        source: serde_json::Error,
    },
    #[error("cannot run git in {repository}")]
    GitUnavailable {
        repository: PathBuf,
        source: std::io::Error,
    },
    #[error("git {} failed in {repository} ({status}): {standard_error}", arguments.join(" "))]
    GitFailed {
        repository: PathBuf,
        arguments: Vec<String>,
        status: ExitStatus,
        standard_error: String,
    },
    #[error("{path} is missing; install {tool} there or set {variable}")]
    MissingTool {
        tool: &'static str,
        path: PathBuf,
        variable: &'static str,
    },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CheckError {
    #[error("the conventions check found {problem_count} problems")]
    Conventions { problem_count: usize },
    #[error("the docs have {problem_count} problems")]
    Docs { problem_count: usize },
    #[error("stores/definitions/ has {problem_count} problems")]
    GameData { problem_count: usize },
    #[error("{path}: {problem}")]
    GameFile { path: PathBuf, problem: String },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TestError {
    #[error(
        "preparing the selected replays in {path} needs {required_bytes} bytes, only {available_bytes} available. Free space or select fewer replays with --match-ids or --game-versions"
    )]
    ReplayScratchSpace {
        path: PathBuf,
        required_bytes: u64,
        available_bytes: u64,
    },
    #[error("cannot prepare {path} in {directory}")]
    PrepareReplay {
        path: PathBuf,
        directory: PathBuf,
        source: std::io::Error,
    },
    #[error("test run interrupted")]
    TestInterrupted,
    #[error("cannot install the test cancellation handler")]
    TestCancellationHandler { source: Arc<ctrlc::Error> },
    #[error("cannot classify test {test_name} of {package}")]
    UnknownTestSuite { package: String, test_name: String },
    #[error("workspace package {package} has no test classification")]
    UnknownPackage { package: String },
    #[error(
        "the test classification names tests that no built binary has: {}",
        patterns.join("; ")
    )]
    StaleTestClassification { patterns: Vec<String> },
    #[error(
        "these tests are ignored or marked full-only in the test classification, but not both: {}",
        tests.join("; ")
    )]
    IgnoreMarkerMismatch { tests: Vec<String> },
    #[error("{program} exceeded its {timeout_seconds} second timeout")]
    TestTimeout {
        program: String,
        timeout_seconds: u64,
    },
    #[error("{} test binaries or checks failed: {}", failed.len(), failed.join("; "))]
    FailedTests { failed: Vec<String> },
    #[error("qualification report {path} is invalid: {problem}")]
    InvalidQualificationReport {
        path: PathBuf,
        problem: &'static str,
    },
    #[error("{path} has SHA-256 {found_sha256}, the replay manifest says {expected_sha256}")]
    ReplayHashMismatch {
        path: PathBuf,
        expected_sha256: Sha256,
        found_sha256: Sha256,
    },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TestSelectionError {
    #[error("no corpus replay has game version {game_version}")]
    UnknownGameVersion { game_version: GameVersion },
    #[error("no corpus replay has match id {match_id}")]
    UnknownMatch { match_id: MatchId },
    #[error("no corpus replay has both a selected game version and a selected match id")]
    NoReplayCases,
    #[error("the logic suite reads no replays, so --version and --match select nothing")]
    InvalidReplayFilters,
    #[error("the build has no test binaries")]
    NoTestBinaries,
    #[error("the {} suite has no test to run", suite.name())]
    NoSuiteTests { suite: Suite },
    #[error(
        "the full production suite needs the source-library rebuild test, and no binary lists it"
    )]
    MissingSourceRebuildTest,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum GameDataError {
    #[error("game version {game_version} is not in stores/definitions/")]
    UnknownGameVersion { game_version: GameVersion },
    #[error("there are no {selection}")]
    NoGameVersions { selection: &'static str },
    #[error(
        "{path} holds files that are not a game-data checkout; choose a new or empty directory"
    )]
    CheckoutDirectoryNotEmpty { path: PathBuf },
    #[error("{path}: {problem}")]
    InvalidGameFile { path: PathBuf, problem: String },
    #[error("{path} must identify exactly one positive ServerVersion")]
    InvalidInstalledVersion { path: PathBuf },
    #[error(
        "a Steam process is running ({process_name}); close Steam before working with the game files"
    )]
    SteamRunning { process_name: String },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum LibraryError {
    #[error("{path} has inconsistent library metadata or depot provenance")]
    InvalidLibraryManifest { path: PathBuf },
    #[error("{path} is not referenced by a library manifest")]
    UnreferencedLibrary { path: PathBuf },
    #[error("{path} has {found_size_bytes} bytes, the depot manifest says {expected_size_bytes}")]
    LibrarySizeMismatch {
        path: PathBuf,
        expected_size_bytes: u64,
        found_size_bytes: u64,
    },
    #[error("{path} has SHA-1 {found_sha1}, the depot manifest says {expected_sha1}")]
    LibraryMismatch {
        path: PathBuf,
        expected_sha1: Sha1,
        found_sha1: Sha1,
    },
    #[error("{path} does not list {library}")]
    LibraryNotInManifest { path: PathBuf, library: GameLibrary },
    #[error(
        "the game libraries of {game_version} are not in {directory}; run fetch-libraries first"
    )]
    MissingLibraries {
        game_version: GameVersion,
        directory: PathBuf,
    },
    #[error("game version {game_version} lacks required source library {library}")]
    MissingSourceLibrary {
        game_version: GameVersion,
        library: GameLibrary,
    },
    #[error("the fork's depot manifest of game version {game_version} cannot be read")]
    InvalidDepotManifest { game_version: GameVersion },
    #[error("the fork has no commit for game version {game_version}")]
    NoForkCommit { game_version: GameVersion },
    #[error(
        "{path} identifies depot manifest {found_manifest_id}, expected {expected_manifest_id}"
    )]
    DepotListingManifestMismatch {
        path: PathBuf,
        expected_manifest_id: DepotManifestId,
        found_manifest_id: DepotManifestId,
    },
    #[error("source libraries remain unavailable for game versions {game_versions:?}")]
    IncompleteLibraryFetch { game_versions: Vec<GameVersion> },
    #[error("game versions {game_versions:?} have incomplete source libraries")]
    IncompleteSourceLibraries { game_versions: Vec<GameVersion> },
    #[error(
        "the manifest rule disagrees with the fork's recorded manifests, so nothing was downloaded: {}",
        mismatches.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
    )]
    InvalidManifestRule { mismatches: Vec<ManifestMismatch> },
    #[error(
        "{path} has no SteamDB manifest line (`<day> <month> <year> – <hh:mm:ss> UTC … <manifest id>`)"
    )]
    InvalidSteamDbList { path: PathBuf },
    #[error("the saved Steam login name is required for downloading")]
    SteamLoginRequired,
    #[error("the installed depot-fetcher executable is required for downloading")]
    DepotFetcherRequired,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SchemaImportError {
    #[error("build-schema needs --game-root or --game-version")]
    NoGameRoot,
    #[error(
        "the Steam stub ({exports_path}) lacks imports of the game libraries: {}",
        import_list(missing)
    )]
    MissingStubExports {
        exports_path: PathBuf,
        missing: Vec<Import>,
    },
    #[error("the schema builder failed ({status}); see {log_path}")]
    SchemaBuildFailed {
        status: ExitStatus,
        log_path: PathBuf,
    },
    #[error("the {message} of {path} cannot be decoded")]
    InvalidSchemaMessage {
        path: PathBuf,
        message: SchemaMessage,
        source: prost::DecodeError,
    },
    #[error("the send tables of {path} name symbol {index}, which they do not have")]
    UnknownSchemaSymbol { path: PathBuf, index: i32 },
    #[error("the send tables of {path} leave out a symbol they must name")]
    MissingSchemaSymbol { path: PathBuf },
    #[error("the send tables of {path} name field {index}, which they do not have")]
    UnknownSchemaField { path: PathBuf, index: i32 },
    #[error("the class ids of {path} are not 0 to the class count")]
    InvalidClassIds { path: PathBuf },
    #[error(
        "game version {game_version}: its proto set declares ProtoCoordSizeParams_t ({has_declared_coordinates}) and its built send tables carry coordinate parameters ({has_built_coordinates}), which must agree"
    )]
    CoordinateSettingsDisagree {
        game_version: GameVersion,
        has_declared_coordinates: bool,
        has_built_coordinates: bool,
    },
    #[error("the native descriptor records of game version {game_version} cannot be qualified")]
    InvalidNativeProtoSet {
        game_version: GameVersion,
        source: soular_schema_builder::NativeProtoError,
    },
    #[error("the descriptor options of game version {game_version} cannot be indexed")]
    InvalidDescriptorOptions {
        game_version: GameVersion,
        source: soular_definitions::DescriptorOptionsError,
    },
    #[error("the native message source of game version {game_version} is unsupported")]
    InvalidNativeMessageSource {
        game_version: GameVersion,
        source: soular_schema_builder::NativeMessageError,
    },
    #[error("the message catalog of game version {game_version} is contradictory")]
    InvalidMessageCatalog {
        game_version: GameVersion,
        source: soular_definitions::MessageCatalogError,
    },
    #[error("the field path source of game version {game_version} is unsupported")]
    InvalidFieldPathSource {
        game_version: GameVersion,
        source: soular_schema_builder::NativeFieldPathError,
    },
    #[error("the types the game libraries of {game_version} register cannot be read")]
    InvalidTypeSet {
        game_version: GameVersion,
        source: DefinitionsError,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SchemaMessage {
    SendTables,
    FlattenedSerializer,
    ClassInfo,
}

impl fmt::Display for SchemaMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SendTables => "CDemoSendTables",
            Self::FlattenedSerializer => "CSVCMsg_FlattenedSerializer",
            Self::ClassInfo => "CDemoClassInfo",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestMismatch {
    pub(crate) game_version: GameVersion,
    pub(crate) fork_manifest_id: DepotManifestId,
    pub(crate) mapped_manifest_id: Option<DepotManifestId>,
}

impl fmt::Display for ManifestMismatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: fork {}, mapped {}",
            self.game_version,
            self.fork_manifest_id,
            self.mapped_manifest_id
                .map_or_else(|| "none".to_owned(), |id| id.to_string())
        )
    }
}

fn import_list(imports: &[Import]) -> String {
    imports
        .iter()
        .map(|import| format!("{} {}", import.library_name, import.name))
        .collect::<Vec<_>>()
        .join(", ")
}
