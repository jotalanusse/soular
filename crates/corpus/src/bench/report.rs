use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value, json};

pub(crate) struct Timings {
    stage_names: Vec<&'static str>,
    round_durations: BTreeMap<&'static str, Vec<Duration>>,
    demo_durations: BTreeMap<(&'static str, String), Vec<Duration>>,
    checksums: BTreeMap<&'static str, u64>,
    corpus_size_bytes: u64,
}

impl Timings {
    pub(crate) fn new(stage_names: Vec<&'static str>) -> Self {
        Self {
            stage_names,
            round_durations: BTreeMap::new(),
            demo_durations: BTreeMap::new(),
            checksums: BTreeMap::new(),
            corpus_size_bytes: 0,
        }
    }

    pub(crate) fn record_demo_size(&mut self, size_bytes: u64) {
        self.corpus_size_bytes += size_bytes;
    }

    pub(crate) fn record(
        &mut self,
        round: usize,
        stage_name: &'static str,
        demo_name: &str,
        elapsed: Duration,
        checksum: u64,
    ) {
        let rounds = self.round_durations.entry(stage_name).or_default();
        if rounds.len() == round {
            rounds.push(Duration::ZERO);
        }
        rounds[round] += elapsed;
        self.demo_durations
            .entry((stage_name, demo_name.to_owned()))
            .or_default()
            .push(elapsed);
        let checksum_total = self.checksums.entry(stage_name).or_default();
        if round == 0 {
            *checksum_total = checksum_total
                .wrapping_mul(1_000_003)
                .wrapping_add(checksum);
        }
    }

    #[expect(
        clippy::print_stderr,
        reason = "a benchmark reports its progress and results on the terminal"
    )]
    pub(crate) fn print(&self) {
        eprintln!(
            "\n{:<25} {:>11} {:>11} {:>8} {:>10}  checksum",
            "stage", "median s", "min s", "spread", "MB/s"
        );
        for stage_name in &self.stage_names {
            let Some(rounds) = self.round_durations.get(stage_name) else {
                continue;
            };
            let mut seconds: Vec<f64> = rounds.iter().map(Duration::as_secs_f64).collect();
            let fastest_seconds = seconds.iter().copied().fold(f64::INFINITY, f64::min);
            let slowest_seconds = seconds.iter().copied().fold(0.0, f64::max);
            let median_seconds = median(&mut seconds);
            eprintln!(
                "{stage_name:<25} {median_seconds:>11.3} {fastest_seconds:>11.3} {:>7.1}% {:>10.0}  {:016x}",
                (slowest_seconds - fastest_seconds) / median_seconds * 100.0,
                megabytes(self.corpus_size_bytes) / median_seconds,
                self.checksums[stage_name]
            );
        }
    }

    pub(crate) fn write_json(&self, path: &Path) -> std::io::Result<()> {
        let seconds = |durations: &[Duration]| -> Value {
            durations
                .iter()
                .map(|duration| json!(duration.as_secs_f64()))
                .collect()
        };
        let rounds: Map<String, Value> = self
            .round_durations
            .iter()
            .map(|(stage_name, durations)| ((*stage_name).to_owned(), seconds(durations)))
            .collect();
        let demos: Map<String, Value> = self
            .demo_durations
            .iter()
            .map(|((stage_name, demo_name), durations)| {
                (format!("{stage_name}/{demo_name}"), seconds(durations))
            })
            .collect();
        let checksums: Map<String, Value> = self
            .checksums
            .iter()
            .map(|(stage_name, checksum)| {
                ((*stage_name).to_owned(), json!(format!("{checksum:016x}")))
            })
            .collect();
        let report = json!({ "rounds": rounds, "demos": demos, "checksums": checksums });
        std::fs::write(path, serde_json::to_string_pretty(&report)? + "\n")
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle_index = values.len() / 2;
    if values.len().is_multiple_of(2) {
        f64::midpoint(values[middle_index - 1], values[middle_index])
    } else {
        values[middle_index]
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a corpus is far below 2^52 bytes"
)]
fn megabytes(size_bytes: u64) -> f64 {
    size_bytes as f64 / 1e6
}
