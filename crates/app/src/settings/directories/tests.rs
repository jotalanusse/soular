use std::fs;

use gpui::{AppContext as _, TestAppContext, VisualTestContext, block_on, px, size};
use soular_test_support::{TemporaryDirectory, TestResult};

use super::WatchedDirectories;
use crate::database::{
    self,
    watched::{self, Change},
};
use crate::storage::{
    self,
    tests::{flush, install_temporary},
    watched::{Directory, Discovery, State},
};
use crate::test_support::{
    assert_cursor, bounds, card_content_inset, click, open_window, pixels, test_context,
};
use crate::theme::space;

#[test]
fn idle_directory_actions_sit_below_the_list_at_the_bottom_right() -> TestResult {
    let root = TemporaryDirectory::new("directory-layout")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    cx.update(|app| {
        app.set_global(State {
            directories: vec![Directory {
                id: "custom".into(),
                path: root.path().join("games"),
                is_automatic: false,
            }],
            ..State::default()
        });
    });
    let (window, _) = open_window(&mut cx, |_, app| app.new(WatchedDirectories::new))?;
    cx.simulate_window_resize(window, size(px(550.), px(650.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let inset = card_content_inset(&mut visual);
    let gap = pixels(&mut visual, space::SECTION_GAP);
    let card = bounds(&mut visual, "watched-directories-card")?;
    let list = bounds(&mut visual, "directory-list")?;
    let add = bounds(&mut visual, "add-directory")?;
    let scan = bounds(&mut visual, "scan-now")?;
    let remove = bounds(&mut visual, "remove-directory-0")?;
    let control = pixels(&mut visual, crate::theme::size::CONTROL);
    assert!(remove.is_contained_within(&list));
    assert_eq!(remove.size, size(control, control));
    assert!(visual.debug_bounds("directory-search").is_none());
    assert!(list.bottom() + gap <= add.top());
    assert_eq!(add.right() + gap, scan.left());
    assert_eq!(add.top(), scan.top());
    assert_eq!(scan.right(), card.right() - inset);
    assert_eq!(scan.bottom(), card.bottom() - inset);
    cx.quit();
    Ok(())
}

#[test]
fn directory_edit_feedback_stays_between_the_discovery_setting_and_actions() -> TestResult {
    let root = TemporaryDirectory::new("directory-edit-feedback")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    cx.update(|app| {
        app.set_global(State {
            edit_error: Some("Could not save the directory change."),
            ..State::default()
        });
    });
    let (window, _) = open_window(&mut cx, |_, app| app.new(WatchedDirectories::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let card = bounds(&mut visual, "watched-directories-card")?;
    let error = bounds(&mut visual, "directory-edit-error")?;
    assert!(error.is_contained_within(&card));
    assert!(error.top() >= bounds(&mut visual, "find-replays")?.bottom());
    assert!(error.bottom() <= bounds(&mut visual, "directory-actions")?.top());
    cx.update(|app| app.global_mut::<State>().edit_error = None);
    cx.refresh()?;
    assert!(visual.debug_bounds("directory-edit-error").is_none());
    cx.quit();
    Ok(())
}

#[test]
fn trash_button_only_untracks_the_selected_directory_when_unlocked() -> TestResult {
    let root = TemporaryDirectory::new("directory-removal")?;
    let games = root.path().join("games");
    let steam = root.path().join("steam");
    fs::create_dir(&games)?;
    fs::create_dir(&steam)?;
    let file = games.join("fixture.dem");
    fs::write(&file, b"keep")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let retained = steam.clone();
    let directories = block_on(cx.read(|app| {
        storage::request(app, "test", move |db, profile| {
            watched::change(&mut db.connection, profile, Change::Add(games))?;
            watched::directories(&mut db.connection, profile, &[steam])
        })
    }))?;
    cx.update(|app| {
        app.set_global(State {
            directories,
            discovery: Discovery::Enabled,
            is_busy: true,
            ..State::default()
        });
    });
    let (window, _) = open_window(&mut cx, |_, app| app.new(WatchedDirectories::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert_cursor(
        &mut visual,
        &mut cx,
        "remove-directory-1",
        gpui::CursorStyle::Arrow,
    )?;
    click(&mut visual, "remove-directory-1")?;
    flush(&mut cx)?;
    assert_eq!(tracked(&cx, retained.clone())?.len(), 2);
    cx.update(|app| app.global_mut::<State>().is_busy = false);
    cx.refresh()?;
    assert_cursor(
        &mut visual,
        &mut cx,
        "remove-directory-1",
        gpui::CursorStyle::PointingHand,
    )?;
    click(&mut visual, "remove-directory-1")?;
    flush(&mut cx)?;
    let remaining = tracked(&cx, retained.clone())?;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].path, retained);
    assert_eq!(fs::read(&file)?, b"keep");
    cx.quit();
    Ok(())
}

fn tracked(cx: &TestAppContext, automatic: std::path::PathBuf) -> database::Result<Vec<Directory>> {
    block_on(cx.read(|app| {
        storage::request(app, "test", move |db, profile| {
            watched::directories(&mut db.connection, profile, &[automatic])
        })
    }))
}

#[test]
fn directory_sort_resets_pagination_and_removal_clamps_the_page() -> TestResult {
    let mut cx = test_context();
    let directories = (0..12)
        .map(|index| Directory {
            id: index.to_string(),
            path: format!("directory-{index:02}").into(),
            is_automatic: false,
        })
        .collect();
    cx.update(|app| {
        app.set_global(State {
            directories,
            ..State::default()
        });
    });
    let (window, _) = open_window(&mut cx, |_, app| app.new(WatchedDirectories::new))?;
    cx.simulate_window_resize(window, size(px(650.), px(1150.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let first = |visual: &mut VisualTestContext| -> TestResult<String> {
        let path = bounds(visual, "directory-path-0")?;
        visual.update(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .find(|text| text.visible() && path.contains(&text.bounds().center()))
                .map(|text| text.text().to_owned())
                .ok_or_else(|| "missing directory".into())
        })
    };
    bounds(&mut visual, "directory-sort-arrow-path")?;
    assert_eq!(first(&mut visual)?, "directory-00");
    click(&mut visual, "directory-next")?;
    cx.refresh()?;
    assert_eq!(first(&mut visual)?, "directory-10");
    click(&mut visual, "directory-next")?;
    click(&mut visual, "directory-sort-path")?;
    cx.refresh()?;
    assert_eq!(first(&mut visual)?, "directory-11");
    click(&mut visual, "directory-prev")?;
    click(&mut visual, "directory-next")?;
    cx.refresh()?;
    assert_eq!(first(&mut visual)?, "directory-01");
    cx.update(|app| {
        app.global_mut::<State>().directories.drain(..2);
    });
    cx.refresh()?;
    assert_eq!(first(&mut visual)?, "directory-11");
    click(&mut visual, "directory-prev")?;
    click(&mut visual, "directory-next")?;
    cx.refresh()?;
    assert_eq!(first(&mut visual)?, "directory-11");
    cx.quit();
    Ok(())
}
