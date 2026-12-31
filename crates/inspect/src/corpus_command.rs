use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::Args;
use schemars::JsonSchema;
use serde::Serialize;

use soular_corpus::{
    Corpus, CorpusDemo, CorpusError, DEFAULT_DEMOS_DIRECTORY, DEMOS_DIRECTORY_VARIABLE, DemoStatus,
    HashCheck, MANIFEST_PATH, SnapshotTracking, check_present_hashes, workspace_root,
};
use soular_demo::ids::GameVersion;
use soular_jobs::{JobCount, MemoryLimit, ResourceLimits};

use crate::cli::PageArguments;
use crate::error::{ExitStatus, InspectError};
use crate::output::{Page, TextTable, cell_or_dash};
use crate::subcommand::{SubcommandKind, SubcommandOutput, SubcommandReport};

const BYTES_PER_MEBIBYTE: u64 = 1 << 20;

#[derive(Debug, Args)]
pub(crate) struct CorpusArguments {
    #[arg(
        long = "manifest",
        id = "manifest",
        value_name = "PATH",
        help = "Path to the corpus manifest. Default: corpus/manifest.toml in the workspace"
    )]
    pub(crate) manifest_path: Option<PathBuf>,
    #[arg(
        long,
        env = DEMOS_DIRECTORY_VARIABLE,
        help = "Directory that holds the demo files. Default: demos in the workspace"
    )]
    pub(crate) demos_directory: Option<PathBuf>,
    #[arg(
        long = "check-hashes",
        id = "check_hashes",
        help = "Read every present demo in full and compare its SHA-256 with the manifest"
    )]
    pub(crate) should_check_hashes: bool,
    #[arg(
        long,
        env = soular_jobs::JOBS_VARIABLE,
        value_name = "COUNT",
        allow_negative_numbers = true,
        help = "Demos hashed at once, or a negative number of available threads to leave free [default: every available thread]"
    )]
    pub(crate) jobs: Option<JobCount>,
    #[arg(
        long,
        env = soular_jobs::MEMORY_LIMIT_VARIABLE,
        value_name = "SIZE",
        help = "Memory the hashes running at once may be estimated to use: bytes with optional K, M, G or T suffix, or percentage of the available memory [default: memory available at the start]"
    )]
    pub(crate) memory_limit: Option<MemoryLimit>,
    #[command(flatten)]
    pub(crate) page: PageArguments,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CorpusOutput {
    demo_count: usize,
    present_demo_count: usize,
    missing_demo_count: usize,
    size_mismatch_demo_count: usize,
    tracked_demo_count: usize,
    has_checked_hashes: bool,
    hash_mismatch_demo_count: usize,
    game_versions: Vec<GameVersionOutput>,
    #[serde(flatten)]
    demos: Page<DemoOutput>,
}

impl SubcommandOutput for CorpusOutput {
    const KIND: SubcommandKind = SubcommandKind::Corpus;

    fn render_human(&self) -> String {
        let mut lines = vec![format!(
            "{} demos: {} present, {} missing, {} size mismatch, {} tracked",
            self.demo_count,
            self.present_demo_count,
            self.missing_demo_count,
            self.size_mismatch_demo_count,
            self.tracked_demo_count
        )];
        if self.has_checked_hashes {
            lines.push(format!(
                "hashes checked for {} present demos: {} mismatch",
                self.present_demo_count, self.hash_mismatch_demo_count
            ));
        }
        let versions: Vec<String> = self
            .game_versions
            .iter()
            .map(|version| format!("{} ({})", version.game_version, version.demo_count))
            .collect();
        lines.push(format!("game versions: {}", versions.join(", ")));
        lines.push(self.demos.summary_text());
        lines.push(String::new());

        let mut table = TextTable::new(vec![
            "MATCH ID",
            "GAME VERSION",
            "RAW MIB",
            "SNAPSHOTS",
            "STATUS",
            "HASH",
        ]);
        for demo in &self.demos.items {
            table.push_row(vec![
                demo.match_id.to_string(),
                demo.game_version.to_string(),
                (demo.size_bytes / BYTES_PER_MEBIBYTE).to_string(),
                demo.snapshots.to_owned(),
                demo.status.to_owned(),
                cell_or_dash(demo.hash_check),
            ]);
        }
        lines.push(table.render());
        lines.join("\n")
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct GameVersionOutput {
    game_version: u32,
    demo_count: usize,
    tracked_demo_count: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
struct DemoOutput {
    file_name: String,
    match_id: u64,
    game_version: u32,
    size_bytes: u64,
    snapshots: &'static str,
    status: &'static str,
    actual_size_bytes: Option<u64>,
    hash_check: Option<&'static str>,
    actual_sha256: Option<String>,
}

pub(crate) fn run(
    arguments: &CorpusArguments,
) -> Result<SubcommandReport<CorpusOutput>, InspectError> {
    let manifest_path = arguments
        .manifest_path
        .clone()
        .unwrap_or_else(|| workspace_root().join(MANIFEST_PATH));
    let demos_directory = arguments
        .demos_directory
        .clone()
        .unwrap_or_else(|| workspace_root().join(DEFAULT_DEMOS_DIRECTORY));
    let corpus = Corpus::open(&manifest_path, &demos_directory)?;
    let subcommand_output = build_output(&corpus, arguments)?;
    if subcommand_output.missing_demo_count > 0 {
        tracing::warn!(
            missing_demo_count = subcommand_output.missing_demo_count,
            demos_directory = %demos_directory.display(),
            "some demos are missing"
        );
    }
    let has_check_failed = subcommand_output.size_mismatch_demo_count > 0
        || subcommand_output.hash_mismatch_demo_count > 0;
    Ok(SubcommandReport {
        game_version: None,
        output: subcommand_output,
        exit_status: if has_check_failed {
            ExitStatus::CheckFailed
        } else {
            ExitStatus::Success
        },
    })
}

fn build_output(
    corpus: &Corpus,
    arguments: &CorpusArguments,
) -> Result<CorpusOutput, InspectError> {
    let demos = corpus.demos()?;
    let count_status = |is_wanted: fn(&DemoStatus) -> bool| {
        demos.iter().filter(|demo| is_wanted(&demo.status)).count()
    };
    let hash_checks = if arguments.should_check_hashes {
        let limits = ResourceLimits::resolve(arguments.jobs, arguments.memory_limit)
            .map_err(CorpusError::from)?;
        check_present_hashes(&demos, limits)?
    } else {
        vec![None; demos.len()]
    };
    let hash_mismatch_demo_count = hash_checks
        .iter()
        .filter(|hash_check| matches!(hash_check, Some(HashCheck::Mismatch { .. })))
        .count();
    let demo_outputs: Vec<DemoOutput> = demos.iter().zip(hash_checks).map(demo_output).collect();
    Ok(CorpusOutput {
        demo_count: demos.len(),
        present_demo_count: count_status(|status| *status == DemoStatus::Present),
        missing_demo_count: count_status(|status| *status == DemoStatus::Missing),
        size_mismatch_demo_count: count_status(|status| {
            matches!(status, DemoStatus::SizeMismatch { .. })
        }),
        tracked_demo_count: demos
            .iter()
            .filter(|demo| demo.manifest_entry.snapshot_tracking == SnapshotTracking::Tracked)
            .count(),
        has_checked_hashes: arguments.should_check_hashes,
        hash_mismatch_demo_count,
        game_versions: game_version_outputs(&demos),
        demos: Page::from_items(demo_outputs, arguments.page),
    })
}

fn demo_output((demo, hash_check): (&CorpusDemo, Option<HashCheck>)) -> DemoOutput {
    let actual_size_bytes = match demo.status {
        DemoStatus::SizeMismatch { actual_size_bytes } => Some(actual_size_bytes),
        DemoStatus::Present | DemoStatus::Missing => None,
    };
    let actual_sha256 = match &hash_check {
        Some(HashCheck::Mismatch { actual_sha256 }) => Some(actual_sha256.to_string()),
        Some(HashCheck::Match) | None => None,
    };
    DemoOutput {
        file_name: demo.path.file_name().map_or_else(
            || demo.file_name(),
            |name| name.to_string_lossy().into_owned(),
        ),
        match_id: demo.manifest_entry.match_id.0,
        game_version: demo.manifest_entry.game_version.0,
        size_bytes: demo.manifest_entry.size_bytes,
        snapshots: demo.manifest_entry.snapshot_tracking.as_str(),
        status: demo.status.as_str(),
        actual_size_bytes,
        hash_check: hash_check.as_ref().map(HashCheck::as_str),
        actual_sha256,
    }
}

fn game_version_outputs(demos: &[CorpusDemo]) -> Vec<GameVersionOutput> {
    let mut versions: BTreeMap<GameVersion, GameVersionOutput> = BTreeMap::new();
    for demo in demos {
        let version =
            versions
                .entry(demo.manifest_entry.game_version)
                .or_insert(GameVersionOutput {
                    game_version: demo.manifest_entry.game_version.0,
                    demo_count: 0,
                    tracked_demo_count: 0,
                });
        version.demo_count += 1;
        if demo.manifest_entry.snapshot_tracking == SnapshotTracking::Tracked {
            version.tracked_demo_count += 1;
        }
    }
    versions.into_values().collect()
}
