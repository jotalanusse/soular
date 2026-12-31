use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui::{Modifiers, TestAppContext, VisualTestContext, block_on, point, px, size};
use soular_analysis::{BridgeBuffKind, GameTick, LobbyPlayerSlot, MatchTeam};
use soular_test_support::TestResult;

use super::{bounds, check_label, click_control, flush, follow, install_temporary, open_workspace};
use crate::database::{self, history};
use crate::library::model::{
    PlayerValues, ReplayMap, Sample, SavedEvent, SavedEventKind, StructureKind,
};
use crate::storage::{self, tests::query_count};
use crate::theme::{size, space};

const PLOTS: [(&str, &str); 2] = [
    ("trend-chart", "trend-chart-readout"),
    ("difference-chart", "difference-chart-readout"),
];

#[test]
fn hovering_and_pinning_saved_charts_share_one_sample_without_more_database_queries() -> TestResult
{
    let root = tempfile::tempdir()?;
    let headless = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui_wgpu::CosmicTextSystem::new("IBM Plex Sans")),
        Arc::new(crate::artwork::AppAssets),
    );
    let mut cx = crate::test_support::headless_test_context(&headless);
    install_temporary(&mut cx, root.path())?;
    save_samples(&cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, size(px(1680.), px(1400.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Matches", &mut visual, &mut cx)?;
    follow("saved-match-0", &mut visual, &mut cx)?;
    let summary = bounds(&mut visual, "match-summary")?;
    let trend = bounds(&mut visual, "trend-chart")?;
    let difference = bounds(&mut visual, "difference-chart")?;
    let scoreboard = bounds(&mut visual, "scoreboard-card")?;
    assert_eq!(
        summary.size.width,
        super::pixels(&mut visual, size::MATCH_INFO_WIDTH)
    );
    assert!(summary.right() < trend.left() && summary.right() < difference.left());
    assert!(scoreboard.top() > trend.bottom().max(difference.bottom()));
    assert!(summary.right() < scoreboard.left());
    assert_eq!(
        bounds(&mut visual, "trend-chart-card")?.left(),
        scoreboard.left()
    );
    assert_eq!(
        bounds(&mut visual, "difference-chart-card")?.right(),
        scoreboard.right()
    );
    for control in ["trend-picker", "difference-picker"] {
        bounds(&mut visual, control)?;
    }
    let queries = query_count(&cx)?;
    let away = summary.center();
    let modifiers = Modifiers::default();
    check_final(&mut visual)?;
    for plot in [trend, difference] {
        let preview = point(plot.left() + plot.size.width * 0.75, plot.center().y);
        visual.simulate_mouse_move(preview, None, modifiers);
        cx.refresh()?;
        check_half_time(&mut visual)?;
        visual.simulate_mouse_move(away, None, modifiers);
        cx.refresh()?;
        check_final(&mut visual)?;
    }
    check_objective_markers(&mut visual)?;
    let pin = bounds(&mut visual, "difference-event-40000")?.center();
    visual.simulate_click(pin, modifiers);
    visual.simulate_mouse_move(away, None, modifiers);
    cx.refresh()?;
    check_half_time(&mut visual)?;
    let early = point(trend.left() + trend.size.width * 0.25, trend.center().y);
    visual.simulate_mouse_move(early, None, modifiers);
    cx.refresh()?;
    bounds(&mut visual, "saved-time-0")?;
    bounds(&mut visual, "score-0-kills-0")?;
    visual.simulate_mouse_move(away, None, modifiers);
    cx.refresh()?;
    check_half_time(&mut visual)?;
    click_control("trend-picker", &mut visual, &mut cx)?;
    visual.simulate_input("Hero kills");
    cx.refresh()?;
    visual.simulate_keystrokes("enter");
    cx.refresh()?;
    check_label(&mut visual, "trend-chart-title", "Hero kills")?;
    check_label(
        &mut visual,
        "difference-chart-title",
        "Soul net worth difference",
    )?;
    check_half_time(&mut visual)?;
    flush(&mut cx)?;
    assert_eq!(queries.load(Ordering::Relaxed), 0);
    cx.update(|app| app.set_global(storage::watched::Imported));
    flush(&mut cx)?;
    cx.refresh()?;
    check_half_time(&mut visual)?;
    check_label(&mut visual, "trend-chart-title", "Hero kills")?;
    check_label(&mut visual, "summary-views", "1")?;
    save_samples(&cx)?;
    cx.update(|app| app.set_global(storage::Status::Recorded));
    flush(&mut cx)?;
    cx.refresh()?;
    check_label(&mut visual, "summary-views", "2")?;
    check_half_time(&mut visual)?;
    check_label(&mut visual, "trend-chart-title", "Hero kills")?;
    follow("score-player-0", &mut visual, &mut cx)?;
    check_label(&mut visual, "player-summary", "Player 0")?;
    follow("player-games", &mut visual, &mut cx)?;
    follow("saved-match-0", &mut visual, &mut cx)?;
    check_objective_markers(&mut visual)?;
    cx.quit();
    Ok(())
}

fn check_objective_markers(visual: &mut VisualTestContext) -> TestResult {
    for marker in ["trend-event-40000", "difference-event-40000"] {
        let bounds = bounds(visual, marker)?;
        visual.update(|window, _| {
            let frame = bounds.scale(window.scale_factor());
            assert!(
                window
                    .rendered_scene()
                    .monochrome_sprites
                    .iter()
                    .any(|sprite| frame.contains(&sprite.bounds.center())),
                "missing Mid Boss icon on {marker}"
            );
        });
    }
    for excluded in [
        "trend-event-10000",
        "difference-event-10000",
        "trend-event-20000",
        "difference-event-20000",
        "trend-event-60000",
        "difference-event-60000",
    ] {
        assert!(visual.debug_bounds(excluded).is_none(), "{excluded}");
    }
    Ok(())
}

fn save_samples(cx: &TestAppContext) -> TestResult {
    block_on(cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            let mut game = history::tests::game();
            game.map = ReplayMap::Missing;
            game.events = vec![
                SavedEvent {
                    tick: GameTick(650),
                    elapsed_ms: 10_000,
                    kind: SavedEventKind::BridgeBuffArrived(BridgeBuffKind::Gun),
                },
                SavedEvent {
                    tick: GameTick(1_290),
                    elapsed_ms: 20_000,
                    kind: SavedEventKind::BridgeBuffCollected {
                        buff: BridgeBuffKind::Gun,
                        slot: LobbyPlayerSlot(0),
                    },
                },
                SavedEvent {
                    tick: GameTick(2_570),
                    elapsed_ms: 40_000,
                    kind: SavedEventKind::MidBossArrived,
                },
                SavedEvent {
                    tick: game.victory_tick,
                    elapsed_ms: game.duration_ms,
                    kind: SavedEventKind::Structure {
                        owner: MatchTeam::Sapphire,
                        kind: StructureKind::PatronPhaseTwo,
                        lane: None,
                    },
                },
            ];
            for player in &mut game.players {
                let (middle, end) = match player.team {
                    MatchTeam::Amber => (100, 320),
                    MatchTeam::Sapphire => (70, 200),
                };
                player.samples[0].values.net_worth = Some(middle);
                player.values.net_worth = Some(end);
                player.samples.insert(
                    0,
                    Sample {
                        tick: game.first_tick,
                        elapsed_ms: 0,
                        values: PlayerValues {
                            kills: Some(0),
                            net_worth: Some(0),
                            ..PlayerValues::default()
                        },
                    },
                );
            }
            history::record(&mut db.connection, profile, &game, &database::new_id(), 100)?;
            Ok(())
        })
    }))?;
    Ok(())
}

fn check_half_time(visual: &mut VisualTestContext) -> TestResult {
    bounds(visual, "saved-time-30000")?;
    bounds(visual, "score-0-kills-1")?;
    bounds(visual, "score-total-0-net-worth-200")?;
    bounds(visual, "score-total-1-net-worth-140")?;
    let gap = super::pixels(visual, space::SECTION_GAP);
    for (plot, readout) in PLOTS {
        let center = bounds(visual, plot)?.center().x;
        let left = bounds(visual, readout)?.left();
        assert!(
            (left - center - gap).abs() <= px(1.),
            "{plot} {left:?} {center:?}"
        );
    }
    Ok(())
}

fn check_final(visual: &mut VisualTestContext) -> TestResult {
    bounds(visual, "saved-time-60000")?;
    bounds(visual, "score-0-kills-2")?;
    bounds(visual, "score-total-0-net-worth-640")?;
    bounds(visual, "score-total-1-net-worth-400")?;
    for (plot, readout) in PLOTS {
        let area = bounds(visual, plot)?;
        assert!(bounds(visual, readout)?.left() > area.left() + area.size.width * 0.75);
    }
    Ok(())
}
