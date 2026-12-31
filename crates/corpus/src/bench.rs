mod report;

use std::error::Error;
use std::hash::Hasher;
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use crate::bench::report::Timings;
use crate::{Corpus, CorpusDemo, DemoStatus};

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// One timed pass of a corpus bench over a demo prepared before timing.
#[derive(Debug)]
pub struct Stage<PreparedDemo> {
    pub name: &'static str,
    /// Reads the prepared demo and gives a checksum of what it computed.
    pub run: fn(&PreparedDemo) -> StageResult,
}

pub type StageResult = Result<u64, Box<dyn Error>>;

/// FNV-1a, so checksums agree across builds and runs.
#[derive(Debug)]
pub struct StableHasher(u64);

impl Default for StableHasher {
    fn default() -> Self {
        Self(FNV_OFFSET_BASIS)
    }
}

impl Hasher for StableHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(FNV_PRIME);
        }
    }
}

/// Times the stages `SOULAR_BENCH_STAGES` selects over the present corpus demos and prints
/// one row per stage; `none` only prepares the demos, for instruction-count subtraction.
///
/// Each demo is prepared before timing, in every round. The stages rotate by one each round.
/// The checksum of a stage folds its checksums of the first round, so it must agree across builds.
#[expect(
    clippy::print_stderr,
    reason = "a benchmark reports its progress and results on the terminal"
)]
pub fn run_stages<PreparedDemo>(
    stages: &[Stage<PreparedDemo>],
    prepare: fn(&Path) -> Result<PreparedDemo, Box<dyn Error>>,
) {
    let round_count = count_setting("SOULAR_BENCH_ROUNDS", 3);
    let max_demos = count_setting("SOULAR_BENCH_DEMOS", usize::MAX);
    let stages = wanted_stages(stages);
    let corpus = match Corpus::open_workspace() {
        Ok(corpus) => corpus,
        Err(error) => {
            eprintln!("cannot open the corpus: {error}; skipping");
            return;
        }
    };
    let demos: Vec<CorpusDemo> = corpus
        .demos()
        .unwrap_or_else(|error| panic!("cannot inspect the corpus: {error}"))
        .into_iter()
        .filter(|demo| demo.status == DemoStatus::Present)
        .take(max_demos)
        .collect();
    if demos.is_empty() {
        eprintln!("no corpus demos present; skipping");
        return;
    }
    eprintln!(
        "{} stages x {} demos x {round_count} rounds",
        stages.len(),
        demos.len()
    );
    let mut timings = Timings::new(stages.iter().map(|stage| stage.name).collect());
    for round in 0..round_count {
        for corpus_demo in &demos {
            let name = corpus_demo.file_name();
            let demo = match prepare(&corpus_demo.path) {
                Ok(demo) => demo,
                Err(error) => panic!("{name}: {error}"),
            };
            if round == 0 {
                timings.record_demo_size(corpus_demo.manifest_entry.size_bytes);
            }
            for stage in stages
                .iter()
                .cycle()
                .skip(round % stages.len().max(1))
                .take(stages.len())
            {
                let started = Instant::now();
                let checksum = match (stage.run)(black_box(&demo)) {
                    Ok(checksum) => checksum,
                    Err(error) => panic!("{} on {name}: {error}", stage.name),
                };
                let elapsed = started.elapsed();
                black_box(checksum);
                timings.record(round, stage.name, &name, elapsed, checksum);
            }
        }
        eprintln!("round {} of {round_count} done", round + 1);
    }
    timings.print();
    if let Some(output_path) = setting("SOULAR_BENCH_OUTPUT")
        && let Err(error) = timings.write_json(Path::new(&output_path))
    {
        eprintln!("cannot write {output_path}: {error}");
    }
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn count_setting(name: &str, default: usize) -> usize {
    setting(name).map_or(default, |value| match value.parse() {
        Ok(setting_value) => setting_value,
        Err(error) => panic!("{name}={value} is not a count: {error}"),
    })
}

fn wanted_stages<PreparedDemo>(stages: &[Stage<PreparedDemo>]) -> Vec<&Stage<PreparedDemo>> {
    let Some(value) = setting("SOULAR_BENCH_STAGES") else {
        return stages.iter().collect();
    };
    if value == "none" {
        return Vec::new();
    }
    value
        .split(',')
        .map(|stage_name| {
            stages
                .iter()
                .find(|stage| stage.name == stage_name)
                .unwrap_or_else(|| {
                    let known: Vec<&str> = stages.iter().map(|stage| stage.name).collect();
                    panic!("SOULAR_BENCH_STAGES names an unknown stage {stage_name:?}; the stages are {known:?}")
                })
        })
        .collect()
}
