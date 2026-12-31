use gpui::{Modifiers, MouseButton, NavigationDirection, VisualTestContext};
use soular_test_support::TestResult;

use super::{Page, REPORT_WINDOW, click_control, open_workspace};
use crate::test_support::{bounds, test_context};

fn mouse_navigation(visual: &mut VisualTestContext, direction: NavigationDirection) -> TestResult {
    let position = bounds(visual, "sidebar-Reference")?.center();
    let button = MouseButton::Navigate(direction);
    visual.simulate_mouse_down(position, button, Modifiers::default());
    visual.simulate_mouse_up(position, button, Modifiers::default());
    Ok(())
}

#[test]
fn history_uses_mouse_buttons_and_a_new_destination_replaces_the_forward_branch() -> TestResult {
    let mut cx = test_context();
    let (window, workspace) = open_workspace(&mut cx)?;
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("sidebar-Reference", &mut visual, &mut cx)?;
    click_control("sidebar-Reference", &mut visual, &mut cx)?;
    click_control("sidebar-Heroes", &mut visual, &mut cx)?;
    visual.simulate_keystrokes("alt-left cmd-[");
    cx.refresh()?;
    assert!(cx.read(|app| workspace.read(app).page == Page::Heroes));

    mouse_navigation(&mut visual, NavigationDirection::Back)?;
    cx.refresh()?;
    assert!(cx.read(|app| workspace.read(app).page == Page::Reference));
    mouse_navigation(&mut visual, NavigationDirection::Back)?;
    cx.refresh()?;
    assert!(cx.read(|app| workspace.read(app).page == Page::Replays));
    visual.simulate_keystrokes("alt-right cmd-]");
    cx.refresh()?;
    assert!(cx.read(|app| workspace.read(app).page == Page::Replays));
    mouse_navigation(&mut visual, NavigationDirection::Forward)?;
    cx.refresh()?;
    assert!(cx.read(|app| workspace.read(app).page == Page::Reference));
    mouse_navigation(&mut visual, NavigationDirection::Forward)?;
    cx.refresh()?;
    assert!(cx.read(|app| workspace.read(app).page == Page::Heroes));

    mouse_navigation(&mut visual, NavigationDirection::Back)?;
    cx.refresh()?;
    click_control("sidebar-Settings", &mut visual, &mut cx)?;
    mouse_navigation(&mut visual, NavigationDirection::Forward)?;
    cx.refresh()?;
    assert!(cx.read(|app| workspace.read(app).page == Page::Settings));
    cx.quit();
    Ok(())
}

#[test]
fn a_debug_report_blocks_history_without_consuming_the_previous_page() -> TestResult {
    let mut cx = test_context();
    let (window, workspace) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, REPORT_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("about", &mut visual, &mut cx)?;
    click_control("create-report", &mut visual, &mut cx)?;
    mouse_navigation(&mut visual, NavigationDirection::Back)?;
    cx.refresh()?;
    assert!(visual.debug_bounds("report-preview").is_some());
    visual.simulate_keystrokes("escape");
    cx.refresh()?;
    mouse_navigation(&mut visual, NavigationDirection::Back)?;
    cx.refresh()?;
    assert!(cx.read(|app| workspace.read(app).page == Page::Replays));
    cx.quit();
    Ok(())
}

#[test]
fn tab_keys_and_button_activation_do_not_move_focus_or_switch_pages() -> TestResult {
    let mut cx = test_context();
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("sidebar-Reference", &mut visual, &mut cx)?;
    click_control("reference-tab-Shortcuts", &mut visual, &mut cx)?;
    let focus = visual
        .update(|window, app| window.focused(app))
        .ok_or("no tab focus")?;
    for key in ["tab", "shift-tab", "home", "left", "enter", "space"] {
        visual.simulate_keystrokes(key);
        visual.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key)?,
        });
        cx.refresh()?;
        assert!(visual.update(|window, _| focus.is_focused(window)), "{key}");
        assert!(
            visual.debug_bounds("playback-shortcuts-card").is_some(),
            "{key}"
        );
    }
    click_control("reference-tab-Metrics", &mut visual, &mut cx)?;
    click_control("metric-search", &mut visual, &mut cx)?;
    visual.simulate_input("damage");
    visual.simulate_keystrokes("home tab shift-tab");
    visual.simulate_input("hero ");
    cx.run_until_parked();
    cx.refresh()?;
    assert!(visual.debug_bounds("metric-hero_damage").is_some());
    assert!(visual.debug_bounds("metric-objective_damage").is_none());
    cx.quit();
    Ok(())
}

#[test]
fn selecting_a_sidebar_destination_preserves_the_painted_label() -> TestResult {
    let mut cx = test_context();
    let (window, _) = open_workspace(&mut cx)?;
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let row = bounds(&mut visual, "sidebar-Performance")?;
    let glyphs = |visual: &mut VisualTestContext| {
        visual.update(|window, _| {
            let area = row.scale(window.scale_factor());
            let scene = window.rendered_scene();
            scene
                .monochrome_sprites
                .iter()
                .map(|sprite| (sprite.bounds, sprite.tile))
                .chain(
                    scene
                        .subpixel_sprites
                        .iter()
                        .map(|sprite| (sprite.bounds, sprite.tile)),
                )
                .filter(|(bounds, _)| area.contains(&bounds.center()))
                .collect::<Vec<_>>()
        })
    };
    let before = glyphs(&mut visual);
    assert!(before.len() >= Page::Performance.label().len());
    click_control("sidebar-Performance", &mut visual, &mut cx)?;
    assert_eq!(row, bounds(&mut visual, "sidebar-Performance")?);
    assert_eq!(before, glyphs(&mut visual));
    click_control("sidebar-Replays", &mut visual, &mut cx)?;
    assert_eq!(before, glyphs(&mut visual));
    cx.quit();
    Ok(())
}
