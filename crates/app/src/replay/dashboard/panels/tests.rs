use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, NoopTextSystem, Pixels,
    Size, Window, point, px, size,
};
use soular_analysis::GameTick;
use soular_corpus::Corpus;
use soular_test_support::TestResult;

use super::{Dashboard, Panel};
use crate::replay::charts::PlotHost as _;
use crate::replay::{model::PreparedReplay, transcript::EventType};

const TEST_TICKS: u32 = 96;

type OpenDashboard = (
    HeadlessAppContext,
    AnyWindowHandle,
    Entity<Dashboard>,
    Arc<PreparedReplay>,
);

fn open_dashboard(viewport: Size<Pixels>) -> TestResult<Option<OpenDashboard>> {
    let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(None);
    };
    let prepared = crate::replay::tests::shared_replay(&replay)?.replay;
    let mut app = HeadlessAppContext::with_asset_source(
        Arc::new(NoopTextSystem),
        Arc::new(crate::artwork::AppAssets),
    );
    app.update(gpui_kit::init);
    let mut dashboard = None;
    let handle = app.open_window(viewport, |window, cx| {
        let view = cx.new(|cx| Dashboard::new(prepared.clone(), window, cx));
        dashboard = Some(view.clone());
        cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
    })?;
    let dashboard = dashboard.ok_or("missing dashboard")?;
    Ok(Some((app, handle.into(), dashboard, prepared)))
}

#[test]
fn clipped_readings_stay_cached_until_their_first_visible_frame() -> TestResult {
    let Some((mut app, handle, dashboard, prepared)) = open_dashboard(size(px(1920.), px(900.)))?
    else {
        return Ok(());
    };
    app.run_until_parked();
    app.update_window(handle, |_, window, cx| {
        for _ in 0..3 {
            window.draw(cx).clear(cx);
        }
    })?;
    app.update_window(handle, |_, window, cx| {
        let readings = [Panel::Scoreboard, Panel::Transcript];
        let is_clipped = |panel: Panel, app: &App| {
            dashboard.read(app).panels.0[panel.index()]
                .read(app)
                .geometry
                .clipped
                .get()
        };
        assert!(readings.iter().all(|&panel| is_clipped(panel, cx)));
        let before = counts(&dashboard, cx);
        dashboard.update(cx, |view, cx| view.pin_tick(prepared.time.start, cx));
        window.draw(cx).clear(cx);
        for panel in readings {
            assert_eq!(counts(&dashboard, cx)[panel.index()], before[panel.index()]);
        }
        let view = dashboard.read(cx);
        let scroll = view.scroll.page(view.page);
        let extent = scroll.max_offset().y;
        assert!(extent > px(0.));
        scroll.set_offset(point(px(0.), -extent));
        window.draw(cx).clear(cx);
        for panel in readings {
            assert!(!is_clipped(panel, cx));
            assert_eq!(
                counts(&dashboard, cx)[panel.index()],
                before[panel.index()] + 1
            );
        }
        let view = dashboard.read(cx);
        assert_eq!(view.snapshot.tick, prepared.time.start);
        assert_eq!(view.scroll.page(view.page).max_offset().y, extent);
    })?;
    Ok(())
}

#[test]
fn resizing_skips_hidden_rows_and_rebuilds_them_when_scrolled_into_view() -> TestResult {
    let Some((mut app, handle, dashboard, _)) = open_dashboard(size(px(1920.), px(900.)))? else {
        return Ok(());
    };
    app.run_until_parked();
    let _subscription = app.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        dashboard.update(cx, |_, cx| crate::window_resize::observe(window, cx))
    })?;
    let before = app.update(|app| counts(&dashboard, app));
    crate::test_support::headless_test_context(&app)
        .simulate_window_resize(handle, size(px(1921.), px(900.)));
    app.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let hidden = counts(&dashboard, cx);
        let view = dashboard.read(cx);
        let scroll = view.scroll.page(view.page);
        let extent = scroll.max_offset().y;
        assert!(extent > px(0.));
        scroll.set_offset(point(px(0.), -extent));
        window.draw(cx).clear(cx);
        let shown = counts(&dashboard, cx);
        for panel in [Panel::Transcript, Panel::Scoreboard] {
            let i = panel.index();
            assert_eq!(hidden[i], before[i]);
            assert!(shown[i] > hidden[i]);
        }
    })?;
    Ok(())
}

#[test]
fn playback_frames_are_queued_by_the_transport_and_never_by_a_render() -> TestResult {
    let Some((mut app, handle, dashboard, _)) = open_dashboard(size(px(1150.), px(3000.)))? else {
        return Ok(());
    };
    app.run_until_parked();
    app.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        while window.simulate_next_frame(cx) > 0 {
            window.draw(cx).clear(cx);
        }
        window.draw(cx).clear(cx);
        window.draw(cx).clear(cx);
        assert_eq!(
            window.simulate_next_frame(cx),
            0,
            "paused renders queue no frame"
        );
        let playing = |cx: &mut App| {
            dashboard.update(cx, |view, cx| {
                view.transport.toggle(view.prepared.time, Instant::now());
                cx.notify();
            });
        };
        playing(cx);
        window.draw(cx).clear(cx);
        window.draw(cx).clear(cx);
        assert_eq!(
            window.simulate_next_frame(cx),
            0,
            "a render starts no playback"
        );
        playing(cx);
        dashboard.update(cx, Dashboard::toggle_playback);
    })?;
    app.update_window(handle, |_, window, cx| {
        window.simulate_next_frame(cx);
        let view = dashboard.read(cx);
        assert_ne!(
            view.transport.position(view.prepared.time),
            view.prepared.time.start.into(),
            "the frame queued by starting playback advances it"
        );
    })?;
    Ok(())
}

#[test]
fn playback_interpolates_the_map_and_reuses_panels_until_their_readings_change() -> TestResult {
    let Some((mut app, handle, dashboard, prepared)) = open_dashboard(size(px(1150.), px(3000.)))?
    else {
        return Ok(());
    };
    let epoch = Instant::now();
    let first = prepared.time.start.0.saturating_add(TEST_TICKS / 2);
    let last = prepared.time.victory.0.saturating_sub(TEST_TICKS / 2);
    let kill = prepared
        .transcript
        .iter()
        .copied()
        .find(|event| {
            EventType::from(*event) == EventType::Kill && (first..=last).contains(&event.tick().0)
        })
        .ok_or("regression replay needs a recorded kill during play")?;
    let start = GameTick(kill.tick().0 - TEST_TICKS / 2);
    let tick_duration = Duration::from_secs_f64(prepared.time.tick_seconds());
    app.run_until_parked();
    app.update_window(handle, |_, window, cx| {
        dashboard.update(cx, |view, cx| {
            view.transport.seek(start, epoch);
            view.transport.toggle(view.prepared.time, epoch);
            view.cursor_changed(cx);
        });
        for _ in 0..3 {
            window.draw(cx).clear(cx);
        }
    })?;
    app.update_window(handle, |_, window, cx| {
        let before = counts(&dashboard, cx);
        dashboard.update(cx, |view, cx| {
            assert!(
                view.transport
                    .advance(view.prepared.time, epoch + tick_duration / 2)
            );
            view.playback_position_changed(cx);
            assert_eq!(view.snapshot.tick, start);
        });
        window.draw(cx).clear(cx);
        let after = counts(&dashboard, cx);
        for (index, (before, after)) in before.into_iter().zip(after).enumerate() {
            assert_eq!(
                after - before,
                usize::from(index == Panel::Map.index()),
                "fractional-frame panel {index}"
            );
        }
        check_ticks(&dashboard, &prepared, start, epoch, window, cx);
        check_fixed_cursor(&dashboard, window, cx);
        let before = counts(&dashboard, cx);
        dashboard.update(cx, |view, cx| {
            view.toggle_hero(prepared.roster[0].player.lobby_player_slot, cx);
        });
        window.draw(cx).clear(cx);
        for panel in [
            Panel::Lineup,
            Panel::Scoreboard,
            Panel::Difference,
            Panel::Trend,
            Panel::Transcript,
        ] {
            let index = panel.index();
            assert!(
                counts(&dashboard, cx)[index] > before[index],
                "selection must redraw panel {index}"
            );
        }
    })?;
    Ok(())
}

fn counts(dashboard: &Entity<Dashboard>, cx: &App) -> [usize; 7] {
    dashboard.read(cx).panel_draws(cx)
}

fn check_ticks(
    dashboard: &Entity<Dashboard>,
    prepared: &PreparedReplay,
    start: GameTick,
    epoch: Instant,
    window: &mut Window,
    cx: &mut App,
) {
    let tick_duration = Duration::from_secs_f64(prepared.time.tick_seconds());
    let mut previous = prepared.snapshot(start);
    for offset in 1..=TEST_TICKS {
        let t = GameTick(start.0 + offset);
        let expected = prepared.snapshot(t);
        let score_changed = previous.teams != expected.teams
            || previous
                .players
                .iter()
                .zip(&expected.players)
                .any(|(a, b)| a.score != b.score);
        let cards_changed = previous
            .players
            .iter()
            .zip(&expected.players)
            .filter(|(a, b)| a.card != b.card)
            .count();
        let event_at_tick = prepared
            .transcript
            .binary_search_by_key(&t, |event| event.tick())
            .is_ok();
        let before = counts(dashboard, cx);
        dashboard.update(cx, |view, cx| {
            view.transport.advance(
                view.prepared.time,
                epoch + tick_duration * offset + tick_duration / 4,
            );
            view.playback_position_changed(cx);
            assert_eq!(view.snapshot.tick, t);
        });
        window.draw(cx).clear(cx);
        let after = counts(dashboard, cx);
        let lineup = Panel::Lineup.index();
        assert_eq!(
            after[lineup] - before[lineup],
            cards_changed,
            "hero cards at tick {}",
            t.0
        );
        for (panel, changed) in [
            (Panel::Trend, false),
            (Panel::Difference, false),
            (Panel::Scoreboard, score_changed),
            (Panel::Transcript, event_at_tick),
        ] {
            let index = panel.index();
            assert_eq!(
                after[index] - before[index],
                usize::from(changed),
                "tick {} panel {index}",
                t.0
            );
        }
        previous = expected;
    }
}

fn check_fixed_cursor(dashboard: &Entity<Dashboard>, window: &mut Window, cx: &mut App) {
    let before = counts(dashboard, cx);
    dashboard.update(cx, Dashboard::toggle_playback);
    window.draw(cx).clear(cx);
    let paused = counts(dashboard, cx);
    for kind in [
        Panel::Trend,
        Panel::Difference,
        Panel::Lineup,
        Panel::Scoreboard,
    ] {
        let index = kind.index();
        assert_eq!(
            before[index], paused[index],
            "pausing on the same tick must preserve panel {index}"
        );
    }
    dashboard.update(cx, |view, cx| {
        view.preview_tick(
            crate::replay::transport::SeekSurface::Trend,
            view.selected_tick(),
            cx,
        );
    });
    window.draw(cx).clear(cx);
    let hovered = counts(dashboard, cx);
    for panel in [Panel::Trend, Panel::Difference] {
        assert_eq!(
            hovered[panel.index()],
            paused[panel.index()],
            "hover at the displayed tick must reuse the chart"
        );
    }
}
