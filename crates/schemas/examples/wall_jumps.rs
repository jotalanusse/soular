#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "an example program prints its table to standard output and each failure to standard error"
)]

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::path::Path;

use soular_corpus::{Corpus, DemoSelection, in_parallel};
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityChangeKind, EntityOptions};
use soular_demo::ids::{EntityIndex, EntitySerial, GameVersion};
use soular_schemas::{ViewClass, ViewSet, with_view_set};

type Result<Success> = std::result::Result<Success, Box<dyn Error + Send + Sync>>;

#[derive(Debug, Default)]
struct DemoCounts {
    wall_jump_count: u64,
    transition_counts: BTreeMap<(i8, i8), u64>,
}

fn count_wall_jumps(path: &Path) -> Result<DemoCounts> {
    let demo = Demo::open(path)?;
    let view_set = ViewSet::from_game_version(demo.info().game_version)
        .ok_or("no view set for the demo's game version")?;
    with_view_set!(view_set, views => {
        let options = EntityOptions {
            classes: ClassFilter::only([views::classes::CCitadel_Ability_Jump::NAME]),
            ..EntityOptions::default()
        };
        let mut reader = demo.into_entity_reader(options);
        let mut last_consecutive_jump_counts: HashMap<(EntityIndex, EntitySerial), i8> =
            HashMap::new();
        let mut counts = DemoCounts::default();
        while reader.next_header()?.is_some() {
            let Some(entities) = reader.entities() else {
                continue;
            };
            for change in reader.entity_changes() {
                let Some(jump) = entities
                    .get(change.entity_index())
                    .and_then(views::CCitadel_Ability_Jump::from_entity)
                else {
                    continue;
                };
                let consecutive_jump_count = jump.m_nConsecutiveWallJumps();
                let previous = last_consecutive_jump_counts.insert(
                    (change.entity_index(), change.serial_number()),
                    consecutive_jump_count,
                );
                if change.kind() != EntityChangeKind::Updated {
                    continue;
                }
                let Some(previous) =
                    previous.filter(|previous| *previous != consecutive_jump_count)
                else {
                    continue;
                };
                *counts
                    .transition_counts
                    .entry((previous, consecutive_jump_count))
                    .or_default() += 1;
                if consecutive_jump_count > previous.max(0) {
                    counts.wall_jump_count +=
                        u64::try_from(consecutive_jump_count - previous.max(0))?;
                }
            }
        }
        Ok(counts)
    })
}

fn main() -> Result<()> {
    let demos = Corpus::open_workspace()?.present_demos(DemoSelection::All)?;
    let results = in_parallel(&demos, |demo| count_wall_jumps(&demo.path))?;
    let mut per_version: BTreeMap<GameVersion, (u64, usize)> = BTreeMap::new();
    let mut transitions: BTreeMap<(i8, i8), u64> = BTreeMap::new();
    let mut total_wall_jump_count = 0;
    println!("{:<16} {:>8} {:>11}", "DEMO", "VERSION", "WALL JUMPS");
    for (demo, result) in demos.iter().zip(results) {
        let counts = match result {
            Ok(counts) => counts,
            Err(error) => {
                eprintln!("{}: {error}", demo.file_name());
                continue;
            }
        };
        println!(
            "{:<16} {:>8} {:>11}",
            demo.file_name(),
            demo.manifest_entry.game_version.0,
            counts.wall_jump_count
        );
        let version_totals = per_version
            .entry(demo.manifest_entry.game_version)
            .or_default();
        version_totals.0 += counts.wall_jump_count;
        version_totals.1 += 1;
        total_wall_jump_count += counts.wall_jump_count;
        for (transition, transition_count) in counts.transition_counts {
            *transitions.entry(transition).or_default() += transition_count;
        }
    }
    println!();
    println!("{:>8} {:>6} {:>11}", "VERSION", "DEMOS", "WALL JUMPS");
    for (game_version, (wall_jump_count, demo_count)) in &per_version {
        println!(
            "{:>8} {demo_count:>6} {wall_jump_count:>11}",
            game_version.0
        );
    }
    println!();
    println!("value changes (old -> new: count):");
    for ((previous, consecutive_jump_count), transition_count) in &transitions {
        println!("  {previous:>3} -> {consecutive_jump_count:>3}: {transition_count}");
    }
    println!();
    println!(
        "total: {total_wall_jump_count} wall jumps in {} demos of {} versions",
        demos.len(),
        per_version.len()
    );
    Ok(())
}
