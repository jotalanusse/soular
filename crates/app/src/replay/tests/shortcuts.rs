use super::*;
use crate::shortcuts::SKIP_SECONDS;

fn workspace_page(window_size: Size<Pixels>) -> TestResult<Option<ReplayPage>> {
    use crate::app::{SidebarPreference, Workspace};

    ReplayPage::open_with(crate::test_support::test_context(), window_size, |cx| {
        let (window, workspace) = crate::test_support::open_window(cx, |window, app| {
            app.set_global(SidebarPreference::default());
            app.new(|cx| Workspace::new(window, cx))
        })?;
        let view = cx.read(|app| workspace.read(app).replay.clone());
        Ok((window, view))
    })
}

fn press_and_release(visual: &mut VisualTestContext, key: &'static str) -> TestResult {
    visual.simulate_keystrokes(key);
    visual.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key)?,
    });
    Ok(())
}

#[test]
fn replay_shortcuts_share_the_transport_skip_and_ignore_repeated_space() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(1920.), px(1440.)))? else {
        return Ok(());
    };
    let time = page.prepared.time;
    let skip = i64::from(time.ticks_for_seconds(SKIP_SECONDS));
    page.visual.simulate_keystrokes("left");
    page.cx.refresh()?;
    let rewound = time.step(time.victory, -skip);
    assert_eq!(page.displayed(), rewound);
    page.visual.simulate_keystrokes("right");
    page.cx.refresh()?;
    assert_eq!(page.displayed(), time.victory);
    click(&mut page.visual, "replay-rewind")?;
    page.cx.refresh()?;
    assert_eq!(page.displayed(), rewound);
    page.visual.simulate_keystrokes("space");
    page.visual.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("space")?,
        is_held: true,
        prefer_character_input: false,
    });
    page.visual.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("space")?,
    });
    page.cx.refresh()?;
    assert!(page.cx.read(|app| page.dashboard.read(app).is_playing()));
    page.visual.simulate_keystrokes("space");
    page.cx.refresh()?;
    assert!(!page.cx.read(|app| page.dashboard.read(app).is_playing()));
    Ok(())
}

#[test]
fn tab_and_activation_keys_do_not_retarget_replay_commands_after_pointer_selection() -> TestResult {
    let Some(mut page) = workspace_page(size(px(1920.), px(1440.)))? else {
        return Ok(());
    };
    let focus = page
        .cx
        .read(|app| page.view.read(app).playback_focus())
        .ok_or("missing replay command target")?;
    for key in ["tab", "shift-tab"] {
        page.visual.simulate_keystrokes(key);
        page.cx.refresh()?;
        assert!(page.visual.update(|window, _| focus.is_focused(window)));
    }
    let slot = LobbyPlayerSlot(1);
    click(&mut page.visual, "lineup-player-1")?;
    page.cx.refresh()?;
    assert!(
        page.cx
            .read(|app| page.dashboard.read(app).is_hero_selected(slot))
    );
    press_and_release(&mut page.visual, "enter")?;
    page.cx.refresh()?;
    assert!(
        page.cx
            .read(|app| page.dashboard.read(app).is_hero_selected(slot))
    );
    press_and_release(&mut page.visual, "space")?;
    page.cx.refresh()?;
    page.cx.read(|app| {
        let dashboard = page.dashboard.read(app);
        assert!(dashboard.is_playing());
        assert!(dashboard.is_hero_selected(slot));
    });
    press_and_release(&mut page.visual, "space")?;
    page.cx.refresh()?;
    assert!(!page.cx.read(|app| page.dashboard.read(app).is_playing()));
    Ok(())
}

#[test]
fn dismissing_a_searchable_picker_by_clicking_the_transport_restores_replay_keys() -> TestResult {
    let Some(mut page) = workspace_page(size(px(2200.), px(2000.)))? else {
        return Ok(());
    };
    click(&mut page.visual, "trend-picker")?;
    page.cx.refresh()?;
    bounds(&mut page.visual, "picker-menu")?;
    page.visual.simulate_input("hero");
    page.cx.refresh()?;
    click(&mut page.visual, "replay-rewind")?;
    page.cx.refresh()?;
    assert!(page.visual.debug_bounds("picker-menu").is_none());
    let time = page.prepared.time;
    let skip = i64::from(time.ticks_for_seconds(SKIP_SECONDS));
    let first_skip = time.step(time.victory, -skip);
    assert_eq!(page.displayed(), first_skip);
    page.visual.simulate_keystrokes("left");
    page.cx.refresh()?;
    assert_eq!(page.displayed(), time.step(first_skip, -skip));
    press_and_release(&mut page.visual, "space")?;
    page.cx.refresh()?;
    assert!(page.cx.read(|app| page.dashboard.read(app).is_playing()));
    Ok(())
}

#[test]
fn a_closed_picker_ignores_secondary_confirm_after_escape() -> TestResult {
    let Some(mut page) = workspace_page(size(px(2200.), px(2000.)))? else {
        return Ok(());
    };
    click(&mut page.visual, "trend-picker")?;
    page.cx.refresh()?;
    bounds(&mut page.visual, "picker-menu")?;
    page.visual.simulate_keystrokes("escape");
    page.cx.refresh()?;
    assert!(page.visual.debug_bounds("picker-menu").is_none());
    let mac = page.cx.read(|app| app.platform_info().is_mac());
    press_and_release(
        &mut page.visual,
        if mac { "cmd-enter" } else { "ctrl-enter" },
    )?;
    page.cx.refresh()?;
    assert!(page.visual.debug_bounds("picker-menu").is_none());
    page.visual.simulate_keystrokes("left");
    page.cx.refresh()?;
    assert!(page.displayed() < page.prepared.time.victory);
    Ok(())
}

#[test]
fn closed_speed_menu_yields_to_playback_shortcuts() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(1920.), px(1440.)))? else {
        return Ok(());
    };
    click(&mut page.visual, "replay-speed")?;
    page.cx.refresh()?;
    page.visual.simulate_keystrokes("down enter");
    page.cx.refresh()?;
    for (keys, expected) in [
        ("up", PlaybackSpeed::Quadruple),
        ("down", PlaybackSpeed::Double),
    ] {
        page.visual.simulate_keystrokes(keys);
        page.cx.refresh()?;
        assert_eq!(
            page.cx
                .read(|app| page.dashboard.read(app).selected_playback_speed(app)),
            Some(expected)
        );
    }
    page.visual.simulate_keystrokes("space");
    page.cx.refresh()?;
    assert!(page.cx.read(|app| page.dashboard.read(app).is_playing()));
    Ok(())
}

#[test]
fn speed_arrows_update_the_picker_without_wrapping() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(1920.), px(1440.)))? else {
        return Ok(());
    };
    click(&mut page.visual, "replay-tab-Comparison")?;
    page.cx.refresh()?;
    for (keys, expected) in [
        ("up", PlaybackSpeed::Double),
        ("up", PlaybackSpeed::Quadruple),
        ("up up", PlaybackSpeed::Octuple),
        ("down down down down down", PlaybackSpeed::Half),
        ("up", PlaybackSpeed::Normal),
    ] {
        page.visual.simulate_keystrokes(keys);
        page.cx.refresh()?;
        page.cx.read(|app| {
            assert_eq!(
                page.dashboard.read(app).selected_playback_speed(app),
                Some(expected)
            );
        });
    }
    page.cx.quit();
    Ok(())
}

#[test]
fn replay_shortcuts_yield_to_file_dialogs_search_and_the_library() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(2200.), px(2000.)))? else {
        return Ok(());
    };
    let assert_unchanged = |page: &ReplayPage| {
        assert_eq!(page.displayed(), page.prepared.time.victory);
        page.cx.read(|app| {
            let dashboard = page.dashboard.read(app);
            assert!(!dashboard.is_playing());
            assert_eq!(
                dashboard.selected_playback_speed(app),
                Some(PlaybackSpeed::Normal)
            );
        });
    };
    page.view.update(&mut page.cx, ReplayView::choose_replay);
    assert!(page.cx.did_prompt_for_paths());
    page.visual.simulate_keystrokes("space left up");
    assert_unchanged(&page);
    page.cx.simulate_path_prompt_response(|_| None);
    page.cx.run_until_parked();
    page.cx.refresh()?;
    click(&mut page.visual, "trend-picker")?;
    page.cx.refresh()?;
    page.visual.simulate_input("Hero");
    page.visual.simulate_keystrokes("space left down");
    page.cx.refresh()?;
    assert_unchanged(&page);
    page.visual.simulate_keystrokes("escape");
    page.view
        .update(&mut page.cx, ReplayView::switch_between_library_and_replay);
    page.cx.refresh()?;
    page.visual.simulate_keystrokes("space left up");
    page.cx.refresh()?;
    assert_unchanged(&page);
    page.view
        .update(&mut page.cx, ReplayView::switch_between_library_and_replay);
    page.cx.refresh()?;
    page.visual.simulate_keystrokes("left");
    page.cx.refresh()?;
    assert!(page.displayed() < page.prepared.time.victory);
    Ok(())
}

#[test]
fn shortcuts_only_control_the_visible_replay_workspace() -> TestResult {
    let Some(ReplayPage {
        mut cx,
        mut visual,
        dashboard,
        prepared,
        ..
    }) = workspace_page(crate::theme::size::DEFAULT_WINDOW)?
    else {
        return Ok(());
    };
    let time = prepared.time;
    visual.simulate_keystrokes("left");
    cx.refresh()?;
    let pinned = cx.read(|app| dashboard.read(app).displayed_tick());
    assert!(pinned < time.victory);
    click(&mut visual, "sidebar-Settings")?;
    cx.refresh()?;
    visual.simulate_keystrokes("space left up");
    cx.refresh()?;
    cx.read(|app| {
        let dashboard = dashboard.read(app);
        assert!(!dashboard.is_playing());
        assert_eq!(dashboard.displayed_tick(), pinned);
        assert_eq!(
            dashboard.selected_playback_speed(app),
            Some(PlaybackSpeed::Normal)
        );
    });
    click(&mut visual, "sidebar-Replays")?;
    cx.refresh()?;
    visual.update(gpui_kit::Window::simulate_next_frame);
    cx.refresh()?;
    visual.simulate_keystrokes("right");
    cx.refresh()?;
    assert_eq!(
        cx.read(|app| dashboard.read(app).displayed_tick()),
        time.victory
    );
    click(&mut visual, "sidebar-Settings")?;
    cx.refresh()?;
    visual.simulate_keystrokes("ctrl-o");
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    cx.refresh()?;
    visual.update(gpui_kit::Window::simulate_next_frame);
    cx.refresh()?;
    visual.simulate_keystrokes("left");
    cx.refresh()?;
    assert_eq!(cx.read(|app| dashboard.read(app).displayed_tick()), pinned);
    Ok(())
}
