use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use soular_corpus::Corpus;
use soular_demo::Demo;
use soular_demo::entities::{EntityOptions, EntityView};
use soular_schemas::{ViewSet, with_view_set};
use soular_test_support::valve_names::PLAYER_PAWN_CLASS_NAME;

#[expect(
    clippy::print_stderr,
    reason = "a benchmark says on the terminal why it measured nothing"
)]
fn read_benchmarks(criterion: &mut Criterion) {
    let Some(path) = Corpus::open_workspace().ok().and_then(|corpus| {
        corpus
            .newest_tracked_demo()
            .ok()
            .flatten()
            .map(|demo| demo.path.clone())
    }) else {
        eprintln!("no tracked demo: skipping the typed read benchmarks");
        return;
    };
    let Ok(demo) = Demo::open(&path) else {
        panic!("the newest tracked demo does not open");
    };
    let Some(view_set) = ViewSet::from_game_version(demo.info().game_version) else {
        panic!("the newest tracked demo has no view set");
    };
    let mut reader = demo.into_entity_reader(EntityOptions::default());
    while reader.next_header().is_ok_and(|header| header.is_some()) {}
    let Some(entities) = reader.entities() else {
        panic!("the demo has no entities");
    };
    let pawns: Vec<EntityView<'_>> = entities
        .iter()
        .filter(|entity| entity.is_decoded() && entity.class_name() == PLAYER_PAWN_CLASS_NAME)
        .collect();
    let jumps: Vec<EntityView<'_>> = entities
        .iter()
        .filter(|entity| entity.is_decoded() && entity.class_name() == "CCitadel_Ability_Jump")
        .collect();
    with_view_set!(view_set, views => {
        let pawn_views: Vec<views::CCitadelPlayerPawn<'_>> = pawns
            .iter()
            .filter_map(|entity| views::CCitadelPlayerPawn::from_entity(*entity))
            .collect();
        let jump_views: Vec<views::CCitadel_Ability_Jump<'_>> = jumps
            .iter()
            .filter_map(|entity| views::CCitadel_Ability_Jump::from_entity(*entity))
            .collect();
        assert!(
            !pawn_views.is_empty()
                && pawn_views.len() == pawns.len()
                && jump_views.len() == jumps.len(),
            "the demo's entities have no views"
        );
        let Ok(health) = entities
            .schema()
            .field_key(PLAYER_PAWN_CLASS_NAME, "m_iHealth")
        else {
            panic!("the schema has no pawn health");
        };
        let mut group = criterion.benchmark_group("typed_reads");
        group.throughput(Throughput::Elements(pawns.len() as u64));
        group.bench_function("untyped_pawn_health", |bench| {
            bench.iter(|| {
                for pawn in &pawns {
                    black_box(pawn.value(black_box(&health)));
                }
            });
        });
        group.bench_function("construct_pawn_view_and_read_health", |bench| {
            bench.iter(|| {
                for pawn in &pawns {
                    black_box(
                        views::CCitadelPlayerPawn::from_entity(black_box(*pawn))
                            .map(|view| view.m_iHealth()),
                    );
                }
            });
        });
        group.bench_function("pawn_health", |bench| {
            bench.iter(|| {
                for pawn in &pawn_views {
                    black_box(black_box(pawn).m_iHealth());
                }
            });
        });
        group.bench_function("pawn_team_inherited", |bench| {
            bench.iter(|| {
                for pawn in &pawn_views {
                    black_box(black_box(pawn).m_iTeamNum());
                }
            });
        });
        group.bench_function("pawn_eye_angles", |bench| {
            bench.iter(|| {
                for pawn in &pawn_views {
                    black_box(black_box(pawn).m_angEyeAngles());
                }
            });
        });
        group.throughput(Throughput::Elements(jump_views.len() as u64));
        group.bench_function("ability_cooldown_inherited", |bench| {
            bench.iter(|| {
                for jump in &jump_views {
                    black_box(black_box(jump).m_flCooldownEnd());
                }
            });
        });
        group.finish();
    });
}

criterion_group!(benches, read_benchmarks);
criterion_main!(benches);
