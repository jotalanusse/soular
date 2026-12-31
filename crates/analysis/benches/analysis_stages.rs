use std::fmt::Debug;
use std::hash::Hasher;
use std::io::Cursor;
use std::ops::ControlFlow;
use std::path::Path;

use soular_analysis::{Metric, PlayerMetric, ReplayAnalysis, ReplayPlan, SpatialDetail};
use soular_corpus::{StableHasher, Stage, StageResult, run_stages};
use soular_demo::Demo;

const PLAYER_METRICS: [PlayerMetric; 4] = [
    PlayerMetric::Kills,
    PlayerMetric::Deaths,
    PlayerMetric::Assists,
    PlayerMetric::GoldenStatueBuffs,
];

const STAGES: [Stage<PreparedDemo>; 5] = [
    Stage {
        name: "app_plan",
        run: app_plan,
    },
    Stage {
        name: "player_metrics",
        run: player_metrics,
    },
    Stage {
        name: "player_identities",
        run: player_identities,
    },
    Stage {
        name: "cooldowns",
        run: cooldowns,
    },
    Stage {
        name: "spatial",
        run: spatial,
    },
];

struct PreparedDemo {
    file_bytes: Vec<u8>,
}

fn main() {
    run_stages(&STAGES, |path: &Path| {
        Ok(PreparedDemo {
            file_bytes: soular_replay_file::read(path)?,
        })
    });
}

fn app_plan(demo: &PreparedDemo) -> StageResult {
    scan(
        demo,
        &player_metric_plan()
            .with_match_clock()
            .with_ability_cooldowns()
            .with_transcript()
            .with_world_objectives([])
            .with_spatial(SpatialDetail::WithTroopers),
    )
}

fn player_metrics(demo: &PreparedDemo) -> StageResult {
    scan(demo, &player_metric_plan())
}

fn player_identities(demo: &PreparedDemo) -> StageResult {
    scan(demo, &player_metric_plan().with_player_identities())
}

fn cooldowns(demo: &PreparedDemo) -> StageResult {
    scan(
        demo,
        &ReplayPlan::new([Metric::Roster]).with_ability_cooldowns(),
    )
}

fn spatial(demo: &PreparedDemo) -> StageResult {
    scan(
        demo,
        &ReplayPlan::new([] as [Metric; 0])
            .with_world_objectives([])
            .with_spatial(SpatialDetail::WithTroopers),
    )
}

fn player_metric_plan() -> ReplayPlan {
    ReplayPlan::new(
        [Metric::TeamNetWorth, Metric::PlayerNetWorth, Metric::Roster]
            .into_iter()
            .chain(PLAYER_METRICS.map(Metric::from)),
    )
    .with_player_counters()
}

fn scan(demo: &PreparedDemo, plan: &ReplayPlan) -> StageResult {
    let demo = Demo::new(Cursor::new(demo.file_bytes.as_slice()))?;
    let replay = plan.analyze_demo(demo, |_| ControlFlow::Continue(()))?;
    Ok(checksum(&replay))
}

fn checksum(replay: &ReplayAnalysis) -> u64 {
    let mut hasher = StableHasher::default();
    let bounds = replay.bounds();
    let victory_tick = bounds.victory_tick;
    fold(&mut hasher, &replay.game_version());
    fold(&mut hasher, &replay.match_id());
    fold(&mut hasher, &bounds);
    fold(&mut hasher, &replay.tick_interval_seconds());
    fold(&mut hasher, &replay.scan_statistics());
    for metric in PLAYER_METRICS {
        if let Some(series) = replay.player_series(metric) {
            fold_history(&mut hasher, series);
        }
    }
    fold_history(&mut hasher, replay.team_net_worth().unwrap_or_default());
    fold_history(&mut hasher, replay.player_net_worth().unwrap_or_default());
    let roster = replay.roster().unwrap_or_default();
    fold_history(&mut hasher, roster);
    if let Some(identities) = replay.player_identities() {
        for identity in identities.values() {
            fold(&mut hasher, &identity.steam_id().is_some());
            hasher.write_usize(identity.names.len());
        }
    }
    let slots = roster
        .iter()
        .map(|roster_player| roster_player.player.lobby_player_slot);
    if let Some(clock) = replay.match_clock() {
        fold_history(&mut hasher, &clock.pauses().collect::<Vec<_>>());
        fold(&mut hasher, &clock.game_time_at(victory_tick));
    }
    if let Some(hero_states) = replay.hero_states() {
        for slot in slots.clone() {
            fold_history(&mut hasher, hero_states.changes(slot));
            fold(&mut hasher, &hero_states.original_lane(slot));
            fold(&mut hasher, &hero_states.cooldowns(slot, victory_tick));
        }
    }
    if let Some(player_counters) = replay.player_counters() {
        for slot in slots {
            fold_history(&mut hasher, player_counters.changes(slot));
        }
    }
    fold_history(&mut hasher, replay.transcript().unwrap_or_default());
    if let Some(world_objectives) = replay.world_objectives() {
        fold_history(&mut hasher, world_objectives.events());
        fold_history(&mut hasher, world_objectives.structure_losses());
        fold(&mut hasher, &world_objectives.frame_at(victory_tick));
    }
    if let Some(map) = replay.spatial() {
        fold(&mut hasher, &map.index_memory());
        fold(&mut hasher, &map.bounds());
        fold(&mut hasher, &map.frame_at(victory_tick));
    }
    hasher.finish()
}

fn fold_history(hasher: &mut StableHasher, history: &[impl Debug]) {
    hasher.write_usize(history.len());
    if let Some(last) = history.last() {
        fold(hasher, last);
    }
}

fn fold(hasher: &mut StableHasher, value: &impl Debug) {
    hasher.write(format!("{value:?}").as_bytes());
}
