use gpui::{Modifiers, Pixels, ScrollDelta, ScrollEvent, VisualTestContext, point, px};
use gpui_kit::component::scroll::Scrollbar;
use soular_test_support::TestResult;

use super::{click_control, open_workspace};
use crate::test_support::{bounds, pixels, test_context};
use crate::theme::{size, space};

fn check_metric_layout(visual: &mut VisualTestContext, sidebar_width: Pixels) -> TestResult {
    let inset = pixels(visual, space::PAGE_INSET);
    let gap = pixels(visual, space::SECTION_GAP);
    let search = bounds(visual, "metric-search")?;
    let tabs = bounds(visual, "reference-tabs")?;
    let list = bounds(visual, "metric-list")?;
    assert_eq!(tabs.top(), inset);
    assert_eq!(tabs.left(), sidebar_width + inset);
    assert_eq!(tabs.right(), size::MIN_WINDOW.width - inset);
    for id in ["reference-tab-Metrics", "reference-tab-Shortcuts"] {
        assert!(bounds(visual, id)?.is_contained_within(&tabs));
    }
    assert_eq!(search.right(), tabs.right());
    assert_eq!(search.top(), tabs.bottom() + gap);
    assert_eq!(list.top(), search.bottom() + gap);
    assert_eq!(list.left(), sidebar_width + inset);
    assert_eq!(list.bottom(), size::MIN_WINDOW.height - inset);
    assert!((search.right() - Scrollbar::width()..=search.right()).contains(&list.right()));
    Ok(())
}

#[test]
fn scrolling_the_metric_cards_keeps_search_and_navigation_in_place() -> TestResult {
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("sidebar-Reference", &mut visual, &mut cx)?;
    let search = bounds(&mut visual, "metric-search")?;
    let tab = bounds(&mut visual, "reference-tab-Metrics")?;
    let list = bounds(&mut visual, "metric-list")?;
    let grid = bounds(&mut visual, "metric-grid")?;
    assert!(grid.bottom() > list.bottom());
    visual.simulate_mouse_move(list.center(), None, Modifiers::default());
    visual.simulate_event(ScrollEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -list.size.height)),
        ..Default::default()
    });
    cx.refresh()?;
    assert!(bounds(&mut visual, "metric-grid")?.top() < grid.top());
    assert_eq!(bounds(&mut visual, "metric-search")?, search);
    assert_eq!(bounds(&mut visual, "reference-tab-Metrics")?, tab);
    cx.quit();
    Ok(())
}

#[test]
fn reference_keeps_the_metric_search_when_reopening_from_the_collapsed_sidebar() -> TestResult {
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("sidebar-Reference", &mut visual, &mut cx)?;
    check_metric_layout(&mut visual, size::WIDE_SIDEBAR_WIDTH)?;
    click_control("metric-search", &mut visual, &mut cx)?;
    visual.simulate_input("rift");
    cx.run_until_parked();
    cx.refresh()?;
    assert!(visual.debug_bounds("metric-rifts_won").is_some());
    assert!(visual.debug_bounds("metric-net_worth").is_none());

    click_control("sidebar-Replays", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("metric-search").is_none());
    assert!(visual.debug_bounds("metric-list").is_none());
    click_control("sidebar-toggle", &mut visual, &mut cx)?;
    click_control("sidebar-Reference", &mut visual, &mut cx)?;
    check_metric_layout(&mut visual, size::COLLAPSED_SIDEBAR_WIDTH)?;
    assert!(visual.debug_bounds("metric-net_worth").is_none());
    let list = bounds(&mut visual, "metric-list")?;
    let rifts = bounds(&mut visual, "metric-rifts_won")?;
    assert_eq!(rifts.intersect(&list), rifts);
    cx.quit();
    Ok(())
}

#[test]
fn shortcut_reference_works_without_a_replay_and_preserves_the_metric_filter() -> TestResult {
    let mut cx = test_context();
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("sidebar-Reference", &mut visual, &mut cx)?;
    click_control("metric-search", &mut visual, &mut cx)?;
    visual.simulate_input("healing");
    cx.run_until_parked();
    cx.refresh()?;
    assert!(visual.debug_bounds("metric-hero_healing").is_some());
    assert!(visual.debug_bounds("metric-hero_damage").is_none());

    let navigation = bounds(&mut visual, "reference-tabs")?;
    click_control("reference-tab-Shortcuts", &mut visual, &mut cx)?;
    assert_eq!(bounds(&mut visual, "reference-tabs")?, navigation);
    assert!(visual.debug_bounds("metric-search").is_none());
    assert!(visual.debug_bounds("metric-list").is_none());
    assert!(visual.debug_bounds("navigation-shortcuts-card").is_none());
    let viewport = bounds(&mut visual, "reference-shortcuts")?;
    assert_eq!(
        viewport.top(),
        navigation.bottom() + pixels(&mut visual, space::SECTION_GAP)
    );
    let card = bounds(&mut visual, "playback-shortcuts-card")?;
    assert_eq!(card.intersect(&viewport), card, "{card:?} in {viewport:?}");
    assert_eq!(card.left(), navigation.left());
    assert!(card.right() < navigation.right());
    assert!(bounds(&mut visual, "shortcut-space")?.is_contained_within(&card));
    assert!(bounds(&mut visual, "shortcut-down")?.is_contained_within(&card));

    cx.simulate_window_resize(window, size::DEFAULT_WINDOW);
    cx.refresh()?;
    let wide = bounds(&mut visual, "playback-shortcuts-card")?;
    let tabs = bounds(&mut visual, "reference-tabs")?;
    assert_eq!(wide.left(), tabs.left());
    assert!(wide.right() < tabs.right());
    assert_eq!(wide.size, card.size);
    cx.simulate_window_resize(window, size::MIN_WINDOW);
    cx.refresh()?;
    click_control("reference-tab-Metrics", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("playback-shortcuts-card").is_none());
    check_metric_layout(&mut visual, size::WIDE_SIDEBAR_WIDTH)?;
    assert!(visual.debug_bounds("metric-hero_healing").is_some());
    assert!(visual.debug_bounds("metric-hero_damage").is_none());
    cx.quit();
    Ok(())
}
