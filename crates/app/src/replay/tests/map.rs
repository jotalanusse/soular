use super::*;
use crate::replay::scroll::GESTURE_TIMEOUT;

const MAP_PAGE_SIZE: Size<Pixels> = size(px(1920.0), px(1440.0));

pub(super) fn seek_start(visual: &mut VisualTestContext, cx: &mut TestAppContext) -> TestResult {
    let rail = bounds(visual, "replay-seek-rail")?;
    visual.simulate_click(rail.left_center(), Modifiers::default());
    visual.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::default());
    cx.refresh()?;
    Ok(())
}

fn linked_tick(page: &ReplayPage) -> GameTick {
    page.cx.read(|app| {
        let dashboard = page.dashboard.read(app);
        let chart = dashboard.displayed_tick();
        assert_eq!(dashboard.displayed_map_tick(), Some(chart));
        chart
    })
}

#[test]
fn the_chart_pickers_set_the_titles_and_readings_of_both_charts() -> TestResult {
    let Some(mut page) = ReplayPage::open(MAP_PAGE_SIZE)? else {
        return Ok(());
    };
    check_map_metric(&mut page.cx, &mut page.visual, &page.view, &page.dashboard)
}

#[test]
fn the_map_sits_beside_the_charts_and_zooms_to_its_frame() -> TestResult {
    let Some(mut page) = ReplayPage::open(MAP_PAGE_SIZE)? else {
        return Ok(());
    };
    let visual = &mut page.visual;
    let metric = visual.debug_bounds("trend-chart").ok_or("missing chart")?;
    assert!(visual.debug_bounds("trend-picker").is_some());
    assert!(visual.debug_bounds("difference-picker").is_some());
    check_map_page_layout(visual, gpui::Axis::Horizontal)?;
    let map = visual
        .debug_bounds("tactical-map")
        .ok_or("missing native map")?;
    check_rectangular_map_zoom(&mut page.cx, visual, gpui::Axis::Horizontal)?;
    assert!(metric.left() >= map.right());
    Ok(())
}

#[test]
fn overview_stacks_only_when_the_map_column_would_be_too_narrow() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(1280.), px(860.)))? else {
        return Ok(());
    };
    let visual = &mut page.visual;
    let gap = crate::test_support::pixels(visual, crate::theme::space::SECTION_GAP);
    let minimum = crate::test_support::pixels(visual, crate::theme::size::MIN_MAP_PANEL_WIDTH);
    let threshold = ((minimum + gap) * 16. / 6. - gap).ceil();
    let step = px(1.);
    for (width, axis) in [
        (threshold, gpui::Axis::Horizontal),
        (threshold - step, gpui::Axis::Vertical),
        (threshold + step, gpui::Axis::Horizontal),
    ] {
        let viewport = visual.update(|window, _| window.viewport_size());
        let margin = viewport.width - bounds(visual, "replay-playback-card")?.size.width;
        page.cx
            .simulate_window_resize(page.window, size(width + margin, viewport.height));
        page.cx.refresh()?;
        assert_eq!(bounds(visual, "replay-playback-card")?.size.width, width);
        check_map_page_layout(visual, axis)?;
    }
    Ok(())
}

#[test]
fn the_native_map_follows_chart_hover_and_restores_the_pinned_tick() -> TestResult {
    let Some(mut page) = ReplayPage::open(MAP_PAGE_SIZE)? else {
        return Ok(());
    };
    let metric = page
        .visual
        .debug_bounds("trend-chart")
        .ok_or("missing chart")?;
    let modifiers = Modifiers::default();
    page.visual.simulate_click(metric.center(), modifiers);
    page.cx.refresh()?;
    let pinned = linked_tick(&page);
    page.visual.simulate_mouse_move(
        point(metric.left() + metric.size.width * 0.25, metric.center().y),
        None,
        modifiers,
    );
    page.cx.refresh()?;
    assert!(linked_tick(&page) < pinned);
    page.visual
        .simulate_mouse_move(point(px(1.0), px(1.0)), None, modifiers);
    page.cx.refresh()?;
    assert_eq!(linked_tick(&page), pinned);
    page.visual.simulate_keystrokes("right");
    page.cx.refresh()?;
    let time = page.prepared.time;
    let skip_ticks = i64::from(time.ticks_for_seconds(crate::shortcuts::SKIP_SECONDS));
    assert_eq!(linked_tick(&page), time.step(pinned, skip_ticks));
    Ok(())
}

#[test]
fn the_seek_track_event_markers_and_rows_move_the_map_and_the_charts() -> TestResult {
    let Some(mut page) = ReplayPage::open(MAP_PAGE_SIZE)? else {
        return Ok(());
    };
    let track = page
        .visual
        .debug_bounds("replay-seek-track")
        .ok_or("missing seek track")?;
    check_map_control_layout(&mut page.visual)?;
    check_playback_row(&mut page.visual)?;
    assert!(page.visual.debug_bounds("match-clock").is_some());
    drag_to_track_center(&mut page.visual, track);
    page.cx.refresh()?;
    page.visual
        .simulate_mouse_move(point(px(1.0), px(1.0)), None, Modifiers::default());
    page.cx.refresh()?;
    let (time, event_tick) = page.cx.read(|app| -> TestResult<_> {
        let prepared = &page
            .view
            .read(app)
            .opened
            .as_ref()
            .ok_or("no replay")?
            .replay;
        Ok((prepared.time, prepared.transcript[1].tick()))
    })?;
    assert_eq!(linked_tick(&page), time.tick_at_fraction(0.5));
    page.visual.simulate_keystrokes("home end escape");
    page.cx.refresh()?;
    assert_eq!(linked_tick(&page), time.tick_at_fraction(0.5));
    seek_start(&mut page.visual, &mut page.cx)?;
    assert_eq!(linked_tick(&page), time.start);
    let dashboard = page.dashboard.clone();
    let displayed = |cx: &TestAppContext| {
        cx.read(|app| {
            let dashboard = dashboard.read(app);
            let chart = dashboard.displayed_tick();
            assert_eq!(dashboard.displayed_map_tick(), Some(chart));
            chart
        })
    };
    check_playback_skips(
        &mut page.cx,
        &mut page.visual,
        &page.dashboard,
        time,
        displayed,
    )?;
    for (selector, tick) in [("trend-event-136137", 136_137), ("timeline-event-3", 3)] {
        seek_to_event_marker(&mut page.visual, &mut page.cx, selector)?;
        assert_eq!(linked_tick(&page), GameTick(tick));
    }
    center_page_on(&mut page.cx, &mut page.visual, "transcript-event-1")?;
    click(&mut page.visual, "transcript-event-1")?;
    page.cx.refresh()?;
    assert_eq!(linked_tick(&page), event_tick);
    Ok(())
}

#[test]
fn the_map_layers_markers_and_compact_layouts_follow_the_replay() -> TestResult {
    let Some(mut page) = ReplayPage::open(MAP_PAGE_SIZE)? else {
        return Ok(());
    };
    check_map_layouts(
        &mut page.cx,
        &mut page.visual,
        page.window,
        &page.dashboard,
        page.artwork,
    )
}

#[test]
fn a_paused_map_responds_to_wheel_drag_and_zoom_controls() -> TestResult {
    let Some(mut page) = ReplayPage::open(MAP_PAGE_SIZE)? else {
        return Ok(());
    };
    check_paused_map_input(&mut page.cx, &mut page.visual, page.window, &page.dashboard)
}

fn check_playback_skips(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    dashboard: &Entity<Dashboard>,
    time: MatchTime,
    displayed: impl Fn(&TestAppContext) -> GameTick,
) -> TestResult {
    let after_skip = time.step(
        time.start,
        i64::from(time.ticks_for_seconds(crate::shortcuts::SKIP_SECONDS)),
    );
    for (control, tick) in [
        ("replay-rewind", time.start),
        ("replay-fast-forward", after_skip),
        ("replay-speed", after_skip),
        ("replay-rewind", time.start),
    ] {
        click(visual, control)?;
        cx.refresh()?;
        if control == "replay-speed" {
            visual.simulate_keystrokes("down down down enter");
            cx.refresh()?;
            assert_eq!(
                cx.read(|app| dashboard.read(app).selected_playback_speed(app)),
                Some(PlaybackSpeed::Octuple),
            );
        }
        assert_eq!(displayed(cx), tick);
    }
    dashboard.update(cx, |dashboard, cx| {
        dashboard.pin_tick(GameTick(time.victory.0 - 1), cx);
    });
    cx.refresh()?;
    click(visual, "replay-fast-forward")?;
    cx.refresh()?;
    assert_eq!(displayed(cx), time.victory);
    Ok(())
}

fn check_playback_row(visual: &mut VisualTestContext) -> TestResult {
    let rail = visual
        .debug_bounds("replay-seek-rail")
        .ok_or("missing timeline rail")?;
    let slider = visual
        .debug_bounds("replay-seek")
        .ok_or("missing timeline slider")?;
    let card = visual
        .debug_bounds("replay-playback-card")
        .ok_or("missing playback card")?;
    let play = visual
        .debug_bounds("replay-play-pause")
        .ok_or("missing play/pause button")?;
    assert_eq!(
        play.left() - card.left(),
        crate::test_support::card_content_inset(visual)
    );
    let inset = px(9.);
    for actual in [slider.top() - card.top(), card.bottom() - slider.bottom()] {
        assert!(
            (actual - inset).abs() <= px(1.),
            "playback inset {actual:?}, expected {inset:?}"
        );
    }
    let mut previous_edge = card.left();
    for id in [
        "replay-play-pause",
        "replay-rewind",
        "replay-fast-forward",
        "replay-speed",
    ] {
        let control = visual.debug_bounds(id).ok_or(id)?;
        assert!(control.left() >= previous_edge, "{id} is out of order");
        assert!((control.center().y - rail.center().y).abs() <= px(1.0));
        previous_edge = control.right();
    }
    assert!(slider.left() > previous_edge);
    assert_eq!(card.right() - slider.right(), play.left() - card.left());
    for id in ["replay-rewind", "replay-fast-forward"] {
        assert_eq!(visual.debug_bounds(id).ok_or(id)?.size, play.size);
    }
    let speed = visual
        .debug_bounds("replay-speed")
        .ok_or("missing speed selector")?;
    visual.update(|window, _| {
        let rem = window.rem_size();
        let border = px(1.);
        let inset = crate::theme::space::SECTION_GAP.to_pixels(rem);
        let caret = rem;
        let gap = rem / 4.;
        let available = speed.size.width - (border + inset) * 2. - caret - gap;
        for multiplier in PlaybackSpeed::ALL {
            let label = multiplier.label();
            let run = window.text_style().to_run(label.len());
            let line = window
                .text_system()
                .shape_line(label.into(), rem, &[run], None);
            assert!(
                line.width <= available,
                "{label} needs {:?}, available {available:?}",
                line.width
            );
        }
    });
    assert!(rail.size.width > px(40.0));
    Ok(())
}

fn check_map_metric(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    view: &Entity<ReplayView>,
    dashboard: &Entity<Dashboard>,
) -> TestResult {
    assert!(visual.debug_bounds("replay-tab-Map").is_none());
    for (picker, removed) in [
        ("trend-picker", "Mid Boss arrivals"),
        ("difference-picker", "Structures lost"),
    ] {
        click(visual, picker)?;
        cx.refresh()?;
        visual.simulate_input(removed);
        cx.refresh()?;
        assert!(visual.debug_bounds("picker-empty").is_some());
        visual.simulate_keystrokes("escape");
        cx.refresh()?;
    }
    let title_width = |visual: &mut VisualTestContext, id| -> TestResult<_> {
        Ok(visual.debug_bounds(id).ok_or(id)?.size.width)
    };
    let trend = title_width(visual, "trend-chart-title")?;
    let difference = title_width(visual, "difference-chart-title")?;
    assert!(difference > trend, "the difference chart has its own title");
    select_statistic(visual, cx, "trend-picker", "Golden statue buffs collected")?;
    select_statistic(visual, cx, "difference-picker", "Deaths")?;
    click(visual, "replay-tab-Comparison")?;
    cx.refresh()?;
    assert!(visual.debug_bounds("trend-chart").is_none());
    click(visual, "replay-tab-Overview")?;
    cx.refresh()?;
    assert!(title_width(visual, "trend-chart-title")? > trend);
    assert!(title_width(visual, "difference-chart-title")? < difference);
    cx.read(|app| -> TestResult {
        let dashboard = dashboard.read(app);
        let prepared = &view
            .read(app)
            .opened
            .as_ref()
            .ok_or("missing replay")?
            .replay;
        let tick = dashboard.displayed_tick();
        for team in MatchTeam::ALL {
            assert_eq!(
                dashboard.trend_value(team),
                prepared
                    .statistics
                    .series(Scope::Team(team), Statistic::GoldenStatueBuffs)
                    .value_at(tick)
                    .and_then(|value| i64::try_from(value).ok()),
            );
        }
        assert_eq!(
            dashboard.difference_value(),
            prepared
                .difference(
                    &Selection::default(),
                    Statistic::Deaths,
                    prepared.winner.unwrap_or(MatchTeam::Amber)
                )
                .value_at(tick)
        );
        Ok(())
    })?;
    let prepared = cx
        .read(|app| {
            view.read(app)
                .opened
                .as_ref()
                .map(|opened| opened.replay.clone())
        })
        .ok_or("missing replay")?;
    check_selected_difference(cx, visual, dashboard, &prepared)
}

fn check_selected_difference(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    dashboard: &Entity<Dashboard>,
    prepared: &PreparedReplay,
) -> TestResult {
    let tick = cx.read(|app| dashboard.read(app).displayed_tick());
    let deaths = |scope| -> TestResult<i64> {
        prepared
            .statistics
            .series(scope, Statistic::Deaths)
            .value_at(tick)
            .and_then(|value| i64::try_from(value).ok())
            .ok_or_else(|| "missing deaths".into())
    };
    let player = |slot| deaths(Scope::Player(LobbyPlayerSlot(slot)));
    let amber = deaths(Scope::Team(MatchTeam::Amber))?;
    let sapphire = deaths(Scope::Team(MatchTeam::Sapphire))?;
    assert_eq!(prepared.winner, Some(MatchTeam::Amber));
    for (control, expected) in [
        ("lineup-player-1", player(1)?),
        ("lineup-player-2", player(1)? + player(2)?),
        ("lineup-player-7", player(1)? + player(2)? - player(7)?),
        ("lineup-team-1", -sapphire),
        ("lineup-team-0", amber),
        ("lineup-team-0", amber - sapphire),
    ] {
        click(visual, control)?;
        cx.refresh()?;
        cx.read(|app| {
            assert_eq!(dashboard.read(app).displayed_tick(), tick);
            assert_eq!(
                dashboard.read(app).difference_value(),
                Some(expected),
                "{control}"
            );
        });
    }
    Ok(())
}

fn check_map_page_layout(visual: &mut VisualTestContext, axis: gpui::Axis) -> TestResult {
    let map = visual
        .debug_bounds("replay-map-card")
        .ok_or("missing map panel")?;
    let gap = crate::test_support::pixels(visual, crate::theme::space::SECTION_GAP);
    let mut bounds = |id| visual.debug_bounds(id).ok_or(id);
    let lineup = bounds("hero-lineup")?;
    let playback = bounds("replay-playback-card")?;
    let trend = bounds("trend-chart-card")?;
    let difference = bounds("difference-chart-card")?;
    let scoreboard = bounds("scoreboard-card")?;
    let events = bounds("match-events-card")?;
    let aligned = |actual: Pixels, expected: Pixels| {
        assert!(
            (actual - expected).abs() <= px(1.),
            "expected {expected:?}, got {actual:?}"
        );
    };
    let totals = bounds("score-total-1")?;
    let list = bounds("transcript-scroll")?;
    let inset = bounds("scoreboard-heading")?.top() - scoreboard.top();
    aligned(scoreboard.bottom(), totals.bottom() + inset);
    aligned(events.size.height, scoreboard.size.height);
    aligned(list.top(), bounds("match-events-heading")?.bottom() + gap);
    aligned(list.bottom(), events.bottom() - inset);
    aligned(playback.left(), lineup.left());
    aligned(playback.right(), lineup.right());
    let viewport = bounds("replay-content")?;
    aligned(viewport.bottom() + gap, playback.top());
    aligned(bounds("replay-tabs")?.bottom() + gap, viewport.top());
    aligned(map.top(), lineup.bottom() + gap);
    aligned(map.left(), playback.left());
    match axis {
        gpui::Axis::Horizontal => {
            aligned(trend.top(), map.top());
            aligned(trend.left(), map.right() + gap);
            aligned(trend.right(), playback.right());
            let track = (playback.size.width - gap * 15.) / 16.;
            aligned(map.size.width, track * 6. + gap * 5.);
            aligned(trend.size.width, track * 10. + gap * 9.);
            aligned(difference.left(), trend.left());
            aligned(difference.right(), trend.right());
            aligned(difference.top(), trend.bottom() + gap);
            aligned(difference.bottom(), map.bottom());
            aligned(difference.size.height, trend.size.height);
            aligned(events.top(), map.bottom() + gap);
            aligned(events.left(), map.left());
            aligned(events.right(), map.right());
            aligned(scoreboard.top(), difference.bottom() + gap);
            aligned(scoreboard.left(), difference.left());
            aligned(scoreboard.right(), difference.right());
        }
        gpui::Axis::Vertical => {
            let mut previous = map;
            aligned(map.right(), playback.right());
            for panel in [trend, difference, events, scoreboard] {
                aligned(panel.top(), previous.bottom() + gap);
                aligned(panel.left(), playback.left());
                aligned(panel.right(), playback.right());
                previous = panel;
            }
        }
    }
    Ok(())
}

fn check_map_control_layout(visual: &mut VisualTestContext) -> TestResult {
    let mut bounds = |id| visual.debug_bounds(id).ok_or(id);
    let map = bounds("tactical-map")?;
    let layers = bounds("map-layers-trigger")?;
    assert!(layers.bottom() < map.top());
    let header = bounds("replay-map-heading")?;
    assert!((layers.right() - header.right()).abs() <= px(1.));
    assert!((map.center().x - header.center().x).abs() <= px(1.));
    let controls = bounds("map-zoom-controls")?;
    let minus = bounds("map-zoom-out")?;
    let reset = bounds("map-zoom-percentage")?;
    let plus = bounds("map-zoom-in")?;
    assert!(map.contains(&controls.origin) && map.contains(&controls.bottom_right()));
    assert!(
        controls.size.height <= px(30.) && controls.size.width <= px(100.),
        "zoom control size {:?}",
        controls.size
    );
    for button in [minus, plus] {
        assert_eq!(button.size, size(px(24.), px(24.)), "a compact button");
    }
    assert_eq!(reset.size.height, px(24.));
    let gap = crate::test_support::pixels(visual, crate::theme::space::LINE_GAP);
    let inset = gap + crate::theme::border::HAIRLINE;
    assert_eq!(minus.left() - controls.left(), inset);
    assert_eq!(controls.right() - plus.right(), inset);
    assert_eq!(minus.top() - controls.top(), inset);
    assert_eq!(controls.bottom() - minus.bottom(), inset);
    assert_eq!(reset.left() - minus.right(), gap);
    assert_eq!(plus.left() - reset.right(), gap);
    let margin = crate::test_support::pixels(visual, crate::theme::space::SECTION_GAP);
    assert_eq!(map.right() - controls.right(), margin);
    assert_eq!(map.bottom() - controls.bottom(), margin);
    visual.update(|window, app| {
        use gpui_kit::component::ActiveTheme as _;
        let scale = window.scale_factor();
        let painted = window.pixel_snap_bounds(controls).scale(scale);
        let radius = app.theme().radius.scale(scale);
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.bounds == painted
                    && quad.corner_radii == gpui::Corners::all(radius)),
            "the zoom controls are drawn with the control radius"
        );
    });
    Ok(())
}

fn check_paused_map_input(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
    dashboard: &Entity<Dashboard>,
) -> TestResult {
    dashboard.update(cx, |dashboard, cx| {
        dashboard.pin_tick(GameTick(50_766), cx);
    });
    cx.refresh()?;
    click(visual, "replay-play-pause")?;
    cx.refresh()?;
    let next_frame = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
    };
    assert!(next_frame(cx)? > 0, "playback schedules a window frame");
    cx.refresh()?;
    click(visual, "replay-play-pause")?;
    cx.refresh()?;
    let map_pose = |visual: &mut VisualTestContext| -> TestResult<_> {
        let map = visual.debug_bounds("tactical-map").ok_or("missing map")?;
        let badge = visual
            .map_bounds("map-player")
            .ok_or("missing player badge")?;
        let image = visual
            .map_bounds("map-player-image")
            .ok_or("missing portrait")?;
        assert!((image.center() - badge.center()).magnitude() < 0.001);
        Ok((map.origin, badge.center()))
    };
    let displayed = |cx: &TestAppContext| {
        cx.read(|app| {
            let dashboard = dashboard.read(app);
            (dashboard.displayed_tick(), dashboard.displayed_map_tick())
        })
    };
    let pinned = displayed(cx);
    let zoom_label = |cx: &TestAppContext| {
        cx.read(|app| crate::replay::map::zoom_text(dashboard.read(app).map_camera))
    };
    check_map_control_layout(visual)?;
    assert_eq!(zoom_label(cx), "100%");
    let (origin, badge) = map_pose(visual)?;
    let pointer = visual
        .debug_bounds("tactical-map")
        .ok_or("missing map")?
        .center();
    visual.simulate_mouse_move(pointer, None, Modifiers::default());
    next_frame(cx)?;
    cx.refresh()?;
    assert_eq!(map_pose(visual)?, (origin, badge));
    assert_eq!(displayed(cx), pinned);

    dashboard.update(cx, |view, cx| view.pin_tick(pinned.0, cx));
    cx.refresh()?;
    let (origin, badge) = map_pose(visual)?;
    visual.simulate_event(ScrollEvent {
        position: pointer,
        delta: ScrollDelta::Pixels(point(px(0.0), px(48.0))),
        ..ScrollEvent::default()
    });
    cx.refresh()?;
    let (zoomed_origin, zoomed_badge) = map_pose(visual)?;
    assert_eq!(zoomed_origin, origin);
    assert_ne!(zoomed_badge, badge);
    assert_eq!(zoom_label(cx), "115%");
    visual.simulate_mouse_down(pointer, MouseButton::Left, Modifiers::default());
    let dragged = pointer + point(px(18.0), px(16.0));
    visual.simulate_mouse_move(dragged, Some(MouseButton::Left), Modifiers::default());
    visual.simulate_mouse_up(dragged, MouseButton::Left, Modifiers::default());
    cx.refresh()?;
    let (dragged_origin, dragged_badge) = map_pose(visual)?;
    assert_eq!(dragged_origin, origin);
    assert_ne!(dragged_badge, zoomed_badge);
    visual.simulate_keystrokes("home");
    cx.refresh()?;
    assert_eq!(map_pose(visual)?, (dragged_origin, dragged_badge));
    assert_eq!(displayed(cx), pinned);
    for (id, expected) in [
        ("map-zoom-in", "140%"),
        ("map-zoom-out", "115%"),
        ("map-zoom-percentage", "100%"),
    ] {
        click(visual, id)?;
        cx.refresh()?;
        assert_eq!(zoom_label(cx), expected);
        assert_eq!(displayed(cx), pinned);
    }
    assert_eq!(map_pose(visual)?, (origin, badge));
    check_presence_pan(cx, visual)?;
    for scale in [1.25, 1.5, 2.0] {
        visual.simulate_scale_factor_change(scale);
        cx.refresh()?;
        map_pose(visual)?;
        assert_eq!(displayed(cx), pinned);
    }
    Ok(())
}

fn fitted_map_terrain(visual: &mut VisualTestContext) -> TestResult<gpui::Bounds<Pixels>> {
    let viewport = visual.debug_bounds("tactical-map").ok_or("missing map")?;
    let terrain = visual.map_bounds("map-terrain").ok_or("missing terrain")?;
    let side = viewport.size.width.min(viewport.size.height);
    let fitted = visual.update(|window, _| window.pixel_snap(side));
    assert_eq!(terrain.size, size(fitted, fitted));
    let offset = terrain.center() - viewport.center();
    assert!(offset.x.abs() <= px(1.) && offset.y.abs() <= px(1.));
    Ok(terrain)
}

fn check_rectangular_map_zoom(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    long_axis: gpui::Axis,
) -> TestResult {
    use gpui_kit::component::ActiveTheme as _;

    let viewport = visual.debug_bounds("tactical-map").ok_or("missing map")?;
    let fitted = fitted_map_terrain(visual)?;
    let header = visual
        .debug_bounds("replay-map-heading")
        .ok_or("missing map heading")?;
    assert_eq!(viewport.left(), header.left());
    assert_eq!(viewport.right(), header.right());
    let wheel = |visual: &mut VisualTestContext, lines| {
        visual.simulate_mouse_move(viewport.center(), None, Modifiers::default());
        visual.simulate_event(ScrollEvent {
            position: viewport.center(),
            delta: ScrollDelta::Lines(point(0., lines)),
            ..Default::default()
        });
    };
    cx.executor().advance_clock(GESTURE_TIMEOUT);
    wheel(visual, 20.);
    cx.refresh()?;
    let zoomed = visual
        .map_bounds("map-terrain")
        .ok_or("missing zoomed terrain")?;
    assert!((zoomed.size.width - fitted.size.width * 3.).abs() <= px(1.));
    assert_eq!(zoomed.size.width, zoomed.size.height);
    let visible = zoomed.intersect(&viewport);
    assert_eq!(visible, viewport);
    match long_axis {
        gpui::Axis::Horizontal => assert!(visible.size.width > fitted.size.width),
        gpui::Axis::Vertical => assert!(visible.size.height > fitted.size.height),
    }
    visual.update(|window, app| {
        let radius = app.theme().radius;
        let scale = window.scale_factor();
        assert!(
            window.painted_quads().iter().any(|quad| {
                quad.bounds == viewport.dilate(radius).scale(scale)
                    && quad.border_color == app.theme().group_box
                    && quad.border_widths.top == radius.scale(scale)
                    && quad.corner_radii.top_left == (radius * 2.).scale(scale)
                    && quad.content_mask.bounds.size.width <= viewport.size.width.scale(scale)
            }),
            "missing rounded map edge"
        );
    });
    wheel(visual, -20.);
    cx.refresh()?;
    assert_eq!(fitted_map_terrain(visual)?, fitted);
    Ok(())
}

fn check_presence_pan(cx: &mut TestAppContext, visual: &mut VisualTestContext) -> TestResult {
    let map = visual.debug_bounds("tactical-map").ok_or("missing map")?;
    let fitted = fitted_map_terrain(visual)?;
    assert!(visual.map_bounds("map-presence").is_none());
    click(visual, "map-layers-trigger")?;
    cx.refresh()?;
    visual.simulate_input("Presence");
    cx.refresh()?;
    visual.simulate_keystrokes("enter escape");
    cx.refresh()?;
    let layers = |visual: &mut VisualTestContext| -> TestResult<_> {
        let terrain = visual.map_bounds("map-terrain").ok_or("missing terrain")?;
        assert_eq!(visual.map_bounds("map-presence"), Some(terrain));
        Ok(terrain)
    };
    assert_eq!(layers(visual)?, fitted);
    for delta in [point(0., -12.), point(3., 0.)] {
        visual.simulate_event(ScrollEvent {
            position: map.center(),
            delta: ScrollDelta::Lines(delta),
            ..Default::default()
        });
        cx.refresh()?;
        assert_eq!(layers(visual)?, fitted);
    }
    visual.simulate_event(ScrollEvent {
        position: map.center(),
        delta: ScrollDelta::Lines(point(0., 20.)),
        ..Default::default()
    });
    cx.refresh()?;
    let zoomed = layers(visual)?;
    assert!((zoomed.size.width - fitted.size.width * 3.).abs() <= px(1.));
    visual.simulate_event(ScrollEvent {
        position: map.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(80.))),
        ..Default::default()
    });
    cx.refresh()?;
    assert_eq!(layers(visual)?, zoomed);
    let pointer = map.center();
    let device_scale = visual.update(|window, _| window.scale_factor());
    let modifiers = Modifiers::default();
    visual.simulate_mouse_down(pointer, MouseButton::Left, modifiers);
    for delta in [
        point(px(0.25), px(0.75)),
        point(px(1.), px(2.)),
        point(px(5.), px(-3.)),
    ] {
        visual.simulate_mouse_move(pointer + delta, Some(MouseButton::Left), modifiers);
        cx.refresh()?;
        let panned = layers(visual)?;
        assert_eq!(panned.size, zoomed.size);
        let device_origin = panned.origin.scale(device_scale);
        assert_eq!(
            device_origin,
            device_origin.map(|coordinate| coordinate.round())
        );
        let drift = (panned.origin - zoomed.origin - delta).scale(device_scale);
        assert!(drift.x.0.abs() <= 1. && drift.y.0.abs() <= 1.);
        cx.refresh()?;
        assert_eq!(layers(visual)?, panned);
    }
    visual.simulate_mouse_up(pointer, MouseButton::Left, modifiers);
    click(visual, "map-zoom-percentage")?;
    cx.refresh()?;
    assert_eq!(layers(visual)?, fitted);
    Ok(())
}

fn check_map_layouts(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
    dashboard: &Entity<Dashboard>,
    artwork: &ReplayMapArtwork,
) -> TestResult {
    cx.simulate_window_resize(window, size(px(1920.0), px(900.0)));
    cx.refresh()?;
    let short_map = visual
        .debug_bounds("tactical-map")
        .ok_or("missing short map")?;
    let chart = visual.debug_bounds("trend-chart").ok_or("missing chart")?;
    assert!(short_map.size.width > short_map.size.height);
    assert!(chart.left() >= short_map.right());

    cx.simulate_window_resize(window, size(px(980.), px(1600.)));
    dashboard.update(cx, |view, cx| view.pin_tick(GameTick(50_399), cx));
    cx.refresh()?;
    check_map_page_layout(visual, gpui::Axis::Horizontal)?;
    check_rift_row(visual, gpui::Axis::Horizontal)?;
    let lineup = bounds(visual, "hero-lineup")?;
    center_page_on(cx, visual, "tactical-map")?;
    check_rectangular_map_zoom(cx, visual, gpui::Axis::Vertical)?;
    cx.executor().advance_clock(GESTURE_TIMEOUT);
    let scrolled = bounds(visual, "hero-lineup")?;
    scroll_page(cx, visual, lineup.origin, lineup.top() - scrolled.top())?;
    cx.simulate_window_resize(window, size(px(980.), px(900.)));
    cx.refresh()?;
    check_nested_event_scrolling(cx, visual)?;

    cx.simulate_window_resize(window, size(px(680.0), px(1600.0)));
    dashboard.update(cx, |dashboard, cx| {
        dashboard.pin_tick(GameTick(19_202), cx);
    });
    cx.refresh()?;
    let stacked_map = visual
        .debug_bounds("tactical-map")
        .ok_or("missing stacked native map")?;
    check_map_page_layout(visual, gpui::Axis::Vertical)?;
    let stacked_chart = visual.debug_bounds("trend-chart").ok_or("missing chart")?;
    let stacked_terrain = fitted_map_terrain(visual)?;
    assert!(stacked_map.size.width <= px(680.0));
    assert!(stacked_chart.top() >= stacked_map.bottom());
    check_patron_pits(visual, artwork)?;
    let bridge_buff = visual
        .map_bounds("map-bridge-buff")
        .ok_or("missing bridge buff")?;
    assert_eq!(bridge_buff.size, size(px(24.0), px(24.0)));
    dashboard.update(cx, |dashboard, cx| {
        dashboard.pin_tick(GameTick(31_122), cx);
    });
    cx.refresh()?;
    check_map_marker_geometry(visual, stacked_terrain)?;
    check_objective_sizes(visual, stacked_terrain.size.width)?;

    cx.simulate_window_resize(window, size(px(440.0), px(900.0)));
    cx.refresh()?;
    check_playback_row(visual)?;
    let compact = visual
        .debug_bounds("tactical-map")
        .ok_or("missing compact native map")?;
    assert!(compact.size.width < short_map.size.width);
    let compact_terrain = fitted_map_terrain(visual)?;
    visual.simulate_event(ScrollEvent {
        position: point(compact.center().x, px(32.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(240.0) - compact.top())),
        ..ScrollEvent::default()
    });
    cx.refresh()?;
    let compact = visual
        .debug_bounds("tactical-map")
        .ok_or("missing scrolled map")?;
    assert!(compact.bottom() < px(900.0));
    check_patron_pits(visual, artwork)?;
    check_objective_sizes(visual, compact_terrain.size.width)?;
    let mid_boss = visual
        .map_bounds("map-mid-boss")
        .ok_or("missing live Mid Boss icon")?;
    assert_eq!(mid_boss.size, size(px(32.), px(32.)));
    let delta = mid_boss.center() - compact.center();
    assert!(delta.x.abs() <= px(1.0) && delta.y.abs() <= px(1.0));
    assert!(
        visual.map_bounds("map-shop").is_some(),
        "missing shop markers"
    );
    map_layers::check_controls(visual, cx, dashboard)?;
    check_rift_lifecycle(cx, visual, dashboard, artwork)
}

fn check_nested_event_scrolling(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
) -> TestResult {
    let wheel = |visual: &mut VisualTestContext, position, delta| {
        visual.simulate_mouse_move(position, None, Modifiers::default());
        visual.simulate_event(ScrollEvent {
            position,
            delta,
            ..Default::default()
        });
    };
    let pixels = |y| ScrollDelta::Pixels(point(px(0.), y));
    let line = |y| ScrollDelta::Lines(point(0., y));
    let list = |visual: &mut VisualTestContext| {
        visual
            .debug_bounds("transcript-scroll")
            .ok_or("missing list")
    };
    let scoreboard = |visual: &mut VisualTestContext| {
        visual
            .debug_bounds("scoreboard-card")
            .ok_or("missing scoreboard")
    };
    let rift = |visual: &mut VisualTestContext| visual.debug_bounds("transcript-rift-50399");

    let tabs = visual.debug_bounds("replay-tabs").ok_or("missing tabs")?;
    let initial = list(visual)?;
    wheel(visual, tabs.origin, pixels(px(80.) - initial.top()));
    cx.refresh()?;
    let viewport = list(visual)?;
    assert!(
        viewport.top() < initial.top(),
        "wheel over tabs should scroll the page"
    );
    let pointer = point(viewport.center().x, viewport.top() + px(20.));
    let before = rift(visual).ok_or("missing visible Rift event")?;
    cx.executor().advance_clock(GESTURE_TIMEOUT);
    wheel(visual, pointer, line(-2.));
    cx.refresh()?;
    assert_eq!(list(visual)?, viewport);
    assert!(rift(visual).is_none_or(|after| after.top() < before.top()));

    for delta in [px(100_000.), px(40.), px(-100_000.), px(-40.)] {
        let edge = point(viewport.right() - px(1.), pointer.y);
        wheel(visual, edge, pixels(delta));
        cx.refresh()?;
        assert_eq!(
            list(visual)?,
            viewport,
            "the event list owns the wheel at both ends"
        );
        if delta > px(0.) {
            let first = visual
                .debug_bounds("transcript-event-0")
                .ok_or("missing first event")?;
            assert_eq!(first.top(), viewport.top());
            assert_eq!(first.left(), viewport.left());
            assert_eq!(
                viewport.right() - first.right(),
                gpui_kit::component::scroll::Scrollbar::width()
            );
        }
    }
    let score_pointer = point(scoreboard(visual)?.center().x, pointer.y);
    wheel(visual, score_pointer, line(2.));
    cx.refresh()?;
    assert_eq!(
        list(visual)?,
        viewport,
        "a list gesture cannot scroll the page"
    );
    cx.executor().advance_clock(GESTURE_TIMEOUT);
    wheel(visual, score_pointer, line(2.));
    cx.refresh()?;
    assert!(
        list(visual)?.top() > viewport.top(),
        "wheel over the scoreboard should scroll the page"
    );
    Ok(())
}

fn check_patron_pits(visual: &mut VisualTestContext, artwork: &ReplayMapArtwork) -> TestResult {
    let pits = artwork
        .patron_pits
        .as_ref()
        .ok_or("missing authored Patron pits")?;
    let map = visual
        .map_bounds("map-terrain")
        .ok_or("missing native map")?;
    let [minimum, maximum] = artwork.bounds_units;
    let side_units = (maximum[0] - minimum[0]).max(maximum[1] - minimum[1]);
    let center_units = [
        f64::midpoint(minimum[0], maximum[0]),
        f64::midpoint(minimum[1], maximum[1]),
    ];
    for (selector, image_selector, pit) in [
        ("map-amber-patron", "map-amber-patron-image", &pits.amber),
        (
            "map-sapphire-patron",
            "map-sapphire-patron-image",
            &pits.sapphire,
        ),
    ] {
        let circle = visual.map_bounds(selector).ok_or(selector)?;
        assert_eq!(
            pit.radius_units.to_bits(),
            550.0_f64.to_bits(),
            "{selector}"
        );
        let diameter = f64::from(map.size.width) * (2.0 * pit.radius_units / side_units);
        assert!((f64::from(circle.size.width) - diameter).abs() <= 1.0);
        assert!((f64::from(circle.size.height) - diameter).abs() <= 1.0);
        let offset = circle.center() - map.center();
        let expected_x =
            f64::from(map.size.width) * ((pit.position_units[0] - center_units[0]) / side_units);
        let expected_y =
            f64::from(map.size.height) * ((center_units[1] - pit.position_units[1]) / side_units);
        assert!((f64::from(offset.x) - expected_x).abs() <= 1.0);
        assert!((f64::from(offset.y) - expected_y).abs() <= 1.0);
        let image = visual.map_bounds(image_selector).ok_or(image_selector)?;
        let interior_width = image.size.width / 0.65;
        assert!(((circle.size.width - interior_width) / 2. - px(1.5)).abs() < px(0.01));
        let image_offset = image.center() - circle.center();
        assert!(image_offset.x.abs() <= px(1.0) && image_offset.y.abs() <= px(1.0));
        let image_corner =
            f64::from(image.size.width / 2.0).hypot(f64::from(image.size.height / 2.0));
        assert!(image_corner + 1.0 < f64::from(circle.size.width / 2.0));
    }
    Ok(())
}

fn check_map_marker_geometry(
    visual: &mut VisualTestContext,
    terrain: gpui::Bounds<Pixels>,
) -> TestResult {
    let frame = visual
        .map_bounds("map-player")
        .ok_or("missing player badge")?;
    let image = visual
        .map_bounds("map-player-image")
        .ok_or("missing player portrait")?;
    assert_eq!(frame.size.width, frame.size.height);
    assert!((px(18.)..=px(24.)).contains(&frame.size.width));
    assert_eq!(image.size.width, image.size.height);
    let padding = (frame.size.width - image.size.width) / 2.;
    assert!((padding - frame.size.width / 12.).abs() < px(0.001));
    assert!((frame.center() - image.center()).magnitude() < 0.001);
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let diameter = px(4.5).scale(scale);
        let terrain = terrain.scale(scale);
        let teams = [MatchTeam::Amber, MatchTeam::Sapphire]
            .map(|team| crate::theme::color::team(team).accent);
        assert!(
            scene_paints(window.rendered_scene()).iter().any(|path| {
                let center = path.bounds.center();
                terrain.contains(&center)
                    && (path.bounds.size.width - diameter).0.abs() < 0.25
                    && (path.bounds.size.height - diameter).0.abs() < 0.25
                    && path
                        .color
                        .as_solid()
                        .is_some_and(|color| teams.contains(&color))
                    && (center.x.0.fract().abs() > 0.01 || center.y.0.fract().abs() > 0.01)
            }),
            "the wave at tick 19202 contains fractional, fixed-diameter troopers"
        );
    });
    Ok(())
}

fn check_objective_sizes(visual: &mut VisualTestContext, map_side: Pixels) -> TestResult {
    assert!(visual.debug_bounds("map-layers-trigger").is_some());
    assert!(visual.debug_bounds("replay-playback-card").is_some());
    let camp = crate::theme::color::camp();
    let shop = crate::theme::color::shop();
    for (marker, diameter, color) in [
        ("map-shop", crate::theme::replay_icon::shop(map_side), shop),
        ("map-camp", crate::theme::replay_icon::camp(map_side), camp),
        (
            "map-sacrifice",
            crate::theme::replay_icon::camp(map_side),
            camp,
        ),
    ] {
        let bounds = visual
            .map_bounds(marker)
            .ok_or_else(|| format!("missing marker {marker}"))?;
        assert!((bounds.size.width - diameter).abs() <= px(1.0), "{marker}");
        assert!((bounds.size.height - diameter).abs() <= px(1.0), "{marker}");
        visual.update(|window, _| {
            let bounds = bounds.scale(window.scale_factor());
            assert!(
                window
                    .rendered_scene()
                    .monochrome_sprites
                    .iter()
                    .any(|sprite| {
                        sprite.color == color && bounds.contains(&sprite.bounds.center())
                    }),
                "{marker} must paint its game color at its map position"
            );
        });
    }
    Ok(())
}

fn check_rift_lifecycle(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    dashboard: &Entity<Dashboard>,
    artwork: &ReplayMapArtwork,
) -> TestResult {
    let [minimum, maximum] = artwork.bounds_units;
    let side_units = (maximum[0] - minimum[0]).max(maximum[1] - minimum[1]);
    let diameter_units = 40.0 / 0.0254;
    let map = visual
        .map_bounds("map-terrain")
        .ok_or("missing native map")?;
    for (tick, icon) in [
        (49_032, None),
        (49_033, Some("map-rift-emerging")),
        (49_034, Some("map-rift-contestable")),
        (50_399, None),
    ] {
        dashboard.update(cx, |dashboard, cx| {
            dashboard.pin_tick(GameTick(tick), cx);
        });
        cx.refresh()?;
        let circle = visual.map_bounds("map-rift-area");
        if let Some(icon) = icon {
            let circle = circle.ok_or("missing Rift area")?;
            let icon = visual.map_bounds(icon).ok_or("missing Rift icon")?;
            let diameter = f64::from(map.size.width) * (diameter_units / side_units);
            assert!((f64::from(circle.size.width) - diameter).abs() <= 1.0);
            assert!((f64::from(circle.size.height) - diameter).abs() <= 1.0);
            if tick == 49_033 {
                check_rift_stroke(visual, circle, crate::theme::color::unclaimed());
            } else {
                let purple = crate::theme::color::rift();
                check_rift_stroke(visual, circle, purple);
                cx.executor().advance_clock(GESTURE_TIMEOUT);
                visual.simulate_mouse_move(icon.center(), None, Modifiers::default());
                visual.simulate_event(ScrollEvent {
                    position: icon.center(),
                    delta: ScrollDelta::Lines(point(0., 20.)),
                    ..Default::default()
                });
                cx.refresh()?;
                let zoomed = visual
                    .map_bounds("map-rift-area")
                    .ok_or("missing zoomed Rift area")?;
                assert!((zoomed.size.width - circle.size.width * 3.).abs() < px(1.));
                check_rift_stroke(visual, zoomed, purple);
                check_patron_pits(visual, artwork)?;
            }
            let offset = circle.center() - icon.center();
            assert!(offset.x.abs() <= px(1.0) && offset.y.abs() <= px(1.0));
        } else {
            assert!(circle.is_none(), "Rift area visible at tick {tick}");
            assert!(visual.map_bounds("map-rift-emerging").is_none());
            assert!(visual.map_bounds("map-rift-contestable").is_none());
        }
    }
    Ok(())
}

fn check_rift_stroke(
    visual: &mut VisualTestContext,
    circle: gpui::Bounds<Pixels>,
    tint: gpui::Hsla,
) {
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let area = circle.scale(scale);
        let center = area.center();
        let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
        let found = window.rendered_scene().paths.iter().any(|path| {
            paints.clear();
            curves.clear();
            tiles.clear();
            path.append_to(&mut paints, &mut curves, &mut tiles);
            if !paints.iter().any(|paint| {
                paint.color.as_solid() == Some(tint)
                    && (paint.bounds.size.width - area.size.width).0.abs() <= 1.
                    && (paint.bounds.center().x - center.x).0.abs() <= 1.
                    && (paint.bounds.center().y - center.y).0.abs() <= 1.
            }) {
                return false;
            }
            let inner_radius = curves
                .iter()
                .flat_map(|curve| [curve.p0, curve.p1])
                .map(|p| (p.x - center.x.0).hypot(p.y - center.y.0))
                .fold(f32::INFINITY, f32::min);
            let width = (area.size.width.0 / 2. - inner_radius) / scale;
            assert!(
                (width - 1.5).abs() < 0.2,
                "Rift stroke measured {width} logical px"
            );
            true
        });
        assert!(found, "missing Rift capture ring at {area:?}");
    });
}

fn seek_to_event_marker(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    selector: &'static str,
) -> TestResult {
    let marker = visual.debug_bounds(selector).ok_or(selector)?;
    let mods = Modifiers::default();
    visual.simulate_mouse_move(marker.center(), None, mods);
    visual.simulate_click(marker.center(), mods);
    visual.simulate_mouse_move(point(px(1.0), px(1.0)), None, mods);
    cx.refresh()?;
    Ok(())
}

fn drag_to_track_center(visual: &mut VisualTestContext, track: gpui::Bounds<Pixels>) {
    let modifiers = Modifiers::default();
    let button = MouseButton::Left;
    let start = point(track.left() + track.size.width * 0.25, track.center().y);
    let first_move = point(track.left() + track.size.width * 0.4, track.center().y);
    visual.simulate_mouse_move(start, None, modifiers);
    visual.simulate_mouse_down(start, button, modifiers);
    visual.simulate_mouse_move(first_move, Some(button), modifiers);
    visual.simulate_mouse_move(track.center(), Some(button), modifiers);
    visual.simulate_mouse_up(track.center(), button, modifiers);
}

#[test]
fn the_seek_progress_uses_the_slider_color() -> TestResult {
    let Some(mut page) = ReplayPage::open(MAP_PAGE_SIZE)? else {
        return Ok(());
    };
    page.cx.refresh()?;
    let progress = page
        .visual
        .debug_bounds("replay-seek-progress")
        .ok_or("missing seek progress")?;
    page.visual.update(|window, cx| {
        let theme = gpui_kit::component::ActiveTheme::theme(cx);
        let progress = window
            .pixel_snap_bounds(progress)
            .scale(window.scale_factor());
        let fills: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.bounds == progress && !quad.background.is_transparent())
            .collect();
        assert!(
            fills
                .iter()
                .any(|fill| fill.background == theme.slider_bar.into()),
            "missing seek progress fill"
        );
    });
    Ok(())
}
