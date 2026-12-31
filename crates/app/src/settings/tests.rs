mod help;
mod processing;

use gpui::{AppContext as _, VisualTestContext, block_on, px, size};
use gpui_kit::base::test_support::{TextSnapshot, texts};
use soular_test_support::{TemporaryDirectory, TestResult};

use super::SettingsPage;
use crate::database::preferences;
use crate::storage::{
    self,
    tests::{flush, install_temporary},
    watched::{Directory, Discovery, State},
};
use crate::test_support::{bounds, card_content_inset, click, open_window, pixels, test_context};
use crate::theme::{
    size::{MIN_SETTINGS_CARD_WIDTH, MIN_WINDOW, WIDE_SIDEBAR_WIDTH},
    space,
};

#[test]
fn settings_use_the_page_width_and_keep_actions_in_their_cards() -> TestResult {
    let root = TemporaryDirectory::new("settings-layout")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let inset = pixels(&mut visual, space::PAGE_INSET);
    let gap = pixels(&mut visual, space::SECTION_GAP);
    let narrow = MIN_WINDOW.width - WIDE_SIDEBAR_WIDTH;
    let two_cards = (pixels(&mut visual, MIN_SETTINGS_CARD_WIDTH) + inset) * 2. + gap;
    for width in [narrow, two_cards, px(1600.)] {
        cx.simulate_window_resize(window, size(width, px(1600.)));
        cx.refresh()?;
        let history = bounds(&mut visual, "history-preferences-card")?;
        let data = bounds(&mut visual, "local-data-card")?;
        let directories = bounds(&mut visual, "watched-directories-card")?;
        assert_eq!(history.top(), inset);
        assert_eq!(history.left(), inset);
        assert_eq!(data.right(), width - inset);
        assert_eq!(directories.left(), history.left());
        assert_eq!(directories.top(), data.bottom() + gap);
        assert_eq!(directories.right(), history.right());
        if width == narrow {
            assert_eq!(history.right(), width - inset);
            assert_eq!(data.top(), history.bottom() + gap);
        } else {
            assert_eq!(data.top(), history.top());
            assert_eq!(data.left(), history.right() + gap);
            assert_eq!(data.bottom(), history.bottom());
        }
        let padding = card_content_inset(&mut visual);
        let export = bounds(&mut visual, "export-backup")?;
        assert_eq!(export.bottom(), data.bottom() - padding);
        assert_eq!(export.right(), data.right() - padding);
        for (id, card) in [("add-directory", directories), ("scan-now", directories)] {
            assert!(bounds(&mut visual, id)?.is_contained_within(&card), "{id}");
        }
    }
    cx.quit();
    Ok(())
}

#[test]
fn settings_reserve_status_space_only_for_feedback_and_errors() -> TestResult {
    let root = TemporaryDirectory::new("settings-status")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(visual.debug_bounds("storage-status").is_none());
    cx.update(|app| app.set_global(storage::Status::BackupSaved));
    cx.refresh()?;
    assert!(has_status(&mut visual, "Backup saved"));
    cx.update(|app| app.set_global(storage::Status::Recorded));
    cx.refresh()?;
    assert!(visual.debug_bounds("storage-status").is_none());
    cx.update(|app| {
        app.set_global(storage::Status::Failed(
            crate::database::DatabaseError::Busy,
        ));
    });
    cx.refresh()?;
    assert!(has_status(
        &mut visual,
        "The database is busy. A change was not saved."
    ));
    cx.quit();
    Ok(())
}

#[test]
fn history_switch_persists_and_local_data_shows_the_database_directory() -> TestResult {
    let root = TemporaryDirectory::new("settings")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for width in [px(740.), px(1400.)] {
        cx.simulate_window_resize(window, size(width, px(1100.)));
        cx.refresh()?;
        let panel = bounds(&mut visual, "history-preferences-card")?;
        let data = bounds(&mut visual, "local-data-card")?;
        let location = bounds(&mut visual, "storage-location")?;
        assert!(location.is_contained_within(&data));
        let (heading, path) = visual.update(|window, _| {
            let shown = texts(window);
            let in_card = |label: &str| {
                shown
                    .iter()
                    .find(|text| {
                        text.visible()
                            && text.text() == label
                            && data.contains(&text.bounds().center())
                    })
                    .map(TextSnapshot::bounds)
            };
            (
                in_card("Directory"),
                in_card(&root.path().to_string_lossy()),
            )
        });
        let heading = heading.ok_or("missing local directory heading")?;
        let path = path.ok_or("missing database location")?;
        assert!(location.contains(&path.center()));
        assert!(heading.bottom() <= location.top());
        assert_eq!(heading.left(), path.left());
        assert!(visual.debug_bounds("remove-directory-0").is_none());
        assert!(bounds(&mut visual, "export-backup")?.is_contained_within(&data));
        for id in ["save-matches", "automatic-backfill"] {
            assert!(bounds(&mut visual, id)?.is_contained_within(&panel), "{id}");
        }
    }
    click(&mut visual, "save-matches")?;
    flush(&mut cx)?;
    let config = cx.read(storage::configuration);
    assert!(!config.should_save_match_history);
    let read =
        cx.read(|app| storage::request(app, "test", |db, _| preferences::load(&mut db.connection)));
    assert_eq!(block_on(read)?.1, config);
    cx.quit();
    Ok(())
}

#[test]
fn undo_restores_only_the_latest_setting_change_and_persists_it() -> TestResult {
    let root = TemporaryDirectory::new("settings-undo")?;
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for expected in [false, true] {
        click(&mut visual, "save-matches")?;
        cx.refresh()?;
        assert_eq!(
            cx.read(storage::configuration).should_save_match_history,
            expected
        );
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.refresh()?;
    click(&mut visual, "toast-action")?;
    flush(&mut cx)?;
    let config = cx.read(storage::configuration);
    assert!(!config.should_save_match_history);
    let read =
        cx.read(|app| storage::request(app, "test", |db, _| preferences::load(&mut db.connection)));
    assert_eq!(block_on(read)?.1, config);
    cx.quit();
    Ok(())
}

#[test]
fn export_creates_a_readable_backup_of_the_active_preferences() -> TestResult {
    let root = TemporaryDirectory::new("settings-export")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click(&mut visual, "save-matches")?;
    flush(&mut cx)?;
    let backup = tempfile::tempdir()?;
    click(&mut visual, "export-backup")?;
    cx.simulate_new_path_selection(|_| Some(backup.path().join("soular.sqlite3")));
    cx.run_until_parked();
    flush(&mut cx)?;
    assert!(matches!(
        cx.read(storage::status),
        storage::Status::BackupSaved
    ));
    let mut db = crate::database::Database::open(backup.path())?;
    let (_, config) = preferences::load(&mut db.connection)?;
    assert!(!config.should_save_match_history);
    cx.quit();
    Ok(())
}

#[test]
fn disconnected_storage_disables_persistent_settings_and_directory_actions() -> TestResult {
    let mut cx = test_context();
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    cx.simulate_window_resize(window, size(px(960.), px(1300.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(visual.debug_bounds("storage-location").is_none());
    assert!(!has_status(&mut visual, "Directory"));
    for id in [
        "save-matches",
        "automatic-backfill",
        "process-directories",
        "find-replays",
        "export-backup",
        "add-directory",
        "scan-now",
    ] {
        click(&mut visual, id)?;
        cx.refresh()?;
        assert!(!cx.did_prompt_for_paths());
        assert!(visual.debug_bounds("toast-action").is_none(), "{id}");
    }
    Ok(())
}

#[test]
fn watched_directories_keep_long_paths_inside_the_card_and_reserve_removal_for_manual_paths()
-> TestResult {
    let root = TemporaryDirectory::new("watched-directories")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let state = State {
        discovery: Discovery::Enabled,
        directories: vec![
            Directory {
                id: "steam".into(),
                path: root.path().join("Steam library").join("replays"),
                is_automatic: true,
            },
            Directory {
                id: "custom".into(),
                path: root.path().join("very-long-directory-name/".repeat(20)),
                is_automatic: false,
            },
        ],
        ..State::default()
    };
    cx.update(|app| {
        app.set_global(state);
    });
    for width in [px(740.), px(1400.)] {
        cx.simulate_window_resize(window, size(width, px(1700.)));
        cx.refresh()?;
        let panel = bounds(&mut visual, "watched-directories-card")?;
        for id in [
            "add-directory",
            "scan-now",
            "find-replays",
            "process-directories",
        ] {
            assert!(bounds(&mut visual, id)?.is_contained_within(&panel), "{id}");
        }
        let automatic = bounds(&mut visual, "directory-path-0")?;
        let manual = bounds(&mut visual, "directory-path-1")?;
        let removal = bounds(&mut visual, "remove-directory-1")?;
        assert!(automatic.is_contained_within(&panel));
        assert!(manual.is_contained_within(&panel));
        assert!(removal.is_contained_within(&manual));
        assert_eq!(automatic.bottom(), manual.top());
        assert_eq!(automatic.size.height, manual.size.height);
        assert_eq!(
            manual.size.height,
            visual.update(|window, _| crate::table::row_height(window))
        );
        assert!(!has_status(&mut visual, "Automatic"));
        assert!(visual.debug_bounds("remove-directory-0").is_none());
        assert!(
            bounds(&mut visual, "process-directories")?.bottom()
                < bounds(&mut visual, "directory-list")?.top()
        );
    }
    click(&mut visual, "directory-sort-path")?;
    cx.refresh()?;
    bounds(&mut visual, "directory-path-0")?;
    assert!(visual.debug_bounds("remove-directory-0").is_none());
    assert!(visual.debug_bounds("remove-directory-1").is_some());
    cx.update(|app| {
        let state = app.global_mut::<State>();
        state.directories.remove(0);
        state.discovery = Discovery::Disabled;
    });
    cx.refresh()?;
    assert!(!has_status(&mut visual, "Automatic"));
    assert!(visual.debug_bounds("remove-directory-0").is_some());
    assert!(visual.debug_bounds("remove-directory-1").is_none());
    cx.quit();
    Ok(())
}

#[test]
fn discovery_without_a_directory_adds_no_row_or_notice() -> TestResult {
    let mut cx = test_context();
    cx.update(|app| app.set_global(State::default()));
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let card = bounds(&mut visual, "watched-directories-card")?;
    for discovery in [Discovery::Enabled, Discovery::Disabled] {
        cx.update(|app| app.global_mut::<State>().discovery = discovery);
        cx.refresh()?;
        assert_eq!(card, bounds(&mut visual, "watched-directories-card")?);
        assert!(visual.debug_bounds("directory-list").is_none());
        assert!(visual.debug_bounds("directory-path-0").is_none());
        assert!(!has_status(&mut visual, "Automatic"));
    }
    cx.quit();
    Ok(())
}

fn has_status(visual: &mut VisualTestContext, expected: &str) -> bool {
    visual.update(|window, _| {
        texts(window)
            .iter()
            .any(|text| text.visible() && text.text() == expected)
    })
}

#[test]
fn add_directory_uses_a_single_directory_prompt_and_can_be_canceled() -> TestResult {
    let root = TemporaryDirectory::new("directory-picker")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    cx.simulate_window_resize(window, size(px(740.), px(1500.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for _ in 0..2 {
        click(&mut visual, "add-directory")?;
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.directories);
            assert!(!options.files && !options.multiple);
            None
        });
        cx.run_until_parked();
        cx.refresh()?;
        assert!(!cx.did_prompt_for_paths());
        assert!(visual.debug_bounds("remove-directory-0").is_none());
    }
    cx.update(|app| {
        app.set_global(State {
            is_busy: true,
            ..State::default()
        });
    });
    cx.refresh()?;
    click(&mut visual, "add-directory")?;
    assert!(!cx.did_prompt_for_paths());
    cx.quit();
    Ok(())
}
