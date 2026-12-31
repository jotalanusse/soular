use std::hint::black_box;
use std::io::{self, Write};
use std::time::Instant;

use soular_analysis::{GameTick, Metric, PlayerMetric, ReplayPlan, SpatialDetail};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let path = arguments.next().ok_or("expected a replay path")?;
    let mode = arguments
        .next()
        .ok_or("expected baseline, core or troopers")?;
    let plan = ReplayPlan::new([
        Metric::TeamNetWorth,
        Metric::PlayerNetWorth,
        Metric::Roster,
        PlayerMetric::Kills.into(),
        PlayerMetric::Deaths.into(),
        PlayerMetric::Assists.into(),
    ]);
    let plan = match mode.to_str() {
        Some("baseline") => plan,
        Some("core") => plan.with_spatial(SpatialDetail::Core),
        Some("troopers") => plan.with_spatial(SpatialDetail::WithTroopers),
        _ => return Err("expected baseline, core or troopers".into()),
    };
    let started = Instant::now();
    let replay = plan.open(path)?;
    let mut output = io::stdout().lock();
    writeln!(output, "scan_ms {}", started.elapsed().as_millis())?;
    writeln!(output, "scan {:?}", replay.scan_statistics())?;
    if let Some(map) = replay.spatial() {
        let range = replay.bounds();
        let tick_count = range.victory_tick.0 - range.first_tick.0 + 1;
        let mut seed = 0_u32;
        let mut samples = Vec::with_capacity(2048);
        let mut marker_count = 0;
        for _ in 0..samples.capacity() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let tick = GameTick(range.first_tick.0 + seed % tick_count);
            let started = Instant::now();
            let frame = black_box(map.frame_at(tick)).ok_or("missing in-range frame")?;
            samples.push(started.elapsed().as_nanos());
            marker_count += frame.players.len() + frame.objectives.len() + frame.troopers.len();
        }
        samples.sort_unstable();
        writeln!(output, "index_bytes {}", map.index_size_bytes())?;
        writeln!(output, "seek_median_ns {}", samples[samples.len() / 2])?;
        writeln!(output, "seek_p95_ns {}", samples[samples.len() * 95 / 100])?;
        writeln!(output, "markers {marker_count}")?;
    }
    Ok(())
}
