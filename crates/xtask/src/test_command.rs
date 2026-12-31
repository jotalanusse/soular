mod classify;
mod integrity;
mod process;
mod replays;
mod report;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use clap::{Args, ValueEnum};
use serde::Deserialize;
use soular_corpus::{Corpus, CorpusDemo, DemoStatus};
use soular_ids::{GameVersion, MatchId};
use soular_jobs::ResourceLimits;

use crate::cli::{ResourceArguments, parse_game_version, parse_match_id};
use crate::error::{FileError, ProgramError, TestError, TestSelectionError, XtaskError};
use crate::files::{write_line, write_standard_error_line};
use crate::paths::workspace_root;
use crate::schema_builder::{WINDOWS_TARGET, windows_tool_path};

use classify::ListedTest;

const SINGLE_JOB_TIMEOUT: Duration = Duration::from_hours(4);
const MIN_TIMEOUT: Duration = Duration::from_mins(30);
const REPLAY_MEMORY_ESTIMATE_BYTES: u64 = 1 << 30;
const COMPILER_MEMORY_ESTIMATE_BYTES: u64 = 2 << 30;
const RUSTDOC_MEMORY_ESTIMATE_BYTES: u64 = 3 << 30;
const DENY_WARNINGS: &[&str] = &["-D", "warnings"];
const DATA_DIRECTORY_VARIABLES: [&str; 2] = [
    soular_corpus::GAME_ROOT_VARIABLE,
    soular_corpus::DEMOS_DIRECTORY_VARIABLE,
];
const METADATA_ARGUMENTS: [&str; 6] = [
    "metadata",
    "--no-deps",
    "--format-version",
    "1",
    "--offline",
    "--locked",
];
const CARGO_CHECKS: [CargoCheck; 7] = [
    CargoCheck {
        subcommand: &["fmt", "--all", "--check"],
        job_memory_estimate_bytes: None,
        tool_arguments: &[],
    },
    CargoCheck {
        subcommand: &["clippy", "--workspace", "--all-targets"],
        job_memory_estimate_bytes: Some(COMPILER_MEMORY_ESTIMATE_BYTES),
        tool_arguments: DENY_WARNINGS,
    },
    CargoCheck {
        subcommand: &[
            "clippy",
            "-p",
            "soular-app",
            "--all-targets",
            "--features",
            "frame-bench",
        ],
        job_memory_estimate_bytes: Some(COMPILER_MEMORY_ESTIMATE_BYTES),
        tool_arguments: DENY_WARNINGS,
    },
    CargoCheck {
        subcommand: &["doc", "--workspace", "--no-deps"],
        job_memory_estimate_bytes: Some(RUSTDOC_MEMORY_ESTIMATE_BYTES),
        tool_arguments: &[],
    },
    CargoCheck {
        subcommand: &["shear", "--offline", "--locked"],
        job_memory_estimate_bytes: None,
        tool_arguments: &[],
    },
    CargoCheck {
        subcommand: &["test", "--workspace", "--doc"],
        job_memory_estimate_bytes: Some(RUSTDOC_MEMORY_ESTIMATE_BYTES),
        tool_arguments: &[],
    },
    CargoCheck {
        subcommand: &[
            "clippy",
            "--target",
            WINDOWS_TARGET,
            "-p",
            "soular-schema-builder",
            "-p",
            "soular-steam-stub",
            "-p",
            "soular-app",
            "--all-targets",
        ],
        job_memory_estimate_bytes: Some(COMPILER_MEMORY_ESTIMATE_BYTES),
        tool_arguments: DENY_WARNINGS,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ValueEnum)]
pub(crate) enum Suite {
    #[value(help = "Bit encodings, state transitions, errors, limits and alternate reader paths")]
    Logic,
    #[value(help = "Version mappings, generation, type representations and typed accessors")]
    Schemas,
    #[value(help = "Valve payload boundaries, raw bytes, recorded snapshots and source schemas")]
    Production,
    #[value(
        help = "Player summaries, native end markers, replay metric reconciliation and measurements"
    )]
    Stats,
    #[value(help = "Required files, reference closure, canonical forms, sizes and hashes")]
    Integrity,
    #[value(help = "CLI contracts, repository checks, formatting, lints and documentation")]
    Quality,
}

impl Suite {
    const ALL: [Self; 6] = [
        Self::Logic,
        Self::Schemas,
        Self::Production,
        Self::Stats,
        Self::Integrity,
        Self::Quality,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Logic => "logic",
            Self::Schemas => "schemas",
            Self::Production => "production",
            Self::Stats => "stats",
            Self::Integrity => "integrity",
            Self::Quality => "quality",
        }
    }
}

#[derive(Debug, Args)]
pub(crate) struct TestArguments {
    #[arg(
        long = "suite",
        value_enum,
        value_delimiter = ',',
        required_unless_present = "all",
        help = "Suites to run, comma separated"
    )]
    suites: Vec<Suite>,
    #[arg(
        long = "all",
        id = "all",
        conflicts_with = "suites",
        help = "Select every suite"
    )]
    is_all: bool,
    #[arg(
        long = "full",
        id = "full",
        help = "Add the slow checks of each selected suite: archive and replay hashes, native extraction and execution, and workspace quality"
    )]
    is_full: bool,
    #[arg(
        long = "list",
        id = "list",
        help = "List classified tests without running them or checking external files"
    )]
    is_list: bool,
    #[arg(
        long,
        value_delimiter = ',',
        value_parser = parse_game_version,
        help = "Game versions whose replays are selected, comma separated"
    )]
    game_versions: Vec<GameVersion>,
    #[arg(
        long,
        value_delimiter = ',',
        value_parser = parse_match_id,
        help = "Match ids whose replays are selected, comma separated"
    )]
    match_ids: Vec<MatchId>,
    #[command(flatten)]
    resources: ResourceArguments,
    #[arg(
        long = "report-directory",
        value_parser = absolute_path,
        conflicts_with = "list",
        help = "New directory for qualification evidence and its hash manifest"
    )]
    report_directory: Option<PathBuf>,
}

#[derive(Debug)]
struct CargoCheck {
    subcommand: &'static [&'static str],
    job_memory_estimate_bytes: Option<u64>,
    tool_arguments: &'static [&'static str],
}

impl CargoCheck {
    fn command(
        &self,
        root: &Path,
        build_directory: &Path,
        documentation_directory: &Path,
        limits: ResourceLimits,
    ) -> Command {
        let mut command = cargo();
        command
            .current_dir(root)
            .args(self.arguments(limits))
            .env("RUSTDOCFLAGS", "-D warnings");
        if self.subcommand.first() == Some(&"doc") {
            command
                .env("CARGO_BUILD_BUILD_DIR", build_directory)
                .env("CARGO_TARGET_DIR", documentation_directory);
        }
        command
    }

    fn arguments(&self, limits: ResourceLimits) -> Vec<String> {
        let mut arguments: Vec<String> = self.subcommand.iter().map(ToString::to_string).collect();
        if let Some(job_memory_estimate_bytes) = self.job_memory_estimate_bytes {
            arguments.extend(resolution_arguments(limits, job_memory_estimate_bytes));
        }
        if !self.tool_arguments.is_empty() {
            arguments.push("--".to_owned());
            arguments.extend(self.tool_arguments.iter().map(ToString::to_string));
        }
        arguments
    }
}

#[derive(Debug, Deserialize)]
struct Artifact {
    reason: String,
    #[serde(default)]
    package_id: String,
    executable: Option<PathBuf>,
    target: Option<Target>,
    profile: Option<Profile>,
}

#[derive(Debug, Deserialize)]
struct Target {
    name: String,
}

#[derive(Debug, Deserialize)]
struct Profile {
    #[serde(rename = "test")]
    is_test: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct TestBinary {
    package: String,
    name: String,
    path: PathBuf,
}

#[derive(Debug, Clone, Copy)]
enum TestFilter {
    Every,
    Ignored,
}

#[derive(Debug, Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    build_directory: PathBuf,
}

#[derive(Debug, Deserialize)]
struct Package {
    id: String,
    name: String,
}

pub(crate) fn run(arguments: &TestArguments, output: &mut impl Write) -> Result<(), XtaskError> {
    process::initialize()?;
    let suites: BTreeSet<_> = if arguments.is_all {
        Suite::ALL.into_iter().collect()
    } else {
        arguments.suites.iter().copied().collect()
    };
    let root = workspace_root();
    let limits = arguments.resources.resolve()?;
    write_standard_error_line(format_args!("{limits}"));
    let report = report::ReportSession::prepare(&root, arguments.report_directory.as_deref())?;
    if let Some(report) = &report {
        report.write_source_inventory()?;
    }
    let result = run_selected(arguments, &suites, limits, output);
    finish_run(report.as_ref(), &root, &suites, arguments, result)
}

fn finish_run(
    report: Option<&report::ReportSession>,
    root: &Path,
    suites: &BTreeSet<Suite>,
    arguments: &TestArguments,
    result: Result<(), XtaskError>,
) -> Result<(), XtaskError> {
    let Some(report) = report else {
        return result;
    };
    let finished = report.finish(root, suites, arguments, &result);
    if let (Err(report_error), Err(_)) = (&finished, &result) {
        write_standard_error_line(format_args!("{report_error}"));
        return result;
    }
    finished.and(result)
}

fn run_selected(
    arguments: &TestArguments,
    suites: &BTreeSet<Suite>,
    limits: ResourceLimits,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let root = workspace_root();
    let replays = if arguments.is_list {
        None
    } else {
        preflight(&root, suites, arguments, limits)?
    };
    let metadata = workspace_metadata(&root)?;
    let packages = package_ids(metadata.packages)?;
    let binaries = build_tests(&root, suites, &packages, limits)?;
    let mut failed = Vec::new();
    let mut selected_counts = BTreeMap::<Suite, usize>::new();
    let listings = validated_listings(binaries)?;
    let mut selections = Vec::new();
    for (binary, names) in listings {
        let tests = select_tests(&binary, &names, suites, arguments, &mut selected_counts)?;
        if !tests.is_empty() {
            selections.push((binary, tests));
        }
    }
    for suite in suites {
        let test_count = selected_counts.get(suite).copied().unwrap_or_default();
        write_standard_error_line(format_args!(
            "suite {}: {test_count} selected tests",
            suite.name()
        ));
        if test_count == 0 {
            return Err(TestSelectionError::NoSuiteTests { suite: *suite }.into());
        }
    }
    if arguments.is_full && suites.contains(&Suite::Production) {
        if !selections.iter().any(|(_, tests)| {
            tests
                .iter()
                .any(|name| name == classify::SOURCE_REBUILD_TEST)
        }) {
            return Err(TestSelectionError::MissingSourceRebuildTest.into());
        }
        selections.sort_by_key(|(_, tests)| {
            !tests
                .iter()
                .any(|name| name == classify::SOURCE_REBUILD_TEST)
        });
    }
    for (binary, tests) in selections {
        if arguments.is_list {
            for test in &tests {
                write_line(
                    output,
                    &format!("{} {} {test}", binary.package, binary.name),
                )?;
            }
        } else {
            run_binary(
                &binary,
                &tests,
                arguments,
                limits,
                replays.as_ref().map(tempfile::TempDir::path),
                &mut failed,
            )?;
        }
    }
    if let Some(directory) = replays {
        let path = directory.path().to_owned();
        directory
            .close()
            .map_err(|source| FileError::FileUnwritable { path, source })?;
    }
    if !arguments.is_list && arguments.is_full && suites.contains(&Suite::Quality) {
        quality_checks(
            &root,
            &metadata.build_directory,
            arguments,
            limits,
            &mut failed,
        )?;
    }
    process::check_cancelled()?;
    if failed.is_empty() {
        Ok(())
    } else {
        Err(TestError::FailedTests { failed }.into())
    }
}

fn validated_listings(
    binaries: Vec<TestBinary>,
) -> Result<Vec<(TestBinary, Vec<String>)>, XtaskError> {
    let mut listings = Vec::new();
    let mut ignored = Vec::new();
    for binary in binaries {
        let names = list_tests(&binary, TestFilter::Every)?;
        ignored.extend(classify::ignore_mismatches(
            &binary.package,
            &names,
            &list_tests(&binary, TestFilter::Ignored)?,
        ));
        listings.push((binary, names));
    }
    let stale_patterns = classify::stale_patterns(classify::RULES, &listed_tests(&listings));
    if !stale_patterns.is_empty() {
        return Err(TestError::StaleTestClassification {
            patterns: stale_patterns,
        }
        .into());
    }
    if !ignored.is_empty() {
        return Err(TestError::IgnoreMarkerMismatch { tests: ignored }.into());
    }
    Ok(listings)
}

fn resolution_arguments(limits: ResourceLimits, job_memory_estimate_bytes: u64) -> [String; 4] {
    [
        "--offline".to_owned(),
        "--locked".to_owned(),
        "--jobs".to_owned(),
        limits.task_count(job_memory_estimate_bytes).to_string(),
    ]
}

fn workspace_metadata(root: &Path) -> Result<Metadata, XtaskError> {
    let output = process::capture(
        cargo().current_dir(root).args(METADATA_ARGUMENTS),
        root,
        "cargo metadata",
    )?;
    serde_json::from_slice(&output).map_err(|source| {
        ProgramError::InvalidProgramOutput {
            program: "cargo metadata",
            source,
        }
        .into()
    })
}

fn package_ids(workspace_packages: Vec<Package>) -> Result<BTreeMap<String, String>, XtaskError> {
    let mut packages = BTreeMap::new();
    for package in workspace_packages {
        if !classify::package_is_known(&package.name) {
            return Err(TestError::UnknownPackage {
                package: package.name,
            }
            .into());
        }
        packages.insert(package.id, package.name);
    }
    Ok(packages)
}

fn build_tests(
    root: &Path,
    suites: &BTreeSet<Suite>,
    packages: &BTreeMap<String, String>,
    limits: ResourceLimits,
) -> Result<Vec<TestBinary>, XtaskError> {
    let mut command = cargo();
    command
        .current_dir(root)
        .args(["test", "--no-run", "--message-format=json"])
        .args(resolution_arguments(limits, COMPILER_MEMORY_ESTIMATE_BYTES));
    for package in packages
        .values()
        .filter(|package| classify::package_is_selected(package, suites))
    {
        command.args(["--package", package]);
    }
    if suites.contains(&Suite::Logic) {
        command.args(["--features", "soular-game-data/extract"]);
    }
    let output = process::capture_with_timeout(
        &mut command,
        root,
        "cargo test --no-run",
        timeout(limits, COMPILER_MEMORY_ESTIMATE_BYTES),
    )?;
    test_binaries(&output, packages)
}

fn test_binaries(
    output: &[u8],
    packages: &BTreeMap<String, String>,
) -> Result<Vec<TestBinary>, XtaskError> {
    let mut binaries = BTreeMap::new();
    for line in output
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let artifact: Artifact =
            serde_json::from_slice(line).map_err(|source| ProgramError::InvalidProgramOutput {
                program: "cargo test --no-run",
                source,
            })?;
        if artifact.reason != "compiler-artifact"
            || !artifact.profile.is_some_and(|profile| profile.is_test)
        {
            continue;
        }
        if let (Some(path), Some(target), Some(package)) = (
            artifact.executable,
            artifact.target,
            packages.get(&artifact.package_id),
        ) {
            binaries.insert(
                path.clone(),
                TestBinary {
                    package: package.clone(),
                    name: target.name,
                    path,
                },
            );
        }
    }
    if binaries.is_empty() {
        return Err(TestSelectionError::NoTestBinaries.into());
    }
    Ok(binaries.into_values().collect())
}

fn list_tests(binary: &TestBinary, filter: TestFilter) -> Result<Vec<String>, XtaskError> {
    let mut command = Command::new(&binary.path);
    command.args(["--list", "--format", "terse"]);
    match filter {
        TestFilter::Every => {}
        TestFilter::Ignored => {
            command.arg("--ignored");
        }
    }
    let output = process::capture(&mut command, &workspace_root(), &binary.name)?;
    Ok(String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(ToOwned::to_owned)
        .collect())
}

fn listed_tests(listings: &[(TestBinary, Vec<String>)]) -> Vec<ListedTest<'_>> {
    listings
        .iter()
        .flat_map(|(binary, names)| {
            names.iter().map(|name| ListedTest {
                package: &binary.package,
                binary: &binary.name,
                name,
            })
        })
        .collect()
}

fn select_tests(
    binary: &TestBinary,
    names: &[String],
    suites: &BTreeSet<Suite>,
    options: &TestArguments,
    counts: &mut BTreeMap<Suite, usize>,
) -> Result<Vec<String>, XtaskError> {
    let mut selected = Vec::new();
    for name in names {
        let suite = classify::suite(ListedTest {
            package: &binary.package,
            binary: &binary.name,
            name,
        })?;
        if !suites.contains(&suite) {
            continue;
        }
        if classify::is_integrity_gate(&binary.package, name) {
            write_standard_error_line(format_args!(
                "covered by integrity preflight: {} {name}",
                binary.package
            ));
        } else if !options.is_full && classify::is_full_only(&binary.package, name) {
            write_standard_error_line(format_args!(
                "not selected (requires --full): {} {name}",
                binary.package
            ));
        } else if !(options.is_full && classify::is_quality_gate(&binary.package, name)) {
            *counts.entry(suite).or_default() += 1;
            selected.push(name.clone());
        }
    }
    Ok(selected)
}

fn run_binary(
    binary: &TestBinary,
    tests: &[String],
    arguments: &TestArguments,
    limits: ResourceLimits,
    replay_directory: Option<&Path>,
    failed: &mut Vec<String>,
) -> Result<(), XtaskError> {
    write_standard_error_line(format_args!(
        "running {} {}: {} tests",
        binary.package,
        binary.name,
        tests.len()
    ));
    let mut command = binary_command(&binary.path, tests, arguments, limits, replay_directory);
    run_child(
        &mut command,
        &format!("{} {}", binary.package, binary.name),
        timeout(limits, REPLAY_MEMORY_ESTIMATE_BYTES),
        failed,
    )
}

fn binary_command(
    path: &Path,
    tests: &[String],
    arguments: &TestArguments,
    limits: ResourceLimits,
    replay_directory: Option<&Path>,
) -> Command {
    let mut command = Command::new(path);
    command
        .current_dir(workspace_root())
        .args([
            "--exact",
            "--include-ignored",
            "--test-threads",
            &limits.job_count.to_string(),
        ])
        .args(tests);
    configure(&mut command, arguments, limits);
    if let Some(directory) = replay_directory {
        command.env(soular_corpus::DEMOS_DIRECTORY_VARIABLE, directory);
    }
    command
}

fn run_child(
    command: &mut Command,
    name: &str,
    timeout: Duration,
    failed: &mut Vec<String>,
) -> Result<(), XtaskError> {
    match process::run_with_timeout(command, name, timeout) {
        Ok(status) if status.success() => {}
        Ok(_) => failed.push(name.to_owned()),
        Err(error @ XtaskError::Test(TestError::TestTimeout { .. })) => {
            write_standard_error_line(format_args!("{error}"));
            failed.push(name.to_owned());
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

fn timeout(limits: ResourceLimits, job_memory_estimate_bytes: u64) -> Duration {
    let task_count = limits.task_count(job_memory_estimate_bytes).get();
    u32::try_from(task_count)
        .map_or(MIN_TIMEOUT, |task_count| SINGLE_JOB_TIMEOUT / task_count)
        .max(MIN_TIMEOUT)
}

fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn configure(command: &mut Command, arguments: &TestArguments, limits: ResourceLimits) {
    limits.export_to(command);
    command
        .env_remove(soular_corpus::SKIP_MISSING_DEMOS_VARIABLE)
        .env_remove(soular_test_support::SKIP_MISSING_GAME_VARIABLE)
        .env_remove(soular_test_support::SCREENSHOT_DIRECTORY_VARIABLE)
        .env("INSTA_UPDATE", "no")
        .env_remove("INSTA_FORCE_PASS");
    export_absolute_paths(command, |variable| std::env::var_os(variable));
    if let Some(directory) = &arguments.report_directory {
        command.env(
            soular_test_support::QUALIFICATION_DIRECTORY_VARIABLE,
            directory,
        );
    } else {
        command.env_remove(soular_test_support::QUALIFICATION_DIRECTORY_VARIABLE);
    }
    for (variable, values) in [
        (
            soular_corpus::TEST_GAME_VERSIONS_VARIABLE,
            joined(&arguments.game_versions),
        ),
        (
            soular_corpus::TEST_MATCH_IDS_VARIABLE,
            joined(&arguments.match_ids),
        ),
    ] {
        if values.is_empty() {
            command.env_remove(variable);
        } else {
            command.env(variable, values);
        }
    }
}

fn export_absolute_paths(command: &mut Command, value_of: impl Fn(&str) -> Option<OsString>) {
    for variable in DATA_DIRECTORY_VARIABLES {
        if let Some(path) = value_of(variable).and_then(|value| std::path::absolute(value).ok()) {
            command.env(variable, path);
        }
    }
}

fn absolute_path(text: &str) -> Result<PathBuf, String> {
    std::path::absolute(text).map_err(|error| error.to_string())
}

fn joined(values: &[impl ToString]) -> String {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn selected_demos(
    corpus: &Corpus,
    arguments: &TestArguments,
) -> Result<Vec<CorpusDemo>, XtaskError> {
    let demos = &corpus.manifest().demos;
    for &game_version in &arguments.game_versions {
        if !demos.iter().any(|demo| demo.game_version == game_version) {
            return Err(TestSelectionError::UnknownGameVersion { game_version }.into());
        }
    }
    for &match_id in &arguments.match_ids {
        if !demos.iter().any(|demo| demo.match_id == match_id) {
            return Err(TestSelectionError::UnknownMatch { match_id }.into());
        }
    }
    let selected = corpus.demos_matching(|demo| {
        (arguments.game_versions.is_empty() || arguments.game_versions.contains(&demo.game_version))
            && (arguments.match_ids.is_empty() || arguments.match_ids.contains(&demo.match_id))
    })?;
    if selected.is_empty() {
        return Err(TestSelectionError::NoReplayCases.into());
    }
    Ok(selected)
}

fn preflight(
    root: &Path,
    suites: &BTreeSet<Suite>,
    arguments: &TestArguments,
    limits: ResourceLimits,
) -> Result<Option<tempfile::TempDir>, XtaskError> {
    let mut replays = None;
    if suites.iter().any(|suite| *suite != Suite::Logic) {
        let corpus = Corpus::open_workspace()?;
        let selected = selected_demos(&corpus, arguments)?;
        if let Some(notice) = partial_qualification(selected.len(), corpus.manifest().demos.len()) {
            write_standard_error_line(format_args!("{notice}"));
        }
        for demo in &selected {
            if demo.status != DemoStatus::Present {
                return Err(soular_corpus::CorpusError::MissingRequiredDemo {
                    path: demo.path.clone(),
                    status: demo.status,
                }
                .into());
            }
        }
        write_standard_error_line(format_args!(
            "replay scope: {} matches, {} game versions",
            selected.len(),
            selected
                .iter()
                .map(|demo| demo.manifest_entry.game_version)
                .collect::<BTreeSet<_>>()
                .len()
        ));
        if suites
            .iter()
            .any(|suite| !matches!(suite, Suite::Logic | Suite::Integrity))
        {
            replays = replays::prepare(root, &selected, limits)?;
        }
        if suites.contains(&Suite::Integrity) {
            if arguments.is_full && replays.is_none() {
                integrity::check_demo_hashes(limits, &selected)?;
            }
            integrity::check(root, arguments, limits, &selected)?;
        }
    } else if !arguments.game_versions.is_empty() || !arguments.match_ids.is_empty() {
        return Err(TestSelectionError::InvalidReplayFilters.into());
    }
    if suites.contains(&Suite::Production) && !suites.contains(&Suite::Integrity) {
        integrity::required_libraries(root)?;
    }
    Ok(replays)
}

fn partial_qualification(selected_demo_count: usize, corpus_demo_count: usize) -> Option<String> {
    (selected_demo_count < corpus_demo_count).then(|| {
        format!(
            "partial qualification: the replay filters select {selected_demo_count} of {corpus_demo_count} corpus demos; a test of a demo they leave out passes without reading it"
        )
    })
}

fn quality_checks(
    root: &Path,
    build_directory: &Path,
    options: &TestArguments,
    limits: ResourceLimits,
    failed: &mut Vec<String>,
) -> Result<(), XtaskError> {
    let documentation = tempfile::Builder::new()
        .prefix("quality-docs-")
        .tempdir_in(build_directory)
        .map_err(|source| FileError::FileUnwritable {
            path: build_directory.to_owned(),
            source,
        })?;
    for check in &CARGO_CHECKS {
        let mut command = check.command(root, build_directory, documentation.path(), limits);
        if check.subcommand.contains(&WINDOWS_TARGET) {
            command.env("PATH", windows_tool_path()?);
        }
        configure(&mut command, options, limits);
        run_child(
            &mut command,
            &format!("cargo {}", check.subcommand.join(" ")),
            timeout(limits, REPLAY_MEMORY_ESTIMATE_BYTES),
            failed,
        )?;
    }
    for (name, result) in [
        (
            "cargo xtask docs check",
            crate::docs_command::check(root, None, &mut std::io::stdout()),
        ),
        (
            "cargo xtask conventions check",
            crate::conventions_command::check(root, &mut std::io::stdout()),
        ),
    ] {
        if let Err(error) = result {
            write_standard_error_line(format_args!("{error}"));
            failed.push(name.to_owned());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::*;
    use soular_corpus::{Manifest, ManifestEntry};
    use soular_test_support::{TemporaryDirectory, TestResult};

    fn limits(job_count: usize, memory_limit_bytes: Option<u64>) -> ResourceLimits {
        ResourceLimits {
            job_count: std::num::NonZeroUsize::new(job_count)
                .unwrap_or(std::num::NonZeroUsize::MIN),
            memory_limit_bytes,
        }
    }

    fn arguments() -> TestArguments {
        TestArguments {
            suites: vec![Suite::Stats],
            is_all: false,
            is_full: false,
            is_list: false,
            game_versions: Vec::new(),
            match_ids: Vec::new(),
            resources: ResourceArguments {
                jobs: None,
                memory_limit: None,
            },
            report_directory: None,
        }
    }

    fn parsed(flags: &[&str]) -> TestResult<TestArguments> {
        let cli = crate::cli::Cli::try_parse_from(["xtask", "test", "--all"].iter().chain(flags))?;
        match cli.subcommand {
            crate::cli::Subcommand::Test(arguments) => Ok(arguments),
            crate::cli::Subcommand::GameData(_)
            | crate::cli::Subcommand::Release(_)
            | crate::cli::Subcommand::Replay(_)
            | crate::cli::Subcommand::Docs(_)
            | crate::cli::Subcommand::Conventions(_) => {
                Err("the test subcommand was not selected".into())
            }
        }
    }

    #[test]
    fn replay_cases_are_selected_by_game_version_and_match_id() -> TestResult {
        let arguments = parsed(&["--game-versions", "6711,6712", "--match-ids", "1"])?;
        assert_eq!(
            arguments.game_versions,
            [GameVersion(6711), GameVersion(6712)]
        );
        assert_eq!(arguments.match_ids, [MatchId(1)]);
        Ok(())
    }

    #[test]
    fn a_relative_report_directory_is_relative_to_the_working_directory() -> TestResult {
        let mut command = Command::new("test");
        configure(
            &mut command,
            &parsed(&["--report-directory", "out"])?,
            limits(1, None),
        );
        let expected = std::env::current_dir()?.join("out");
        assert_eq!(
            command.get_envs().find_map(|(name, value)| {
                (name == soular_test_support::QUALIFICATION_DIRECTORY_VARIABLE)
                    .then_some(value)
                    .flatten()
            }),
            Some(expected.as_os_str())
        );
        Ok(())
    }

    #[test]
    fn missing_required_evidence_fails_the_run_and_its_manifest() -> TestResult {
        let root = workspace_root();
        let scratch = TemporaryDirectory::new("test-runner-missing-evidence")?;
        let directory = scratch.path().join("qualification");
        let report = report::ReportSession::prepare(&root, Some(&directory))?
            .ok_or("missing report session")?;
        std::fs::write(
            directory
                .join(soular_test_support::QualificationComponent::SourceInventory.file_name()),
            br#"{"schema_version":1}"#,
        )?;

        let result = report.finish(
            &root,
            &BTreeSet::from([Suite::Schemas]),
            &arguments(),
            &Ok(()),
        );
        assert!(matches!(
            result,
            Err(XtaskError::Test(
                TestError::InvalidQualificationReport { .. }
            ))
        ));

        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join("manifest.json"))?)?;
        assert_eq!(manifest["test_run"], "failed");
        assert_eq!(
            manifest["missing_required_components"],
            serde_json::json!(["protobuf-definitions.json"])
        );
        Ok(())
    }

    #[test]
    fn a_failed_run_keeps_its_error_when_its_report_also_fails() -> TestResult {
        let root = workspace_root();
        let scratch = TemporaryDirectory::new("test-runner-failed-report")?;
        let directory = scratch.path().join("qualification");
        let report = report::ReportSession::prepare(&root, Some(&directory))?
            .ok_or("missing report session")?;
        std::fs::write(
            directory
                .join(soular_test_support::QualificationComponent::ProtobufDefinitions.file_name()),
            b"not JSON",
        )?;
        let result = finish_run(
            Some(&report),
            &root,
            &BTreeSet::from([Suite::Schemas]),
            &arguments(),
            Err(TestError::FailedTests {
                failed: vec!["soular-example example".to_owned()],
            }
            .into()),
        );
        assert!(
            matches!(result, Err(XtaskError::Test(TestError::FailedTests { .. }))),
            "{result:?}"
        );
        Ok(())
    }

    #[test]
    fn a_report_directory_inside_the_repository_leaves_the_tree_committed() -> TestResult {
        let scratch = TemporaryDirectory::new("test-runner-report-in-repository")?;
        let root = scratch.path();
        let status = process::run(
            Command::new("git")
                .current_dir(root)
                .args(["init", "--quiet"]),
            "git",
        )?;
        process::require_success("git", status)?;
        std::fs::write(root.join(".git/info/exclude"), "target/\n")?;
        let status = process::run(
            Command::new("git").current_dir(root).args([
                "-c",
                "user.name=soular",
                "-c",
                "user.email=soular@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "--allow-empty",
                "--message",
                "empty",
            ]),
            "git",
        )?;
        process::require_success("git", status)?;
        let directory = root.join("qualification/run");
        let report = report::ReportSession::prepare(root, Some(&directory))?
            .ok_or("missing report session")?;
        std::fs::write(
            directory
                .join(soular_test_support::QualificationComponent::SourceInventory.file_name()),
            br#"{"schema_version":1}"#,
        )?;
        report.finish(root, &BTreeSet::from([Suite::Logic]), &arguments(), &Ok(()))?;
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join("manifest.json"))?)?;
        assert_eq!(manifest["source_binding"], "committed_tree");
        Ok(())
    }

    #[test]
    fn the_runner_starts_the_cargo_that_runs_it() -> TestResult {
        let cargo_program = std::env::var_os("CARGO").ok_or("CARGO is not set")?;
        let programs: Vec<_> = CARGO_CHECKS
            .iter()
            .map(|check| {
                check
                    .command(
                        Path::new("root"),
                        Path::new("build"),
                        Path::new("documentation"),
                        limits(1, None),
                    )
                    .get_program()
                    .to_owned()
            })
            .collect();
        assert_eq!(programs, vec![cargo_program; CARGO_CHECKS.len()]);
        Ok(())
    }

    #[test]
    fn replay_selection_rejects_unknown_cases_and_empty_intersections() -> TestResult {
        let corpus = Corpus::new(
            Manifest {
                demos: [1_u32, 2]
                    .map(|version| {
                        ManifestEntry::from_content(
                            MatchId(u64::from(version)),
                            GameVersion(version),
                            &version.to_le_bytes(),
                        )
                    })
                    .to_vec(),
            },
            Path::new("missing test fixtures"),
        );
        let mut options = arguments();
        options.game_versions = vec![GameVersion(1), GameVersion(99)];
        assert!(selected_demos(&corpus, &options).is_err());
        options.game_versions = vec![GameVersion(1)];
        options.match_ids = vec![MatchId(2)];
        assert!(selected_demos(&corpus, &options).is_err());
        options.match_ids = vec![MatchId(1)];
        assert_eq!(selected_demos(&corpus, &options)?.len(), 1);
        options.match_ids = vec![MatchId(99)];
        assert!(selected_demos(&corpus, &options).is_err());
        Ok(())
    }

    #[test]
    fn absent_filters_remove_inherited_scope_instead_of_setting_empty_values() {
        let mut command = Command::new("test");
        configure(&mut command, &arguments(), limits(1, None));
        let variables: BTreeMap<_, _> = command.get_envs().collect();
        assert_eq!(
            variables[std::ffi::OsStr::new(soular_corpus::TEST_GAME_VERSIONS_VARIABLE)],
            None
        );
        assert_eq!(
            variables[std::ffi::OsStr::new(soular_corpus::TEST_MATCH_IDS_VARIABLE)],
            None
        );
    }

    #[test]
    fn every_cargo_check_that_resolves_dependencies_is_offline_locked_and_bounded() {
        let limits = limits(12, Some(18 << 30));
        let arguments: Vec<String> = CARGO_CHECKS
            .iter()
            .map(|check| check.arguments(limits).join(" "))
            .collect();
        assert_eq!(
            arguments,
            [
                "fmt --all --check",
                "clippy --workspace --all-targets --offline --locked --jobs 9 -- -D warnings",
                "clippy -p soular-app --all-targets --features frame-bench --offline --locked --jobs 9 -- -D warnings",
                "doc --workspace --no-deps --offline --locked --jobs 6",
                "shear --offline --locked",
                "test --workspace --doc --offline --locked --jobs 6",
                "clippy --target x86_64-pc-windows-gnullvm -p soular-schema-builder -p soular-steam-stub -p soular-app --all-targets --offline --locked --jobs 9 -- -D warnings",
            ]
        );
    }

    #[test]
    fn the_cargo_xtask_alias_cannot_rewrite_the_lock_file() -> TestResult {
        let config = std::fs::read_to_string(workspace_root().join(".cargo/config.toml"))?;
        let alias = config
            .lines()
            .find(|line| line.starts_with("xtask ="))
            .ok_or("missing xtask alias")?;
        assert!(
            alias.split_whitespace().any(|word| word == "--locked"),
            "{alias}"
        );
        Ok(())
    }

    #[test]
    fn the_cargo_xtask_alias_shows_its_build() -> TestResult {
        let config = std::fs::read_to_string(workspace_root().join(".cargo/config.toml"))?;
        let alias = config
            .lines()
            .find(|line| line.starts_with("xtask ="))
            .ok_or("missing xtask alias")?;
        assert!(!alias.contains("--quiet"), "{alias}");
        Ok(())
    }

    #[test]
    fn the_workspace_metadata_call_is_offline_and_locked() {
        assert!(METADATA_ARGUMENTS.ends_with(&["--offline", "--locked"]));
    }

    #[test]
    fn only_test_executables_of_workspace_packages_are_test_binaries() -> TestResult {
        let packages = BTreeMap::from([("app-id".to_owned(), "soular-app".to_owned())]);
        let output = br#"{"reason":"compiler-artifact","package_id":"app-id","executable":"/build/soular-app","target":{"name":"soular-app"},"profile":{"test":false}}
{"reason":"compiler-artifact","package_id":"app-id","executable":"/build/soular_app-1","target":{"name":"soular-app"},"profile":{"test":true}}
{"reason":"compiler-artifact","package_id":"dependency-id","executable":"/build/dependency-1","target":{"name":"dependency"},"profile":{"test":true}}
{"reason":"build-finished","success":true}
"#;
        assert_eq!(
            test_binaries(output, &packages)?,
            [TestBinary {
                package: "soular-app".to_owned(),
                name: "soular-app".to_owned(),
                path: PathBuf::from("/build/soular_app-1"),
            }]
        );
        Ok(())
    }

    #[test]
    fn full_only_tests_need_full_and_gate_tests_give_way_to_their_checks() -> TestResult {
        let binary = |package: &str, name: &str| TestBinary {
            package: package.to_owned(),
            name: name.to_owned(),
            path: PathBuf::new(),
        };
        let docs_gate = "docs_command::tests::the_repository_docs_pass_the_check";
        let xtask = binary("soular-xtask", "soular-xtask");
        let xtask_tests = [
            classify::SOURCE_REBUILD_TEST.to_owned(),
            docs_gate.to_owned(),
        ];
        let definitions = binary("soular-definitions", "definitions");
        let integrity_gate = ["store::the_committed_game_data_has_no_problem".to_owned()];
        let suites = BTreeSet::from(Suite::ALL);
        let mut options = arguments();
        let mut counts = BTreeMap::new();
        assert_eq!(
            select_tests(&xtask, &xtask_tests, &suites, &options, &mut counts)?,
            [docs_gate]
        );
        assert_eq!(
            select_tests(
                &definitions,
                &integrity_gate,
                &suites,
                &options,
                &mut counts
            )?,
            Vec::<String>::new()
        );
        options.is_full = true;
        assert_eq!(
            select_tests(&xtask, &xtask_tests, &suites, &options, &mut counts)?,
            [classify::SOURCE_REBUILD_TEST]
        );
        assert_eq!(
            select_tests(
                &definitions,
                &integrity_gate,
                &suites,
                &options,
                &mut counts
            )?,
            Vec::<String>::new()
        );
        Ok(())
    }

    #[test]
    fn a_failed_run_is_recorded_as_failed() -> TestResult {
        let root = workspace_root();
        let scratch = TemporaryDirectory::new("test-runner-failed-run")?;
        let directory = scratch.path().join("qualification");
        let report = report::ReportSession::prepare(&root, Some(&directory))?
            .ok_or("missing report session")?;
        std::fs::write(
            directory
                .join(soular_test_support::QualificationComponent::SourceInventory.file_name()),
            br#"{"schema_version":1}"#,
        )?;
        report.finish(
            &root,
            &BTreeSet::from([Suite::Logic]),
            &arguments(),
            &Err(TestError::FailedTests {
                failed: vec!["soular-example example".to_owned()],
            }
            .into()),
        )?;
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join("manifest.json"))?)?;
        assert_eq!(manifest["test_run"], "failed");
        Ok(())
    }

    #[test]
    fn only_the_documentation_check_writes_to_its_own_directory() {
        let fresh: Vec<&str> = CARGO_CHECKS
            .iter()
            .filter(|check| {
                check
                    .command(
                        Path::new("root"),
                        Path::new("build"),
                        Path::new("documentation"),
                        limits(1, None),
                    )
                    .get_envs()
                    .any(|(name, value)| {
                        name == "CARGO_TARGET_DIR"
                            && value == Some(std::ffi::OsStr::new("documentation"))
                    })
            })
            .map(|check| check.subcommand[0])
            .collect();
        assert_eq!(fresh, ["doc"]);
    }

    #[test]
    fn a_filtered_run_says_it_is_partial_and_a_whole_run_does_not() {
        assert_eq!(partial_qualification(80, 80), None);
        assert_eq!(
            partial_qualification(6, 80).as_deref(),
            Some(
                "partial qualification: the replay filters select 6 of 80 corpus demos; a test of a demo they leave out passes without reading it"
            )
        );
    }

    #[test]
    fn a_child_cannot_write_or_force_a_snapshot() {
        let mut command = Command::new("test");
        configure(&mut command, &arguments(), limits(1, None));
        let variables: BTreeMap<_, _> = command.get_envs().collect();
        assert_eq!(
            variables[std::ffi::OsStr::new("INSTA_UPDATE")],
            Some(std::ffi::OsStr::new("no"))
        );
        assert_eq!(variables[std::ffi::OsStr::new("INSTA_FORCE_PASS")], None);
    }

    #[test]
    fn a_child_cannot_write_screenshots() {
        let mut command = Command::new("test");
        configure(&mut command, &arguments(), limits(1, None));
        let variables: BTreeMap<_, _> = command.get_envs().collect();
        assert_eq!(
            variables.get(std::ffi::OsStr::new(
                soular_test_support::SCREENSHOT_DIRECTORY_VARIABLE
            )),
            Some(&None)
        );
    }

    #[test]
    fn a_child_cannot_skip_missing_demos_or_game_files() {
        let mut command = Command::new("test");
        configure(&mut command, &arguments(), limits(1, None));
        let variables: BTreeMap<_, _> = command.get_envs().collect();
        for variable in [
            soular_corpus::SKIP_MISSING_DEMOS_VARIABLE,
            soular_test_support::SKIP_MISSING_GAME_VARIABLE,
        ] {
            assert_eq!(
                variables[std::ffi::OsStr::new(variable)],
                None,
                "{variable}"
            );
        }
    }

    #[test]
    fn a_child_receives_the_data_directories_as_absolute_paths() -> TestResult {
        let mut command = Command::new("test");
        export_absolute_paths(&mut command, |_| Some("relative/directory".into()));
        let variables: BTreeMap<_, _> = command.get_envs().collect();
        let expected = std::env::current_dir()?.join("relative/directory");
        for variable in DATA_DIRECTORY_VARIABLES {
            assert_eq!(
                variables[std::ffi::OsStr::new(variable)],
                Some(expected.as_os_str()),
                "{variable}"
            );
        }
        Ok(())
    }

    #[test]
    fn each_test_binary_reads_the_prepared_directory_with_the_same_match_filter() -> TestResult {
        let directory = tempfile::tempdir()?;
        let options = parsed(&["--match-ids", "12,34"])?;
        let command = binary_command(
            Path::new("test"),
            &[],
            &options,
            limits(2, None),
            Some(directory.path()),
        );
        let variables: BTreeMap<_, _> = command.get_envs().collect();
        assert_eq!(
            variables[std::ffi::OsStr::new(soular_corpus::DEMOS_DIRECTORY_VARIABLE)],
            Some(directory.path().as_os_str())
        );
        assert_eq!(
            variables[std::ffi::OsStr::new(soular_corpus::TEST_MATCH_IDS_VARIABLE)],
            Some(std::ffi::OsStr::new("12,34"))
        );
        Ok(())
    }

    #[test]
    fn a_child_receives_the_resolved_job_count_and_memory_limit() {
        let mut command = Command::new("test");
        configure(&mut command, &arguments(), limits(3, Some(8 << 30)));
        let variables: BTreeMap<_, _> = command.get_envs().collect();
        assert_eq!(
            variables[std::ffi::OsStr::new(soular_jobs::JOBS_VARIABLE)],
            Some(std::ffi::OsStr::new("3"))
        );
        assert_eq!(
            variables[std::ffi::OsStr::new(soular_jobs::MEMORY_LIMIT_VARIABLE)],
            Some(std::ffi::OsStr::new("8589934592"))
        );
    }

    #[test]
    fn fewer_replays_at_once_get_a_longer_timeout_and_many_get_the_minimum() {
        let replay_timeout = |limits| timeout(limits, REPLAY_MEMORY_ESTIMATE_BYTES);
        assert_eq!(replay_timeout(limits(1, None)), SINGLE_JOB_TIMEOUT);
        assert_eq!(replay_timeout(limits(2, None)), SINGLE_JOB_TIMEOUT / 2);
        assert_eq!(replay_timeout(limits(64, None)), MIN_TIMEOUT);
        assert_eq!(
            replay_timeout(limits(12, Some(2 * REPLAY_MEMORY_ESTIMATE_BYTES))),
            SINGLE_JOB_TIMEOUT / 2
        );
    }

    #[test]
    fn a_single_compiler_job_gets_the_single_job_build_timeout() {
        let build_timeout = |limits| timeout(limits, COMPILER_MEMORY_ESTIMATE_BYTES);
        assert_eq!(build_timeout(limits(1, None)), SINGLE_JOB_TIMEOUT);
        assert_eq!(
            build_timeout(limits(12, Some(3 * COMPILER_MEMORY_ESTIMATE_BYTES))),
            SINGLE_JOB_TIMEOUT / 3
        );
    }

    #[test]
    fn a_timed_out_child_counts_as_failed_and_the_run_goes_on() -> TestResult {
        let mut command = Command::new("sleep");
        command.arg("30");
        let mut failed = Vec::new();
        run_child(
            &mut command,
            "sleep",
            Duration::from_millis(50),
            &mut failed,
        )?;
        run_child(&mut Command::new("true"), "true", MIN_TIMEOUT, &mut failed)?;
        assert_eq!(failed, ["sleep"]);
        Ok(())
    }

    #[test]
    fn the_run_names_each_failed_child() -> TestResult {
        let mut failed = Vec::new();
        for name in ["soular-demo demo", "cargo clippy --workspace --all-targets"] {
            run_child(&mut Command::new("false"), name, MIN_TIMEOUT, &mut failed)?;
        }
        assert_eq!(
            TestError::FailedTests { failed }.to_string(),
            "2 test binaries or checks failed: soular-demo demo; cargo clippy --workspace --all-targets"
        );
        Ok(())
    }

    #[test]
    fn multiple_exact_filters_select_only_the_requested_cases() -> TestResult {
        let directory = TemporaryDirectory::new("test-runner-exact-filters")?;
        let names = [
            "test_command::tests::replay_selection_rejects_unknown_cases_and_empty_intersections",
            "test_command::tests::absent_filters_remove_inherited_scope_instead_of_setting_empty_values",
        ];
        let output = process::capture(
            Command::new(std::env::current_exe()?)
                .args(["--list", "--format", "terse", "--exact"])
                .args(names),
            directory.path(),
            "test inventory",
        )?;
        let found: BTreeSet<_> = std::str::from_utf8(&output)?
            .lines()
            .filter_map(|line| line.strip_suffix(": test"))
            .collect();
        assert_eq!(found, names.into_iter().collect());
        Ok(())
    }
}
