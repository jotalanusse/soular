use std::io::{self, Write};
use std::time::Instant;

use soular_analysis::{Metric, ObjectiveMetric, Observation, PlayerMetric, ReplayPlan};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let path = arguments.next().ok_or("expected a replay path")?;
    let mode = arguments.next();
    let metrics = match mode.as_deref().and_then(std::ffi::OsStr::to_str) {
        None | Some("all") => vec![
            PlayerMetric::Deaths.into(),
            PlayerMetric::Kills.into(),
            PlayerMetric::Assists.into(),
            ObjectiveMetric::MidBossSpawns.into(),
        ],
        Some("deaths") => vec![PlayerMetric::Deaths.into()],
        Some("credit") => vec![PlayerMetric::Kills.into(), PlayerMetric::Assists.into()],
        Some("boss") => vec![ObjectiveMetric::MidBossSpawns.into()],
        Some(_) => return Err("expected all, deaths, credit, or boss".into()),
    };
    let started = Instant::now();
    let analysis = ReplayPlan::new(metrics.iter().copied()).open(path)?;
    let elapsed = started.elapsed();
    let mut output = io::stdout().lock();
    for metric in metrics {
        let total_count = match metric {
            Metric::Player(metric) => {
                total(analysis.player_series(metric).ok_or("no player series")?)
            }
            Metric::Objective(metric) => total(
                analysis
                    .objective_series(metric)
                    .ok_or("no objective series")?,
            ),
            Metric::TeamNetWorth | Metric::PlayerNetWorth | Metric::Roster => continue,
        };
        writeln!(output, "{metric:?} {total_count}")?;
    }
    writeln!(output, "{:?}", analysis.scan_statistics())?;
    writeln!(output, "elapsed_seconds {:.6}", elapsed.as_secs_f64())?;
    Ok(())
}

fn total<Subject>(observations: &[Observation<Subject>]) -> u64 {
    observations
        .iter()
        .map(|observation| u64::from(observation.amount))
        .sum()
}
