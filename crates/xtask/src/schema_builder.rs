use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use soular_definitions::BUILD_LOG_FILE_NAME;
use soular_jobs::ResourceLimits;
use soular_schema_builder::{STEAM_LIBRARY_NAMES, missing_stub_exports};

use crate::error::{FileError, GameDataError, ProgramError, SchemaImportError, XtaskError};
use crate::files::create_directory;

pub(crate) const WINDOWS_TARGET: &str = "x86_64-pc-windows-gnullvm";
const LINKER_NAME: &str = "x86_64-w64-mingw32-clang";
const LLVM_MINGW_VARIABLE: &str = "SOULAR_LLVM_MINGW";
const DEFAULT_LLVM_MINGW: &str = ".local/share/soular/tools/llvm-mingw";
const BUILDER_PACKAGE: &str = "soular-schema-builder";
const STUB_PACKAGE: &str = "soular-steam-stub";
const BUILDER_EXECUTABLE: &str = "soular-schema-builder.exe";
const STUB_LIBRARY: &str = "soular_steam_stub.dll";
const STUB_EXPORTS_PATH: &str = "crates/steam-stub/exports.txt";
const WORK_DIRECTORY: &str = "target/xtask/schema-builder";
const TARGET_DIRECTORY_VARIABLE: &str = "CARGO_TARGET_DIR";
const DEFAULT_TARGET_DIRECTORY: &str = "target";
const STUB_DIRECTORY_NAME: &str = "stubs";
const WINE_PREFIX_DIRECTORY_NAME: &str = "wine-prefix";
const STEAM_PROCESS_NAME_PART: &str = "steam";
const PROCESS_DIRECTORY: &str = "/proc";
pub(crate) const SCHEMA_BUILD_MEMORY_ESTIMATE_BYTES: u64 = 512 << 20;

pub(crate) struct SchemaBuilder {
    workspace_root: PathBuf,
    stubs: PathBuf,
    wine_prefix: PathBuf,
    _work_lock: File,
}

impl SchemaBuilder {
    pub(crate) fn prepare(
        workspace_root: &Path,
        limits: ResourceLimits,
    ) -> Result<Self, XtaskError> {
        refuse_if_steam_runs()?;
        let tool_path = windows_tool_path()?;
        let builder = Self::lock(workspace_root)?;
        run_checked(
            &mut builder.windows_build_command(&tool_path, limits),
            "cargo build",
        )?;
        builder.install_stubs()?;
        Ok(builder)
    }

    fn lock(workspace_root: &Path) -> Result<Self, XtaskError> {
        let work = workspace_root.join(WORK_DIRECTORY);
        let work_lock = soular_store::lock(&work)?;
        Ok(Self {
            workspace_root: workspace_root.to_path_buf(),
            stubs: work.join(STUB_DIRECTORY_NAME),
            wine_prefix: work.join(WINE_PREFIX_DIRECTORY_NAME),
            _work_lock: work_lock,
        })
    }

    pub(crate) fn build(
        &self,
        game_root: &Path,
        output: &Path,
        progress: &mut impl Write,
    ) -> Result<(), XtaskError> {
        self.check_stub_exports(game_root)?;
        create_directory(output)?;
        let log_path = output.join(BUILD_LOG_FILE_NAME);
        let _ = writeln!(
            progress,
            "running Valve's builder on {} under Wine",
            game_root.display()
        );
        refuse_if_steam_runs()?;
        self.run_builder(game_root, output, &log_path, None)?;
        let _ = writeln!(progress, "schema written to {}", output.display());
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn run_native_oracle(
        &self,
        game_root: &Path,
        output: &Path,
        request: &soular_definitions::NativeOracleRequest,
    ) -> Result<soular_definitions::NativeOracleOutput, XtaskError> {
        self.check_stub_exports(game_root)?;
        create_directory(output)?;
        let request_path = output.join("request.json");
        let result_path = output.join(soular_definitions::NATIVE_ORACLE_FILE_NAME);
        soular_store::replace(
            &request_path,
            soular_definitions::canonical_json(request)?.as_bytes(),
        )?;
        refuse_if_steam_runs()?;
        self.run_builder(
            game_root,
            output,
            &output.join(BUILD_LOG_FILE_NAME),
            Some(&request_path),
        )?;
        let bytes = std::fs::read(&result_path).map_err(|source| FileError::FileUnreadable {
            path: result_path.clone(),
            source,
        })?;
        serde_json::from_slice(&bytes).map_err(|source| {
            FileError::InvalidJson {
                path: result_path,
                source,
            }
            .into()
        })
    }

    fn check_stub_exports(&self, game_root: &Path) -> Result<(), XtaskError> {
        let exports_path = self.workspace_root.join(STUB_EXPORTS_PATH);
        let stub_exports =
            std::fs::read_to_string(&exports_path).map_err(|source| FileError::FileUnreadable {
                path: exports_path.clone(),
                source,
            })?;
        let missing = missing_stub_exports(game_root, &stub_exports)?;
        if missing.is_empty() {
            Ok(())
        } else {
            Err(SchemaImportError::MissingStubExports {
                exports_path,
                missing,
            }
            .into())
        }
    }

    fn windows_build_command(&self, tool_path: &OsStr, limits: ResourceLimits) -> Command {
        let target_variable = WINDOWS_TARGET.to_ascii_uppercase().replace('-', "_");
        let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        command
            .current_dir(&self.workspace_root)
            .args(["build", "--quiet", "--locked", "--target", WINDOWS_TARGET])
            .arg("--jobs")
            .arg(limits.job_count.to_string())
            .args(["--package", BUILDER_PACKAGE, "--package", STUB_PACKAGE])
            .env("PATH", tool_path)
            .env(
                format!("CARGO_TARGET_{target_variable}_LINKER"),
                LINKER_NAME,
            )
            .env(
                format!("CARGO_TARGET_{target_variable}_RUSTFLAGS"),
                "-C target-feature=+crt-static",
            );
        command
    }

    fn windows_output(&self, file_name: &str) -> PathBuf {
        let target_directory = std::env::var_os(TARGET_DIRECTORY_VARIABLE).map_or_else(
            || self.workspace_root.join(DEFAULT_TARGET_DIRECTORY),
            |directory| self.workspace_root.join(directory),
        );
        target_directory
            .join(WINDOWS_TARGET)
            .join("debug")
            .join(file_name)
    }

    fn install_stubs(&self) -> Result<(), XtaskError> {
        create_directory(&self.stubs)?;
        let stub = self.windows_output(STUB_LIBRARY);
        for name in STEAM_LIBRARY_NAMES {
            let destination = self.stubs.join(name);
            std::fs::copy(&stub, &destination).map_err(|source| FileError::FileUnwritable {
                path: destination,
                source,
            })?;
        }
        Ok(())
    }

    fn run_builder(
        &self,
        game_root: &Path,
        output: &Path,
        log_path: &Path,
        oracle_request: Option<&Path>,
    ) -> Result<(), XtaskError> {
        create_directory(&self.wine_prefix)?;
        let log = File::create(log_path).map_err(|source| FileError::FileUnwritable {
            path: log_path.to_path_buf(),
            source,
        })?;
        let log_for_errors = log
            .try_clone()
            .map_err(|source| FileError::FileUnwritable {
                path: log_path.to_path_buf(),
                source,
            })?;
        let mut command = Command::new("wine");
        command.arg(self.windows_output(BUILDER_EXECUTABLE));
        if let Some(request) = oracle_request {
            command
                .arg("--oracle-request")
                .arg(wine_path(&absolute(request)?));
        }
        let status = command
            .arg("--game-root")
            .arg(wine_path(&absolute(game_root)?))
            .arg("--stubs")
            .arg(wine_path(&absolute(&self.stubs)?))
            .arg("--output")
            .arg(wine_path(&absolute(output)?))
            .env("WINEPREFIX", &self.wine_prefix)
            .env("WINEDEBUG", "-all")
            .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_for_errors)
            .status()
            .map_err(|source| ProgramError::ProgramUnavailable {
                program: "wine".to_owned(),
                source,
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(SchemaImportError::SchemaBuildFailed {
                status,
                log_path: log_path.to_path_buf(),
            }
            .into())
        }
    }
}

pub(crate) fn refuse_if_steam_runs() -> Result<(), XtaskError> {
    refuse_if_steam_runs_in(Path::new(PROCESS_DIRECTORY))
}

pub(crate) fn windows_tool_path() -> Result<OsString, XtaskError> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut directories = vec![llvm_mingw_bin()?];
    directories.extend(std::env::split_paths(&path));
    Ok(std::env::join_paths(directories).unwrap_or(path))
}

fn refuse_if_steam_runs_in(process_directory: &Path) -> Result<(), XtaskError> {
    let entries =
        std::fs::read_dir(process_directory).map_err(|source| FileError::FileUnreadable {
            path: process_directory.to_path_buf(),
            source,
        })?;
    for entry in entries {
        let process = entry
            .map_err(|source| FileError::FileUnreadable {
                path: process_directory.to_path_buf(),
                source,
            })?
            .path();
        let is_process = process
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()));
        if !is_process {
            continue;
        }
        let Some(command_name) = read_process_file(&process, "comm")? else {
            continue;
        };
        let command_line = read_process_file(&process, "cmdline")?.unwrap_or_default();
        if let Some(process_name) =
            steam_process_name(&String::from_utf8_lossy(&command_name), &command_line)
        {
            return Err(GameDataError::SteamRunning { process_name }.into());
        }
    }
    Ok(())
}

fn read_process_file(process: &Path, name: &str) -> Result<Option<Vec<u8>>, FileError> {
    let path = process.join(name);
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound || !process.exists() => {
            Ok(None)
        }
        Err(source) => Err(FileError::FileUnreadable { path, source }),
    }
}

fn steam_process_name(command_name: &str, command_line: &[u8]) -> Option<String> {
    let first_argument = command_line
        .split(|&byte| byte == 0)
        .next()
        .unwrap_or_default();
    let program = String::from_utf8_lossy(
        first_argument
            .rsplit(|&byte| byte == b'/' || byte == b'\\')
            .next()
            .unwrap_or_default(),
    );
    [command_name.trim(), program.as_ref()]
        .into_iter()
        .find(|name| name.to_ascii_lowercase().contains(STEAM_PROCESS_NAME_PART))
        .map(str::to_owned)
}

fn llvm_mingw_bin() -> Result<PathBuf, XtaskError> {
    let root = std::env::var_os(LLVM_MINGW_VARIABLE).map_or_else(
        || {
            std::env::var_os("HOME")
                .map_or_default(PathBuf::from)
                .join(DEFAULT_LLVM_MINGW)
        },
        PathBuf::from,
    );
    let bin = root.join("bin");
    if bin.join(LINKER_NAME).is_file() {
        Ok(bin)
    } else {
        Err(ProgramError::MissingTool {
            tool: "llvm-mingw",
            path: bin.join(LINKER_NAME),
            variable: LLVM_MINGW_VARIABLE,
        }
        .into())
    }
}

fn run_checked(command: &mut Command, program: &str) -> Result<(), XtaskError> {
    let status = command
        .status()
        .map_err(|source| ProgramError::ProgramUnavailable {
            program: program.to_owned(),
            source,
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(ProgramError::ProgramFailed {
            program: program.to_owned(),
            status,
        }
        .into())
    }
}

fn absolute(path: &Path) -> Result<PathBuf, XtaskError> {
    std::path::absolute(path).map_err(|source| {
        FileError::FileUnreadable {
            path: path.to_path_buf(),
            source,
        }
        .into()
    })
}

fn wine_path(path: &Path) -> String {
    format!("Z:{}", path.to_string_lossy().replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsStr;
    use std::fs::{File, TryLockError};
    use std::num::NonZeroUsize;
    use std::time::{Duration, SystemTime};

    use soular_definitions::{
        DeclaredTypes, GameData, GameDataStore, OLDEST_SUPPORTED_GAME_VERSION, TYPES_FILE_NAME,
        TypeSet,
    };
    use soular_ids::GameVersion;
    use soular_jobs::{Pool, ResourceLimits};
    use soular_schema_builder::{
        Anchor, GameLibrary, LibraryImage, NetworkSystemAnchors, SchemaBuilderError, ServerAnchors,
    };
    use soular_store::LOCK_FILE_NAME;
    use soular_test_support::{TemporaryDirectory, TestResult, game_is_required};

    use crate::error::{FileError, GameDataError, XtaskError};
    use crate::files::write_standard_error_line;
    use crate::library_store::{LibraryStore, MissingGame};
    use crate::paths::{workspace_root, workspace_stores};
    use crate::schema_import::import_schema;

    use super::{
        SCHEMA_BUILD_MEMORY_ESTIMATE_BYTES, STUB_EXPORTS_PATH, STUB_LIBRARY, SchemaBuilder,
        WORK_DIRECTORY, refuse_if_steam_runs_in, steam_process_name,
    };

    const LIBRARY_IMAGE_MEMORY_ESTIMATE_BYTES: u64 = 128 << 20;
    const FIRST_CODEGEN_DATABASE_GAME_VERSION: GameVersion = GameVersion(6127);
    const STUB_BUILD_SCRIPT_PATH: &str = "crates/steam-stub/build.rs";
    const STUB_MARKER: &str = "soular_stub_marker";

    fn check_compiled_stub(builder: &SchemaBuilder) -> TestResult {
        let stub = builder.windows_output(STUB_LIBRARY);
        let exports_path = builder.workspace_root.join(STUB_EXPORTS_PATH);
        let inputs = [
            exports_path.clone(),
            builder.workspace_root.join(STUB_BUILD_SCRIPT_PATH),
        ];
        if let Some(input) = newer_input(&stub, &inputs)? {
            return Err(format!("{} is older than {}", stub.display(), input.display()).into());
        }
        let exports = std::fs::read_to_string(&exports_path)?;
        let mut expected: BTreeSet<&str> = exports
            .lines()
            .map(|line| {
                line.split_whitespace()
                    .nth(1)
                    .ok_or("an export has no function name")
            })
            .collect::<Result<_, _>>()?;
        expected.insert(STUB_MARKER);
        let image = LibraryImage::open(&stub)?;
        let actual: BTreeSet<&str> = image.exports().iter().map(String::as_str).collect();
        assert_eq!(
            actual.len(),
            image.exports().len(),
            "duplicate compiled exports"
        );
        assert_eq!(
            actual,
            expected,
            "{}: compiled exports differ",
            stub.display()
        );
        for import in image.imports() {
            assert!(
                !import.library_name.to_ascii_lowercase().contains("steam"),
                "{}: the stub imports {}",
                stub.display(),
                import.library_name
            );
        }
        Ok(())
    }

    fn newer_input(
        output: &std::path::Path,
        inputs: &[std::path::PathBuf],
    ) -> TestResult<Option<std::path::PathBuf>> {
        let written = std::fs::metadata(output)?.modified()?;
        for input in inputs {
            if std::fs::metadata(input)?.modified()? > written {
                return Ok(Some(input.clone()));
            }
        }
        Ok(None)
    }

    fn find_in_parallel<Found: Send>(
        paths: &[std::path::PathBuf],
        find: impl Fn(&LibraryImage) -> Result<Found, SchemaBuilderError> + Sync,
    ) -> TestResult<Vec<(std::path::PathBuf, Result<Found, SchemaBuilderError>)>> {
        Ok(Pool::shared()?.map(
            paths,
            |_| LIBRARY_IMAGE_MEMORY_ESTIMATE_BYTES,
            |path| {
                (
                    path.clone(),
                    LibraryImage::open(path).and_then(|image| find(&image)),
                )
            },
        ))
    }

    fn stored_store() -> TestResult<Option<LibraryStore>> {
        let store = LibraryStore::new(workspace_stores().root());
        if store.versions()?.is_empty() {
            if game_is_required() {
                return Err("the library store has no versions".into());
            }
            return Ok(None);
        }
        Ok(Some(store))
    }

    fn extraction_cases(
        game_data: &GameData,
        libraries: &LibraryStore,
        selection: Option<&str>,
    ) -> TestResult<Vec<(GameVersion, Vec<GameVersion>)>> {
        if let Some(selection) = selection {
            let selected: BTreeSet<GameVersion> = selection
                .split(',')
                .map(|version| version.trim().parse::<u32>().map(GameVersion))
                .collect::<Result<_, _>>()?;
            for version in &selected {
                if game_data.versions.get(*version).is_none() {
                    return Err(format!("{version}: no imported data for extraction").into());
                }
            }
            return Ok(selected
                .into_iter()
                .map(|version| (version, vec![version]))
                .collect());
        }
        let mut groups = BTreeMap::new();
        for version in game_data.versions.entries().keys() {
            groups
                .entry(libraries.library_hashes_of_version(*version)?)
                .or_insert_with(Vec::new)
                .push(*version);
        }
        let mut cases: Vec<_> = groups
            .into_values()
            .map(|versions| (versions[0], versions))
            .collect();
        let newest = *game_data
            .versions
            .entries()
            .last_key_value()
            .ok_or("no imported versions")?
            .0;
        if !cases.iter().any(|(version, _)| *version == newest) {
            cases.push((newest, vec![newest]));
        }
        cases.sort_by_key(|(version, _)| *version);
        Ok(cases)
    }

    #[test]
    fn extraction_selection_keeps_each_explicit_version_and_rejects_unknown_versions() -> TestResult
    {
        let game_data = GameData::from_directory(workspace_stores().root())?;
        let libraries = LibraryStore::new(workspace_stores().root());
        let oldest = *game_data
            .versions
            .entries()
            .first_key_value()
            .ok_or("no versions")?
            .0;
        let newest = *game_data
            .versions
            .entries()
            .last_key_value()
            .ok_or("no versions")?
            .0;
        let explicit = format!("{newest},{oldest}");
        let cases = extraction_cases(&game_data, &libraries, Some(&explicit))?;
        assert_eq!(
            cases
                .iter()
                .map(|(version, _)| *version)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([oldest, newest])
        );
        assert!(extraction_cases(&game_data, &libraries, Some("0")).is_err());
        assert!(extraction_cases(&game_data, &libraries, Some("")).is_err());
        Ok(())
    }

    #[test]
    fn extraction_representatives_cover_every_distinct_source_library_tuple() -> TestResult {
        let Some(libraries) = stored_store()? else {
            return Ok(());
        };
        let game_data = GameData::from_directory(workspace_stores().root())?;
        let versions = game_data.versions.entries();
        let oldest = *versions.first_key_value().ok_or("no versions")?.0;
        let newest = *versions.last_key_value().ok_or("no versions")?.0;
        let representatives = extraction_cases(&game_data, &libraries, None)?;
        assert!(
            representatives
                .iter()
                .any(|(version, _)| *version == oldest)
        );
        assert!(
            representatives
                .iter()
                .any(|(version, _)| *version == newest)
        );
        let covered: BTreeSet<_> = representatives
            .iter()
            .flat_map(|(_, versions)| versions)
            .copied()
            .collect();
        assert_eq!(
            covered,
            game_data.versions.entries().keys().copied().collect()
        );
        let mut tuples = BTreeSet::new();
        for (representative, versions) in representatives {
            let tuple = libraries.library_hashes_of_version(representative)?;
            assert_eq!(tuple.len(), GameLibrary::SCHEMA.len());
            for version in versions {
                assert_eq!(libraries.library_hashes_of_version(version)?, tuple);
            }
            assert!(tuples.insert(tuple) || representative == newest);
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires verified source libraries and isolated Wine harness; full production suite selects this"]
    fn rebuilt_source_libraries_match_the_imported_schema_data() -> TestResult {
        let workspace = workspace_root();
        let game_data = GameData::from_directory(workspace_stores().root())?;
        let selection = match std::env::var(soular_corpus::TEST_GAME_VERSIONS_VARIABLE) {
            Ok(selection) => Some(selection),
            Err(std::env::VarError::NotPresent) => None,
            Err(error) => return Err(error.into()),
        };
        let libraries = LibraryStore::new(workspace_stores().root());
        let cases = extraction_cases(&game_data, &libraries, selection.as_deref())?;
        assert!(!cases.is_empty(), "no extraction cases selected");
        let builder = SchemaBuilder::prepare(&workspace, Pool::shared()?.limits())?;
        check_compiled_stub(&builder)?;
        let rebuild = |(version, shared_versions): &(GameVersion, Vec<GameVersion>)| -> TestResult {
            let version = *version;
            write_standard_error_line(format_args!(
                "rebuilding {version}; source library tuple shared by {shared_versions:?}"
            ));
            let expected = game_data
                .versions
                .get(version)
                .ok_or("selected version is missing")?;
            let scratch = workspace
                .join("target/xtask/test-extraction")
                .join(version.0.to_string());
            if scratch.exists() {
                std::fs::remove_dir_all(&scratch)?;
            }
            std::fs::create_dir_all(&scratch)?;
            let linked = scratch.join("libraries");
            let manifest = libraries.link_version(version, &linked)?;
            assert_eq!(
                manifest.library_manifest_id, expected.library_manifest_id,
                "{version}: source depot"
            );
            let output = scratch.join("output");
            builder.build(&linked, &output, &mut std::io::stderr())?;
            let temporary_store = GameDataStore::new(&scratch.join("imported"));
            let schema = import_schema(&output, &temporary_store)?;
            assert_eq!(
                schema.schema.sha256, expected.schema_bundle_sha256,
                "{version}: schema"
            );
            assert_eq!(
                schema.aliases.sha256, expected.aliases_sha256,
                "{version}: aliases"
            );
            let declared: DeclaredTypes =
                serde_json::from_slice(&std::fs::read(output.join(TYPES_FILE_NAME))?)?;
            let types = TypeSet::from_declared_types(&declared)?;
            assert_eq!(
                types.sha256()?,
                expected.type_set_sha256,
                "{version}: types"
            );
            std::fs::remove_dir_all(linked)?;
            Ok(())
        };
        Pool::shared()?.try_map(&cases, |_| SCHEMA_BUILD_MEMORY_ESTIMATE_BYTES, rebuild)?;
        Ok(())
    }

    #[test]
    fn every_stored_server_library_from_the_codegen_database_on_has_every_anchor_once() -> TestResult
    {
        let Some(store) = stored_store()? else {
            return Ok(());
        };
        let copies = store
            .stored_copies(
                store.versions()?.into_keys(),
                GameLibrary::Server,
                MissingGame::Fail,
            )?
            .ok_or("a stored version is missing")?;
        let paths: Vec<std::path::PathBuf> = copies.keys().cloned().collect();
        let mut supported = Vec::new();
        let mut without_database = Vec::new();
        for (path, found) in find_in_parallel(&paths, ServerAnchors::find)? {
            let game_versions = copies.get(&path).cloned().unwrap_or_default();
            match found {
                Ok(_) => supported.extend(game_versions),
                Err(SchemaBuilderError::AnchorNotFound {
                    anchor: Anchor::CodegenDatabaseLog,
                    match_count: 0,
                    ..
                }) => {
                    without_database.extend(game_versions);
                }
                Err(error) => panic!("{}: {error}", path.display()),
            }
        }
        assert!(
            supported
                .iter()
                .any(|version| *version >= OLDEST_SUPPORTED_GAME_VERSION),
            "no stored version at or above {OLDEST_SUPPORTED_GAME_VERSION} has its anchors"
        );
        assert!(
            without_database
                .iter()
                .all(|game_version| *game_version < FIRST_CODEGEN_DATABASE_GAME_VERSION),
            "a supported version has no codegen database anchor: {without_database:?}"
        );
        Ok(())
    }

    #[test]
    fn every_stored_network_system_library_has_every_anchor_once() -> TestResult {
        let Some(store) = stored_store()? else {
            return Ok(());
        };
        let paths: Vec<std::path::PathBuf> = store
            .stored_copies(
                store.versions()?.into_keys(),
                GameLibrary::NetworkSystem,
                MissingGame::Fail,
            )?
            .ok_or("a stored version is missing")?
            .into_keys()
            .collect();
        for (path, found) in find_in_parallel(&paths, NetworkSystemAnchors::find)? {
            if let Err(error) = found {
                panic!("{}: {error}", path.display());
            }
        }
        Ok(())
    }

    #[test]
    fn the_windows_build_keeps_the_lock_file_and_takes_the_job_count_of_the_limits() -> TestResult {
        let workspace = TemporaryDirectory::new("windows-build-command")?;
        let builder = SchemaBuilder::lock(workspace.path())?;
        let limits = ResourceLimits {
            job_count: NonZeroUsize::new(3).ok_or("no jobs")?,
            memory_limit_bytes: None,
        };
        let command = builder.windows_build_command(OsStr::new(""), limits);
        let arguments: Vec<&OsStr> = command.get_args().collect();
        assert!(arguments.contains(&OsStr::new("--locked")), "{arguments:?}");
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == [OsStr::new("--jobs"), OsStr::new("3")]),
            "{arguments:?}"
        );
        Ok(())
    }

    #[test]
    fn a_compiled_stub_older_than_one_of_its_inputs_is_refused() -> TestResult {
        let directory = TemporaryDirectory::new("compiled-stub-age")?;
        let stub = directory.path().join("stub.dll");
        let exports = directory.path().join("exports.txt");
        std::fs::write(&stub, b"")?;
        std::fs::write(&exports, b"")?;
        let built = SystemTime::now();
        File::options()
            .write(true)
            .open(&stub)?
            .set_modified(built)?;
        let set_exports_modified = |modified| -> TestResult {
            Ok(File::options()
                .write(true)
                .open(&exports)?
                .set_modified(modified)?)
        };
        let inputs = std::slice::from_ref(&exports);
        set_exports_modified(built + Duration::from_secs(1))?;
        assert_eq!(newer_input(&stub, inputs)?, Some(exports.clone()));
        set_exports_modified(built - Duration::from_secs(1))?;
        assert_eq!(newer_input(&stub, inputs)?, None);
        Ok(())
    }

    #[test]
    fn a_second_builder_waits_until_the_first_releases_the_work_directory() -> TestResult {
        let workspace = TemporaryDirectory::new("schema-builder-lock")?;
        let builder = SchemaBuilder::lock(workspace.path())?;
        let other = File::options()
            .write(true)
            .open(workspace.path().join(WORK_DIRECTORY).join(LOCK_FILE_NAME))?;
        assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));
        drop(builder);
        other.try_lock()?;
        Ok(())
    }

    #[test]
    fn a_process_is_refused_by_its_first_argument_when_its_command_name_is_cut() {
        assert_eq!(
            steam_process_name("reaper\n", b"/opt/example/steam\0-silent\0"),
            Some("steam".to_owned())
        );
        assert_eq!(steam_process_name("Steam\n", b""), Some("Steam".to_owned()));
        assert_eq!(steam_process_name("bash\n", b"/usr/bin/bash\0"), None);
    }

    #[test]
    fn the_process_check_refuses_a_steam_process_and_an_unreadable_process_directory() -> TestResult
    {
        let processes = TemporaryDirectory::new("steam-process-check")?;
        let start = |pid: &str, command_name: &str| -> TestResult {
            let process = processes.path().join(pid);
            std::fs::create_dir(&process)?;
            Ok(std::fs::write(process.join("comm"), command_name)?)
        };
        start("1", "wine\n")?;
        start("2", "cargo\n")?;
        refuse_if_steam_runs_in(processes.path())?;
        for (pid, command_name) in [("3", "Steam\n"), ("4", "steamwebhelper\n")] {
            start(pid, command_name)?;
            assert!(matches!(
                refuse_if_steam_runs_in(processes.path()),
                Err(XtaskError::GameData(GameDataError::SteamRunning { process_name }))
                    if process_name == command_name.trim()
            ));
            std::fs::remove_dir_all(processes.path().join(pid))?;
        }
        assert!(refuse_if_steam_runs_in(&processes.path().join("missing")).is_err());
        Ok(())
    }

    #[test]
    fn the_process_check_refuses_a_process_it_cannot_read() -> TestResult {
        let processes = TemporaryDirectory::new("unreadable-process-check")?;
        std::fs::write(processes.path().join("uptime"), "1.00 2.00\n")?;
        std::fs::create_dir(processes.path().join("5"))?;
        refuse_if_steam_runs_in(processes.path())?;
        std::fs::create_dir_all(processes.path().join("6").join("comm"))?;
        assert!(matches!(
            refuse_if_steam_runs_in(processes.path()),
            Err(XtaskError::File(FileError::FileUnreadable { path, .. }))
                if path.ends_with("6/comm")
        ));
        Ok(())
    }
}
