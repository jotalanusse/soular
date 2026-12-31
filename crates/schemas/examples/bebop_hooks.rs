#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "an example program prints its table to standard output and each failure to standard error"
)]

use std::collections::HashMap;
use std::error::Error;
use std::path::Path;

use soular_corpus::{Corpus, DemoSelection, in_parallel};
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityChangeKind, EntityOptions};
use soular_demo::ids::{EntityHandle, EntityIndex, EntitySerial};
use soular_schemas::{ViewClass, ViewSet, with_view_set};

type Result<Success> = std::result::Result<Success, Box<dyn Error + Send + Sync>>;

#[derive(Debug, Default, Clone, Copy)]
struct HookCounts {
    cast_count: usize,
    hit_count: usize,
    enemy_hit_count: usize,
    ally_hit_count: usize,
}

impl HookCounts {
    fn add(&mut self, other: Self) {
        self.cast_count += other.cast_count;
        self.hit_count += other.hit_count;
        self.enemy_hit_count += other.enemy_hit_count;
        self.ally_hit_count += other.ally_hit_count;
    }
}

#[derive(Debug, Clone, Copy)]
struct HookState {
    cast_completed_time_bits: u32,
    victim: EntityHandle,
}

fn count_hooks(path: &Path) -> Result<HookCounts> {
    let demo = Demo::open(path)?;
    let view_set = ViewSet::from_game_version(demo.info().game_version)
        .ok_or("no view set for the demo's game version")?;
    with_view_set!(view_set, views => {
        let options = EntityOptions {
            classes: ClassFilter::only([
                views::classes::CCitadel_Ability_Hook::NAME,
                views::classes::CCitadelPlayerPawn::NAME,
            ]),
            ..EntityOptions::default()
        };
        let mut reader = demo.into_entity_reader(options);
        let mut last_states: HashMap<(EntityIndex, EntitySerial), HookState> = HashMap::new();
        let mut counts = HookCounts::default();
        while reader.next_header()?.is_some() {
            let Some(entities) = reader.entities() else {
                continue;
            };
            for change in reader.entity_changes() {
                let Some(hook) = entities
                    .get(change.entity_index())
                    .and_then(views::CCitadel_Ability_Hook::from_entity)
                else {
                    continue;
                };
                let cast_completed_time = hook.m_flCastCompletedTime().0;
                let victim = hook.m_hHookVictim();
                let state = HookState {
                    cast_completed_time_bits: cast_completed_time.to_bits(),
                    victim: victim.handle,
                };
                let previous = last_states.insert((change.entity_index(), change.serial_number()), state);
                if change.kind() != EntityChangeKind::Updated {
                    continue;
                }
                let Some(previous) = previous else {
                    continue;
                };
                if cast_completed_time > 0.0
                    && state.cast_completed_time_bits != previous.cast_completed_time_bits
                {
                    counts.cast_count += 1;
                }
                if !victim.handle.is_valid() || victim.handle == previous.victim {
                    continue;
                }
                counts.hit_count += 1;
                let victim_pawn = victim
                    .resolve(entities)
                    .and_then(|target| target.narrow::<views::CCitadelPlayerPawn>());
                match victim_pawn {
                    Some(pawn) if pawn.m_iTeamNum() == hook.m_iTeamNum() => {
                        counts.ally_hit_count += 1;
                    }
                    Some(_) => counts.enemy_hit_count += 1,
                    None => {}
                }
            }
        }
        Ok(counts)
    })
}

fn main() -> Result<()> {
    let demos = Corpus::open_workspace()?.present_demos(DemoSelection::All)?;
    let results = in_parallel(&demos, |demo| count_hooks(&demo.path))?;
    println!(
        "{:<16} {:>6} {:>6} {:>6} {:>6}",
        "DEMO", "CASTS", "HITS", "ENEMY", "ALLY"
    );
    let mut total = HookCounts::default();
    let mut demo_with_bebop_count = 0;
    for (demo, result) in demos.iter().zip(results) {
        let name = demo.file_name();
        let counts = match result {
            Ok(counts) => counts,
            Err(error) => {
                eprintln!("{name}: {error}");
                continue;
            }
        };
        if counts.cast_count > 0 {
            demo_with_bebop_count += 1;
        }
        total.add(counts);
        println!(
            "{name:<16} {:>6} {:>6} {:>6} {:>6}",
            counts.cast_count, counts.hit_count, counts.enemy_hit_count, counts.ally_hit_count
        );
    }
    println!(
        "{:<16} {:>6} {:>6} {:>6} {:>6}",
        "TOTAL", total.cast_count, total.hit_count, total.enemy_hit_count, total.ally_hit_count
    );
    println!(
        "demos with a hook cast: {demo_with_bebop_count} of {}",
        demos.len()
    );
    Ok(())
}
