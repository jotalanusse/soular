use gpui::{Modifiers, VisualTestContext, point, px, size};
use soular_test_support::TestResult;

use super::{Workspace, click_control, open_workspace};
use crate::test_support::{bounds, pixels, selector};
use crate::theme::{self, space};

#[test]
fn the_performance_tab_shows_the_range_picker_and_the_allocation_bars() -> TestResult {
    let Some(replay) = soular_corpus::Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, workspace) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
    workspace.update(&mut cx, Workspace::choose_replay);
    cx.simulate_path_prompt_response(|_| Some(vec![replay.path.clone()]));
    cx.run_until_parked();
    cx.refresh()?;
    click_control("sidebar-Performance", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("performance-range").is_some());
    assert!(visual.debug_bounds("pause-measurements").is_none());
    assert!(visual.debug_bounds("about-region").is_none());
    let bar = visual
        .debug_bounds("allocation-bar-troopers")
        .ok_or("missing allocation bar")?;
    assert_eq!(bar.size.height, theme::size::METER_HEIGHT);
    let page = bounds(&mut visual, "performance-page")?;
    let graphics = bounds(&mut visual, "performance-graphics-card")?;
    assert!(graphics.bottom() > page.bottom());
    visual.simulate_mouse_move(page.center(), None, Modifiers::default());
    visual.simulate_event(gpui::ScrollEvent {
        position: page.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), -graphics.bottom())),
        ..Default::default()
    });
    cx.refresh()?;
    let end = bounds(&mut visual, "performance-graphics-card")?;
    assert!(end.is_contained_within(&page), "{end:?}, {page:?}");
    check_fields(&mut visual)?;
    Ok(())
}

#[test]
fn measurements_share_the_page_width_and_inspect_the_same_sample() -> TestResult {
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, workspace) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let performance = workspace.read_with(&cx, |workspace, _| workspace.performance.clone());
    performance.update(&mut cx, |page, cx| page.show_sample(cx));
    click_control("sidebar-Performance", &mut visual, &mut cx)?;
    let gap = pixels(&mut visual, space::SECTION_GAP);
    let inset = pixels(&mut visual, space::PAGE_INSET);
    let height = pixels(&mut visual, theme::size::HISTORY_PLOT_HEIGHT);
    for (width, window_height, last_in_row) in [
        (960., 1200., "cpu"),
        (1280., 860., "gpu"),
        (1280., 1440., "gpu"),
        (1920., 1200., "frame-time"),
    ] {
        cx.simulate_window_resize(window, size(px(width), px(window_height)));
        cx.refresh()?;
        cx.refresh()?;
        let page = bounds(&mut visual, "performance-page")?;
        let memory = bounds(&mut visual, "performance-memory-card")?;
        let cpu = bounds(&mut visual, "performance-cpu-card")?;
        let right = bounds(
            &mut visual,
            selector(format!("performance-{last_in_row}-card")),
        )?;
        let range = bounds(&mut visual, "performance-range")?;
        assert_eq!(range.top(), page.top() + inset);
        assert_eq!(range.right(), right.right());
        assert_eq!(memory.top(), range.bottom() + gap);
        assert_eq!(memory.left(), page.left() + inset);
        assert_eq!(memory.top(), right.top());
        assert_eq!(right.right(), page.right() - inset);
        assert!((cpu.left() - memory.right() - gap).abs() <= px(1.));
        let map = bounds(&mut visual, "performance-map-card")?;
        let cache = bounds(&mut visual, "performance-artwork-card")?;
        let graphics = bounds(&mut visual, "performance-graphics-card")?;
        let storage = bounds(&mut visual, "performance-storage-card")?;
        assert_eq!(map.left(), memory.left());
        assert_eq!(map.top(), cache.top());
        assert!((cache.left() - map.right() - gap).abs() <= px(1.));
        assert_eq!(graphics.top(), storage.top());
        assert!((storage.left() - graphics.right() - gap).abs() <= px(1.));
        assert_eq!(storage.right(), right.right());
        if last_in_row == "frame-time" {
            assert_eq!(cache.top(), graphics.top());
            assert!((graphics.left() - cache.right() - gap).abs() <= px(1.));
        } else {
            assert_eq!(cache.bottom() + gap, graphics.top());
            assert_eq!(cache.left(), storage.left());
            assert_eq!(map.left(), graphics.left());
        }
        let plot = bounds(&mut visual, "performance-memory-plot")?;
        check_fields(&mut visual)?;
        let sample = |age: f32| {
            point(
                plot.right()
                    - plot.size.width * (age / std::time::Duration::from_mins(5).as_secs_f32()),
                plot.center().y,
            )
        };
        visual.simulate_mouse_move(sample(10.), None, Modifiers::default());
        cx.refresh()?;
        for name in ["memory", "cpu", "gpu", "fps", "frame-time"] {
            let chart_part = |suffix| selector(format!("performance-{name}-{suffix}"));
            let graph = bounds(&mut visual, chart_part("plot"))?;
            let chip = bounds(&mut visual, chart_part("readout"))?;
            assert_eq!(
                graph.size.height, height,
                "{name} at {width} × {window_height}"
            );
            assert_eq!(
                graph.intersect(&chip),
                chip,
                "{name} at {width} × {window_height}"
            );
        }
        visual.simulate_mouse_move(cpu.origin, None, Modifiers::default());
        cx.refresh()?;
        assert!(visual.debug_bounds("performance-cpu-readout").is_none());
        visual.simulate_mouse_move(sample(60.), None, Modifiers::default());
        cx.refresh()?;
        assert!(visual.debug_bounds("performance-cpu-readout").is_some());
        assert!(visual.debug_bounds("performance-fps-readout").is_none());
        visual.simulate_mouse_move(sample(210.), None, Modifiers::default());
        cx.refresh()?;
        assert!(visual.debug_bounds("performance-cpu-readout").is_none());
    }
    Ok(())
}

#[test]
fn the_range_picker_rescales_all_histories_and_keeps_the_selection_across_pages() -> TestResult {
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, workspace) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    cx.simulate_window_resize(window, size(px(1280.), px(1100.)));
    let performance = workspace.read_with(&cx, |workspace, _| workspace.performance.clone());
    performance.update(&mut cx, |page, cx| page.show_sample(cx));
    cx.refresh()?;
    click_control("sidebar-Performance", &mut visual, &mut cx)?;
    for (keys, age) in [
        ("", 75),
        ("up enter", 15),
        ("down down enter", 150),
        ("up enter", 75),
    ] {
        if !keys.is_empty() {
            click_control("performance-range", &mut visual, &mut cx)?;
            visual.simulate_keystrokes(keys);
            cx.refresh()?;
            click_control("about", &mut visual, &mut cx)?;
            click_control("sidebar-Performance", &mut visual, &mut cx)?;
        }
        let plot = bounds(&mut visual, "performance-memory-plot")?;
        let at = point(plot.right() - plot.size.width / 4., plot.center().y);
        visual.simulate_mouse_move(at, None, Modifiers::default());
        cx.refresh()?;
        for (name, seconds) in [
            ("memory", 120),
            ("cpu", 120),
            ("gpu", 120),
            ("fps", 30),
            ("frame-time", 30),
        ] {
            let id = selector(format!("performance-{name}-readout"));
            assert_eq!(
                visual.debug_bounds(id).is_some(),
                age < seconds,
                "{name} at −{age}s"
            );
        }
    }
    Ok(())
}

fn check_fields(visual: &mut VisualTestContext) -> TestResult {
    let inset = crate::test_support::card_content_inset(visual);
    let gap = pixels(visual, space::SECTION_GAP);
    for (card, fields) in [
        (
            "performance-artwork-card",
            &["prepared", "pending", "hits", "requests"][..],
        ),
        ("performance-graphics-card", &["renderer", "adapter"][..]),
    ] {
        let area = bounds(visual, card)?;
        let mut previous_bottom = None;
        for field in fields {
            let row = bounds(visual, selector(format!("performance-{field}")))?;
            assert_eq!(row.left(), area.left() + inset, "{field}");
            assert_eq!(row.right(), area.right() - inset, "{field}");
            assert!(row.size.height > px(0.));
            assert!(row.is_contained_within(&area), "{field}");
            if let Some(bottom) = previous_bottom {
                assert_eq!(row.top(), bottom + gap, "{field}");
            }
            previous_bottom = Some(row.bottom());
        }
    }
    Ok(())
}
