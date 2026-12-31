use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use soular_ids::GameVersion;

use crate::artwork::has_replay_artwork;
use crate::database::usage::LibrarySummary;
use crate::diagnostics::SystemInfo;
use crate::diagnostics::graphics::GraphicsInfo;
use crate::diagnostics::performance::PerformanceSampler;
use crate::format::{Count, MISSING, Milliseconds, OrMissing, Seconds, memory_size, usage_percent};
use crate::logging::ReportError;

pub(super) fn debug_report(
    system: &SystemInfo,
    graphics: &GraphicsInfo,
    playback_fps: Option<f64>,
    game_version: Option<GameVersion>,
    failure: Option<String>,
    sampler: &PerformanceSampler,
) -> String {
    let mut report = String::from("# Soular debug information\n\n## Software\n");
    for (label, value) in versions_for(game_version) {
        let _ = writeln!(report, "- {label}: {value}");
    }
    if let Some(failure) = failure {
        let _ = writeln!(report, "- Replay failure: {failure}");
    }
    report.push_str("\n## System\n");
    for (label, value) in super::system::rows(Some(system)) {
        let _ = writeln!(report, "- {label}: {}", value.replace('\n', "; "));
    }
    report.push_str("\n## Graphics\n");
    for (label, value) in super::graphics::rows(graphics, playback_fps) {
        let _ = writeln!(report, "- {label}: {value}");
    }
    report.push_str("\n## Performance\n");
    let state = if sampler.is_collecting() {
        "Collecting"
    } else {
        "Stopped"
    };
    let _ = writeln!(report, "- Collection: {state}");
    if let Some(sample) = sampler.history.samples.back() {
        let _ = writeln!(
            report,
            "- Sample age: {}",
            Seconds(sample.at.elapsed().as_secs())
        );
        if let Some(bytes) = sample.ram {
            let _ = writeln!(report, "- Resident memory: {}", memory_size(bytes));
        }
        if let Some(peak) = sampler.history.peak_ram {
            let _ = writeln!(report, "- Peak observed memory: {}", memory_size(peak));
        }
        if let Some(cpu) = sample.cpu {
            let _ = writeln!(
                report,
                "- Process CPU (machine capacity): {}",
                usage_percent(cpu)
            );
        }
        if let Some(frames) = sampler
            .history
            .last_playback_sample(crate::diagnostics::performance::HISTORY_RETENTION)
            .and_then(|s| s.frames)
        {
            let _ = writeln!(
                report,
                "- Last sampled playback frame interval (p95): {}",
                Milliseconds(frames.p95_ms)
            );
        }
        for adapter in &sampler.adapters {
            if let Some(percent) = adapter.percent {
                let _ = writeln!(
                    report,
                    "- Process GPU ({}): {}",
                    adapter.name,
                    usage_percent(percent)
                );
            }
        }
    }
    report
}

pub(super) fn finish(
    mut report: String,
    library: Option<&LibrarySummary>,
    errors: &[ReportError],
) -> String {
    report.push_str("\n## Library\n");
    if let Some(library) = library {
        let _ = writeln!(report, "- Saved matches: {}", Count(library.matches));
        let _ = writeln!(
            report,
            "- Oldest match ID: {}",
            OrMissing(library.oldest_match_id.as_deref())
        );
        let _ = writeln!(
            report,
            "- Oldest match data revision: {}",
            OrMissing(library.oldest_revision)
        );
    } else {
        report.push_str("- Library unavailable\n");
    }
    report.push_str("\n## Recent errors\n");
    if errors.is_empty() {
        report.push_str("- None recorded this session\n");
    }
    for error in errors {
        let at = DateTime::<Utc>::from(error.at);
        let _ = writeln!(
            report,
            "- {} {} {} — {}",
            at.format("%Y-%m-%d %H:%M:%S UTC"),
            error.level,
            error.event,
            error.description
        );
    }
    report
}

fn versions_for(game_version: Option<GameVersion>) -> [(&'static str, String); 6] {
    let replay = game_version.map_or_else(|| "No replay open".into(), |v| v.to_string());
    let portraits = env!("SOULAR_PORTRAIT_GAME_VERSION");
    let artwork = if game_version.is_some_and(|version| !has_replay_artwork(version)) {
        MISSING.to_owned()
    } else {
        replay.clone()
    };
    [
        ("Application version", env!("SOULAR_VERSION").to_owned()),
        ("Replay game version", replay),
        ("Map artwork", artwork.clone()),
        ("Ability artwork", artwork),
        ("Portrait bundle", portraits.to_owned()),
        (
            "Artwork manifest SHA-256",
            env!("SOULAR_ARTWORK_SHA256").to_owned(),
        ),
    ]
}
