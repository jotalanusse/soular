use super::*;

#[test]
fn lane_comparison_tracks_the_cursor_and_shares_global_selection() -> TestResult {
    let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    cx.simulate_window_resize(window, size(px(1050.0), px(1080.0)));
    let loaded = shared_replay(&replay)?;
    let artwork = loaded.replay.artwork.ok_or("missing comparison artwork")?;
    show_replay(&mut cx, &view, loaded)?;
    let dashboard = cx
        .read(|app| view.read(app).dashboard.clone())
        .ok_or("no dashboard")?;
    dashboard.update(&mut cx, |dashboard, cx| {
        dashboard.pin_tick(GameTick(90_000), cx);
        dashboard.select_page(DashboardPage::Comparison, cx);
    });
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(visual.debug_bounds("replay-playback-card").is_some());
    assert!(visual.debug_bounds("trend-picker").is_none());
    check_lane_headers(
        &mut visual,
        artwork,
        [
            ("lane-comparison-team-0", "lane-comparison-team-marker-0"),
            ("lane-comparison-team-1", "lane-comparison-team-marker-1"),
        ],
    )?;
    let measured = |cx: &TestAppContext| {
        cx.read(|app| {
            dashboard
                .read(app)
                .lane_comparison_value(LobbyPlayerSlot(9), app)
        })
    };
    assert_eq!(measured(&cx), Some(21_727));
    click(&mut visual, "lane-comparison-metric")?;
    cx.refresh()?;
    visual.simulate_keystrokes("down enter");
    cx.refresh()?;
    assert_eq!(measured(&cx), Some(19_154));
    map::seek_start(&mut visual, &mut cx)?;
    assert_eq!(measured(&cx), Some(0));

    verify_comparison_roster(&mut visual)?;
    let row = bounds(&mut visual, "lane-comparison-player-1")?;
    visual.simulate_mouse_move(row.center(), None, Modifiers::default());
    cx.refresh()?;
    player_presentation::check_rounded_lane_row(&mut visual, "lane-comparison-player-1")?;
    click(&mut visual, "lane-comparison-player-1")?;
    visual.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::default());
    cx.refresh()?;
    assert!(cx.read(|app| dashboard.read(app).is_hero_selected(LobbyPlayerSlot(1))));
    player_presentation::check_rounded_lane_row(&mut visual, "lane-comparison-player-1")?;
    verify_comparison_roster(&mut visual)?;
    click(&mut visual, "lane-comparison-team-1")?;
    cx.refresh()?;
    assert!(!cx.read(|app| dashboard.read(app).is_hero_selected(LobbyPlayerSlot(1))));
    assert!(cx.read(|app| dashboard.read(app).is_hero_selected(LobbyPlayerSlot(9))));
    verify_comparison_roster(&mut visual)?;

    cx.simulate_window_resize(window, size(px(700.0), px(1080.0)));
    cx.refresh()?;
    verify_comparison_roster(&mut visual)
}

fn verify_comparison_roster(visual: &mut VisualTestContext) -> TestResult {
    player_presentation::check_comparison_insets(visual)?;
    let left = visual
        .debug_bounds("lane-comparison-player-1")
        .ok_or("missing Amber row")?;
    for id in [
        "lane-comparison-player-2",
        "lane-comparison-player-3",
        "lane-comparison-player-4",
        "lane-comparison-player-5",
        "lane-comparison-player-6",
    ] {
        assert_eq!(visual.debug_bounds(id).ok_or(id)?.left(), left.left());
    }
    let right = visual
        .debug_bounds("lane-comparison-player-7")
        .ok_or("missing Sapphire row")?;
    for id in [
        "lane-comparison-player-8",
        "lane-comparison-player-9",
        "lane-comparison-player-10",
        "lane-comparison-player-11",
        "lane-comparison-player-12",
    ] {
        assert_eq!(visual.debug_bounds(id).ok_or(id)?.left(), right.left());
    }
    assert!(left.right() <= right.left());
    Ok(())
}
