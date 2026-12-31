use std::time::Duration;

use gpui::TouchPhase;
use gpui_kit::component::select::SelectItem as _;

use super::*;
use crate::replay::transcript::EventType;

const WINDOWS: [Size<Pixels>; 2] = [size(px(960.), px(640.)), size(px(1920.), px(900.))];

fn wheel(
    page: &mut ReplayPage,
    position: gpui::Point<Pixels>,
    delta: ScrollDelta,
    touch_phase: TouchPhase,
) -> TestResult {
    page.visual.simulate_event(ScrollEvent {
        position,
        delta,
        touch_phase,
        ..Default::default()
    });
    page.cx.refresh()?;
    Ok(())
}

fn pixels(y: f32) -> ScrollDelta {
    ScrollDelta::Pixels(point(px(0.), px(y)))
}

#[test]
fn returning_to_overview_uses_its_own_scrollbar_and_lineup_on_the_first_frame() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(1864.), px(1190.)))? else {
        return Ok(());
    };
    let geometry = |visual: &mut VisualTestContext| -> TestResult<_> {
        Ok([
            bounds(visual, "replay-tabs")?,
            bounds(visual, "hero-lineup")?,
            bounds(visual, "lineup-team-1")?,
            bounds(visual, "replay-playback-card")?,
        ])
    };
    let expected = geometry(&mut page.visual)?;
    let overview = bounds(&mut page.visual, "replay-content")?;
    for (height, fits) in [(1190., false), (3000., true), (1190., false)] {
        click(&mut page.visual, "replay-tab-Comparison")?;
        page.cx
            .simulate_window_resize(page.window, size(px(1864.), px(height)));
        page.cx.refresh()?;
        let comparison = bounds(&mut page.visual, "replay-content")?;
        assert!(comparison.size.width > overview.size.width);
        page.visual.update(|window, app| {
            page.dashboard.update(app, |view, cx| {
                view.select_page(DashboardPage::Overview, cx);
            });
            window.draw(app).clear(app);
        });
        let first = geometry(&mut page.visual)?;
        if fits {
            assert_eq!(
                bounds(&mut page.visual, "replay-content")?.size.width,
                comparison.size.width
            );
        } else {
            assert_eq!(first, expected);
        }
        page.cx.refresh()?;
        assert_eq!(geometry(&mut page.visual)?, first);
    }
    Ok(())
}

#[test]
fn clipped_map_skips_paint_until_scrolled_into_view() -> TestResult {
    let Some(mut page) = ReplayPage::open(WINDOWS[0])? else {
        return Ok(());
    };
    let viewport = bounds(&mut page.visual, "replay-content")?;
    let map = bounds(&mut page.visual, "tactical-map")?;
    assert!(map.top() >= viewport.bottom());
    assert!(page.visual.map_bounds("map-terrain").is_none());
    center_page_on(&mut page.cx, &mut page.visual, "tactical-map")?;
    assert!(page.visual.map_bounds("map-terrain").is_some());
    Ok(())
}

#[test]
fn replay_tabs_and_playback_stay_usable_while_either_page_scrolls() -> TestResult {
    for window in WINDOWS {
        let Some(mut page) = ReplayPage::open(window)? else {
            return Ok(());
        };
        for (content, next) in [
            ("hero-lineup", "replay-tab-Comparison"),
            ("lane-comparison-card", "replay-tab-Overview"),
        ] {
            let tabs = bounds(&mut page.visual, "replay-tabs")?;
            let viewport = bounds(&mut page.visual, "replay-content")?;
            let playback = bounds(&mut page.visual, "replay-playback-card")?;
            assert!(tabs.bottom() < viewport.top() && viewport.bottom() < playback.top());
            assert_eq!(tabs.top(), window.height - playback.bottom());

            let first = bounds(&mut page.visual, content)?;
            assert_eq!(first.top(), viewport.top());
            let fits = content == "lane-comparison-card"
                && first
                    .bottom()
                    .max(bounds(&mut page.visual, "formations-card")?.bottom())
                    <= viewport.bottom();
            let pointer = point(viewport.left() + px(2.), viewport.center().y);
            wheel(&mut page, pointer, pixels(-160.), TouchPhase::Started)?;
            let after = bounds(&mut page.visual, content)?;
            if fits {
                assert_eq!(after, first);
            } else {
                assert!(after.top() < first.top());
            }
            assert_eq!(bounds(&mut page.visual, "replay-tabs")?, tabs);
            assert_eq!(bounds(&mut page.visual, "replay-playback-card")?, playback);

            let before = page.displayed();
            click(&mut page.visual, "replay-rewind")?;
            page.cx.refresh()?;
            assert!(page.displayed() < before);
            for playing in [true, false] {
                click(&mut page.visual, "replay-play-pause")?;
                page.cx.refresh()?;
                assert_eq!(
                    page.cx.read(|app| page.dashboard.read(app).is_playing()),
                    playing
                );
            }
            let tick = page.displayed();
            click(&mut page.visual, next)?;
            page.cx.refresh()?;
            assert_eq!(page.displayed(), tick);
        }
        assert_eq!(
            bounds(&mut page.visual, "hero-lineup")?.top(),
            bounds(&mut page.visual, "replay-content")?.top()
        );
    }
    Ok(())
}

fn move_below_pointer(
    page: &mut ReplayPage,
    selector: &'static str,
) -> TestResult<gpui::Point<Pixels>> {
    let viewport = bounds(&mut page.visual, "replay-content")?;
    let initial = bounds(&mut page.visual, selector)?;
    let tabs = bounds(&mut page.visual, "replay-tabs")?;
    let top = initial.top().min(viewport.bottom() - px(80.));
    if initial.top() > top {
        scroll_page(
            &mut page.cx,
            &mut page.visual,
            tabs.center(),
            top - initial.top(),
        )?;
    }
    page.cx.executor().advance_clock(Duration::from_millis(200));
    let before = bounds(&mut page.visual, selector)?;
    let pointer = point(before.center().x, before.top() - px(16.));
    assert!(viewport.contains(&pointer) && !before.contains(&pointer));
    page.visual
        .simulate_mouse_move(pointer, None, Modifiers::default());
    wheel(page, pointer, pixels(-64.), TouchPhase::Moved)?;
    let after = bounds(&mut page.visual, selector)?;
    assert_eq!(after.top(), before.top() - px(64.));
    assert!(after.contains(&pointer));
    Ok(pointer)
}

#[test]
fn scrolling_the_page_under_a_stationary_pointer_never_zooms_the_map() -> TestResult {
    for window in WINDOWS {
        let Some(mut page) = ReplayPage::open(window)? else {
            return Ok(());
        };
        let pointer = move_below_pointer(&mut page, "tactical-map")?;
        let map = |page: &mut ReplayPage| bounds(&mut page.visual, "tactical-map");
        let zoom = |page: &ReplayPage| {
            page.cx
                .read(|app| crate::replay::map::zoom_text(page.dashboard.read(app).map_camera))
        };
        let initial = map(&mut page)?;
        let tick = page.displayed();
        for distance in [12., -20.] {
            page.cx.executor().advance_clock(Duration::from_millis(199));
            let before = map(&mut page)?;
            wheel(&mut page, pointer, pixels(distance), TouchPhase::Moved)?;
            assert_eq!(map(&mut page)?.top(), before.top() + px(distance));
            assert_eq!(zoom(&page), "100%");
        }
        let scrolled = map(&mut page)?;
        assert_ne!(scrolled, initial);
        page.cx.executor().advance_clock(Duration::from_millis(200));
        wheel(&mut page, pointer, pixels(48.), TouchPhase::Moved)?;
        assert_eq!(zoom(&page), "115%");
        assert_eq!(map(&mut page)?, scrolled);
        let outside = point(pointer.x, scrolled.top() - px(8.));
        wheel(&mut page, outside, pixels(24.), TouchPhase::Moved)?;
        assert_eq!(map(&mut page)?, scrolled);
        assert_eq!(page.displayed(), tick);
        wheel(&mut page, outside, pixels(24.), TouchPhase::Started)?;
        assert_eq!(map(&mut page)?.top(), scrolled.top() + px(24.));
    }
    Ok(())
}

#[test]
fn match_events_only_scroll_after_the_page_gesture_releases() -> TestResult {
    for window in WINDOWS {
        let Some(mut page) = ReplayPage::open(window)? else {
            return Ok(());
        };
        page.dashboard.update(&mut page.cx, |dashboard, cx| {
            dashboard.pin_tick(GameTick(50_399), cx);
        });
        page.cx.refresh()?;
        let pointer = move_below_pointer(&mut page, "transcript-scroll")?;
        let list = |page: &mut ReplayPage| bounds(&mut page.visual, "transcript-scroll");
        let row = |page: &mut ReplayPage| bounds(&mut page.visual, "transcript-rift-50399");
        let before = list(&mut page)?;
        let active = row(&mut page)?;
        assert!(active.top() >= before.top() && active.bottom() <= before.bottom());
        let relative = active.top() - before.top();
        let line = page.visual.update(|window, _| window.line_height());
        let delta = ScrollDelta::Lines(point(0., -1.));
        page.cx.executor().advance_clock(Duration::from_millis(199));
        wheel(&mut page, pointer, delta, TouchPhase::Moved)?;
        let after = list(&mut page)?;
        assert_eq!(after.top(), before.top() - line.round());
        assert_eq!(row(&mut page)?.top() - after.top(), relative);
        let moved = pointer + point(px(3.), px(1.));
        page.visual
            .simulate_mouse_move(moved, None, Modifiers::default());
        wheel(&mut page, moved, pixels(8.), TouchPhase::Moved)?;
        let viewport = list(&mut page)?;
        assert_eq!(viewport.top(), after.top() + px(8.));
        assert_eq!(row(&mut page)?.top() - viewport.top(), relative);
        page.cx.executor().advance_clock(Duration::from_millis(200));
        wheel(&mut page, moved, pixels(-12.), TouchPhase::Moved)?;
        assert_eq!(list(&mut page)?, viewport);
        assert_eq!(row(&mut page)?.top() - viewport.top(), relative - px(12.));
    }
    Ok(())
}

#[test]
fn momentum_stays_on_the_page_until_cancellation_or_a_new_gesture() -> TestResult {
    let Some(mut page) = ReplayPage::open(WINDOWS[0])? else {
        return Ok(());
    };
    page.visual.update(|window, _| window.activate_window());
    page.cx.run_until_parked();
    assert!(page.visual.update(|window, _| window.is_window_active()));
    let pointer = move_below_pointer(&mut page, "tactical-map")?;
    let map = |page: &mut ReplayPage| bounds(&mut page.visual, "tactical-map");
    let before = map(&mut page)?;
    wheel(&mut page, pointer, pixels(0.), TouchPhase::Ended)?;
    wheel(&mut page, pointer, pixels(8.), TouchPhase::Moved)?;
    let after = map(&mut page)?;
    assert_eq!(after.top(), before.top() + px(8.));
    wheel(&mut page, pointer, pixels(0.), TouchPhase::Cancelled)?;
    wheel(&mut page, pointer, pixels(48.), TouchPhase::Moved)?;
    assert_eq!(map(&mut page)?, after);
    page.visual.deactivate_window();
    assert!(!page.visual.update(|window, _| window.is_window_active()));
    page.visual.update(|window, _| window.activate_window());
    page.cx.run_until_parked();
    assert!(page.visual.update(|window, _| window.is_window_active()));
    page.cx.refresh()?;
    let outside = point(pointer.x, after.top() - px(8.));
    wheel(&mut page, outside, pixels(8.), TouchPhase::Moved)?;
    assert_eq!(map(&mut page)?.top(), before.top() + px(16.));
    Ok(())
}

#[test]
fn a_short_filtered_list_allows_page_scrolling() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(960.), px(3200.)))? else {
        return Ok(());
    };
    for kind in EventType::ALL {
        if kind != EventType::Rift {
            click(&mut page.visual, "transcript-filter-trigger")?;
            page.cx.refresh()?;
            page.visual.simulate_input(&kind.title());
            page.cx.refresh()?;
            page.visual.simulate_keystrokes("enter escape");
            page.cx.refresh()?;
        }
    }
    page.cx.simulate_window_resize(page.window, WINDOWS[0]);
    page.cx.refresh()?;
    let pointer = move_below_pointer(&mut page, "transcript-scroll")?;
    let list = bounds(&mut page.visual, "transcript-scroll")?;
    assert!(page.visual.debug_bounds("transcript-rift-50399").is_some());
    page.cx.executor().advance_clock(Duration::from_millis(200));
    wheel(&mut page, pointer, pixels(12.), TouchPhase::Moved)?;
    let after = bounds(&mut page.visual, "transcript-scroll")?;
    assert_eq!(after.top(), list.top() + px(12.));
    let header = point(pointer.x, after.top() - px(8.));
    wheel(&mut page, header, pixels(8.), TouchPhase::Moved)?;
    assert_eq!(
        bounds(&mut page.visual, "transcript-scroll")?.top(),
        list.top() + px(20.)
    );
    Ok(())
}
