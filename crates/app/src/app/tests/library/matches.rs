use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use gpui::{AppContext as _, TestAppContext, VisualTestContext, block_on, px};
use gpui_kit::test::TestWindowExt as _;
use soular_test_support::TestResult;

use super::{
    bounds, check_label, click_control, flush, follow, install_temporary, labels, open_workspace,
    test_context,
};
use crate::database::{
    self, DatabaseError, history, replays,
    watched::{
        self,
        files::{self, Import},
    },
};
use crate::library::model::ReplayFile;
use crate::{storage, theme};

fn seed(cx: &mut TestAppContext, root: &Path, names: &[&str]) -> TestResult {
    install_temporary(cx, root)?;
    let mut files = Vec::new();
    for name in names {
        let path = root.join(name);
        fs::write(&path, b"replay")?;
        files.push(
            ReplayFile::read(path.canonicalize()?)
                .ok_or("missing fixture")?
                .hashed(&AtomicBool::new(false))?
                .ok_or("missing digest")?,
        );
    }
    block_on(cx.read(|cx| {
        storage::request(cx, "test", move |db, profile| {
            let connection = &mut db.connection;
            let id = history::record(
                connection,
                profile,
                &history::tests::game(),
                &database::new_id(),
                100,
            )?;
            let id = id.ok_or(DatabaseError::InvalidData)?;
            if let Some((opened, copies)) = files.split_first() {
                files::save_opened(connection, profile, &id, opened, 100)?;
                for copy in copies {
                    let directory = copy.path.parent().ok_or(DatabaseError::InvalidData)?;
                    let watched =
                        watched::directories(connection, profile, &[directory.to_owned()])?
                            .pop()
                            .ok_or(DatabaseError::InvalidData)?;
                    assert!(files::finish(
                        connection,
                        profile,
                        &watched.id,
                        copy,
                        Import::Linked(&id)
                    )?);
                }
            }
            Ok(())
        })
    }))?;
    Ok(())
}

fn open_matches(cx: &mut TestAppContext) -> TestResult<VisualTestContext> {
    let (window, _) = open_workspace(cx)?;
    cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, cx);
    follow("sidebar-Matches", &mut visual, cx)?;
    bounds(&mut visual, "saved-match-0")?;
    Ok(visual)
}

fn check_no_actions(visual: &mut VisualTestContext) -> TestResult {
    bounds(visual, "saved-match-0")?;
    assert!(visual.debug_bounds("play-replay-0").is_none());
    assert!(visual.debug_bounds("replay-options-0").is_none());
    Ok(())
}

#[test]
fn matches_fit_one_line_and_copy_the_id_without_opening_the_scoreboard() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &["sample.dem"])?;
    super::set_library_time(&cx, history::tests::match_start(3));
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Matches", &mut visual, &mut cx)?;
    for dimensions in [theme::size::MIN_WINDOW, theme::size::DEFAULT_WINDOW] {
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
        super::settle_resize(&mut cx)?;
        let row = bounds(&mut visual, "saved-match-0")?;
        assert!(row.left() >= theme::size::WIDE_SIDEBAR_WIDTH);
        assert!(row.right() <= dimensions.width);
        assert_eq!(
            labels(&mut visual, "saved-match-0")?,
            [
                "123",
                "3 hours ago",
                "Midtown",
                "6819",
                "1:00",
                "Amber Hand",
                "6 B"
            ]
        );
        let play = bounds(&mut visual, "play-replay-0")?;
        let options = bounds(&mut visual, "replay-options-0")?;
        let actions = bounds(&mut visual, "match-actions-0")?;
        assert_eq!(play.size, options.size);
        assert_eq!(
            play.size.width,
            super::pixels(&mut visual, theme::size::CONTROL)
        );
        assert_eq!(play.left(), actions.left());
        assert_eq!(options.right(), actions.right());
        check_match_alignment(&mut visual)?;
        for id in ["play-replay-0", "replay-options-0"] {
            crate::test_support::assert_cursor(
                &mut visual,
                &mut cx,
                id,
                gpui::CursorStyle::PointingHand,
            )?;
        }
        assert!(visual.debug_bounds("matches-sort-actions").is_none());
        let mut previous = row.left();
        for id in [
            "match-id-123",
            "match-winner-0-0",
            "play-replay-0",
            "replay-options-0",
        ] {
            let control = bounds(&mut visual, id)?;
            assert!(control.is_contained_within(&row));
            assert!(previous < control.left());
            assert!(control.top() <= row.center().y && row.center().y <= control.bottom());
            previous = control.right();
        }
        follow("match-id-123", &mut visual, &mut cx)?;
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("123"));
        assert_eq!(bounds(&mut visual, "saved-match-0")?, row);
        assert!(visual.debug_bounds("match-summary").is_none());
        bounds(&mut visual, "toast-success")?;
    }
    cx.quit();
    Ok(())
}

fn check_match_alignment(visual: &mut VisualTestContext) -> TestResult {
    for (heading, value) in [
        ("matches-sort-match", "123"),
        ("matches-sort-played", "3 hours ago"),
        ("matches-sort-map", "Midtown"),
        ("matches-sort-version", "6819"),
        ("matches-sort-duration", "1:00"),
        ("matches-sort-size", "6 B"),
    ] {
        let cell = bounds(visual, heading)?;
        let start = super::text_bounds(visual, "saved-match-0", value)?.left();
        assert!(
            (start - cell.left()).abs() <= px(1.),
            "{value} {start:?} {cell:?}"
        );
    }
    let duration = bounds(visual, "matches-sort-duration")?;
    let winner = bounds(visual, "matches-sort-winner")?;
    let marker = bounds(visual, "match-winner-0-0")?;
    let size = bounds(visual, "matches-sort-size")?;
    let actions = bounds(visual, "match-actions-0")?;
    let gap = super::pixels(visual, theme::space::WIDE_GAP);
    assert_eq!(winner.left(), marker.left());
    assert!(duration.right() + gap <= winner.left());
    assert!(size.right() + gap <= actions.left());
    Ok(())
}

#[test]
fn match_pages_fill_the_viewport_and_keep_the_first_match_when_returning_after_a_resize()
-> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    block_on(cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            db.connection.immediate_transaction(|connection| {
                let mut game = history::tests::game();
                for number in 1..=40_u32 {
                    game.match_id = Some(soular_analysis::MatchId(u64::from(number)));
                    game.started_at = Some(history::tests::match_start(i64::from(number)));
                    history::record(connection, profile, &game, &database::new_id(), 100)?;
                }
                Ok(())
            })
        })
    }))?;
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Matches", &mut visual, &mut cx)?;
    follow("matches-sort-match", &mut visual, &mut cx)?;
    check_label(&mut visual, "saved-match-0", "1")?;
    let short = match_capacity(&mut visual)?;
    follow("library-next", &mut visual, &mut cx)?;
    let anchor = labels(&mut visual, "saved-match-0")?
        .into_iter()
        .next()
        .ok_or("missing match ID")?;
    follow("saved-match-0", &mut visual, &mut cx)?;
    bounds(&mut visual, "match-summary")?;
    cx.simulate_window_resize(window, theme::size::DEFAULT_WINDOW);
    cx.refresh()?;
    super::breadcrumb("Matches", &mut visual, &mut cx)?;
    bounds(&mut visual, "matches-sort-arrow-match")?;
    let tall = match_capacity(&mut visual)?;
    assert!(short < tall);
    check_label(
        &mut visual,
        super::selector(format!("saved-match-{short}")),
        &anchor,
    )?;
    cx.quit();
    Ok(())
}

fn match_capacity(visual: &mut VisualTestContext) -> TestResult<usize> {
    let viewport = bounds(visual, "library")?;
    let table = bounds(visual, "match-table")?;
    let pager = bounds(visual, "library-pagination")?;
    let first = bounds(visual, "saved-match-0")?;
    let inset = super::pixels(visual, theme::space::PAGE_INSET);
    let search = bounds(visual, "match-search")?;
    assert_eq!(search.top(), viewport.top() + inset);
    assert_eq!(search.right(), table.right());
    assert_eq!(
        table.top(),
        search.bottom() + super::pixels(visual, theme::space::SECTION_GAP)
    );
    assert_eq!(pager.bottom(), viewport.bottom() - inset);
    assert!(table.bottom() < pager.top());
    let end = table.bottom() - crate::test_support::card_content_inset(visual);
    let capacity = usize::from(end - first.top()) / usize::from(first.size.height);
    assert!(capacity > 0);
    let last = bounds(
        visual,
        super::selector(format!("saved-match-{}", capacity - 1)),
    )?;
    assert!(last.bottom() <= end);
    assert!(
        visual
            .debug_bounds(super::selector(format!("saved-match-{capacity}")))
            .is_none()
    );
    Ok(capacity)
}

#[test]
fn size_sort_ranks_available_copies_across_pages_and_keeps_missing_files_last() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &["gone.dem", "kept.dem"])?;
    fs::remove_file(root.path().join("gone.dem"))?;
    let path = root.path().join("short.dem");
    fs::write(&path, b"abc")?;
    let file = ReplayFile::read(path.canonicalize()?)
        .ok_or("missing fixture")?
        .hashed(&AtomicBool::new(false))?
        .ok_or("missing digest")?;
    block_on(cx.read(|app| {
        storage::request(app, "test", move |db, profile| {
            let mut game = history::tests::game();
            for number in 1..=18_u32 {
                game.match_id = Some(soular_analysis::MatchId(u64::from(number)));
                game.started_at = Some(history::tests::match_start(i64::from(number)));
                let id =
                    history::record(&mut db.connection, profile, &game, &database::new_id(), 100)?;
                if number == 1 {
                    let id = id.ok_or(DatabaseError::InvalidData)?;
                    files::save_opened(&mut db.connection, profile, &id, &file, 100)?;
                }
            }
            Ok(())
        })
    }))?;
    let mut visual = open_matches(&mut cx)?;
    assert!(visual.debug_bounds("match-id-123").is_none());
    for (first, second) in [("6 B", "3 B"), ("3 B", "6 B")] {
        follow("matches-sort-size", &mut visual, &mut cx)?;
        check_label(&mut visual, "saved-match-0", first)?;
        check_label(&mut visual, "saved-match-1", second)?;
        assert!(visual.debug_bounds("play-replay-2").is_none());
    }
    cx.quit();
    Ok(())
}

#[test]
fn clearing_a_search_in_an_empty_library_restores_setup_guidance() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for (sidebar, field, table, empty) in [
        (
            "sidebar-Matches",
            "match-search",
            "match-table",
            "No matches found",
        ),
        (
            "sidebar-Players",
            "player-search",
            "player-table",
            "No players found",
        ),
    ] {
        follow(sidebar, &mut visual, &mut cx)?;
        let initial = labels(&mut visual, table)?;
        assert!(initial.iter().any(|label| label.contains("Settings")));
        click_control(field, &mut visual, &mut cx)?;
        super::replace_search("missing result", &mut visual, &mut cx)?;
        crate::test_support::assert_empty_search(&mut visual, table, empty)?;
        visual.simulate_keystrokes("home shift-end backspace");
        super::settle_resize(&mut cx)?;
        assert!(visual.debug_bounds("empty-search-message").is_none());
        assert_eq!(labels(&mut visual, table)?, initial);
    }
    cx.quit();
    Ok(())
}

#[test]
fn matches_and_players_keep_the_same_search_card_and_row_bounds() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &[])?;
    let mut visual = open_matches(&mut cx)?;
    let search = bounds(&mut visual, "match-search")?;
    bounds(&mut visual, "matches-sort-arrow-played")?;
    let table = bounds(&mut visual, "match-table")?;
    let first = bounds(&mut visual, "saved-match-0")?;
    click_control("match-search", &mut visual, &mut cx)?;
    super::replace_search("missing result", &mut visual, &mut cx)?;
    assert_eq!(search, bounds(&mut visual, "match-search")?);
    assert_eq!(table, bounds(&mut visual, "match-table")?);
    crate::test_support::assert_empty_search(&mut visual, "match-table", "No matches found")?;
    follow("sidebar-Players", &mut visual, &mut cx)?;
    assert_eq!(search, bounds(&mut visual, "player-search")?);
    assert_eq!(table, bounds(&mut visual, "player-table")?);
    assert_eq!(first, bounds(&mut visual, "library-player-0")?);
    click_control("player-search", &mut visual, &mut cx)?;
    super::replace_search("missing result", &mut visual, &mut cx)?;
    assert_eq!(search, bounds(&mut visual, "player-search")?);
    assert_eq!(table, bounds(&mut visual, "player-table")?);
    crate::test_support::assert_empty_search(&mut visual, "player-table", "No players found")?;
    cx.quit();
    Ok(())
}

#[test]
fn match_search_survives_sort_and_navigation_without_changing_player_search() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &[])?;
    block_on(cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            let mut other = history::tests::game();
            other.match_id = Some(soular_analysis::MatchId(456));
            other.players[0].hero_id = None;
            history::record(
                &mut db.connection,
                profile,
                &other,
                &database::new_id(),
                200,
            )?;
            Ok(())
        })
    }))?;
    let mut visual = open_matches(&mut cx)?;
    bounds(&mut visual, "match-id-456")?;
    click_control("match-search", &mut visual, &mut cx)?;
    let unfiltered = bounds(&mut visual, "match-table")?;
    super::replace_search("Player 0", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("saved-match-0").is_none());
    assert_eq!(bounds(&mut visual, "match-table")?, unfiltered);
    super::replace_search("infern", &mut visual, &mut cx)?;
    bounds(&mut visual, "match-id-123")?;
    follow("matches-sort-size", &mut visual, &mut cx)?;
    bounds(&mut visual, "matches-sort-arrow-size")?;
    follow("sidebar-Players", &mut visual, &mut cx)?;
    bounds(&mut visual, "player-search")?;
    bounds(&mut visual, "library-player-0")?;
    super::travel(&mut visual, &mut cx, gpui::NavigationDirection::Back)?;
    bounds(&mut visual, "match-id-123")?;
    assert!(visual.debug_bounds("match-id-456").is_none());
    bounds(&mut visual, "matches-sort-arrow-size")?;
    super::travel(&mut visual, &mut cx, gpui::NavigationDirection::Forward)?;
    bounds(&mut visual, "library-player-0")?;
    cx.quit();
    Ok(())
}

#[test]
fn a_visible_match_refreshes_its_age_at_one_minute_without_input() -> TestResult {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &[])?;
    super::set_library_time(&cx, history::tests::match_start(0) + 59_000);
    let (window, workspace) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Matches", &mut visual, &mut cx)?;
    check_label(&mut visual, "saved-match-0", "just now")?;
    let notified = Rc::new(Cell::new(false));
    let _observer = cx.update(|app| {
        let view = workspace.read(app).library.clone();
        let notified = Rc::clone(&notified);
        app.observe(&view, move |_, _| notified.set(true))
    });
    cx.executor().advance_clock(Duration::from_millis(999));
    cx.run_until_parked();
    assert!(!notified.get());
    check_label(&mut visual, "saved-match-0", "just now")?;
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(notified.get());
    cx.refresh()?;
    check_label(&mut visual, "saved-match-0", "1 minute ago")?;
    cx.quit();
    Ok(())
}

#[test]
fn row_and_header_reveal_the_opened_copy_ahead_of_a_newer_discovery() -> TestResult {
    use crate::library::{Library, ReplayRequest};
    use crate::storage::replays::ReplayAction;
    use std::cell::RefCell;
    use std::rc::Rc;
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(
        &mut cx,
        root.path(),
        &["saved game.dem.zst", "newer copy.dem"],
    )?;
    let path = root.path().join("saved game.dem.zst").canonicalize()?;
    let (window, library) = crate::test_support::open_window(&mut cx, |window, app| {
        app.new(|cx| Library::new(window, cx))
    })?;
    cx.simulate_window_resize(window, theme::size::DEFAULT_WINDOW);
    cx.refresh()?;
    let requests = Rc::new(RefCell::new(Vec::new()));
    let observed = requests.clone();
    let _listener = cx.update(|app| {
        app.subscribe(&library, move |_, request: &ReplayRequest, _| {
            observed
                .borrow_mut()
                .push((request.action, request.file.path.clone()));
        })
    });
    let mut visual = VisualTestContext::from_window(window, &cx);
    visual.update(|window, app| {
        library.update(app, |library, cx| {
            library.open(crate::app::Page::Matches, window, cx);
        });
    });
    flush(&mut cx)?;
    cx.refresh()?;
    bounds(&mut visual, "saved-match-0")?;
    bounds(&mut visual, "play-replay-0")?;
    assert!(visual.debug_bounds("saved-match-1").is_none());
    for in_details in [false, true] {
        if in_details {
            follow("saved-match-0", &mut visual, &mut cx)?;
        }
        click_control("replay-options-0", &mut visual, &mut cx)?;
        assert_eq!(visual.debug_bounds("match-summary").is_some(), in_details);
        let item = check_replay_menu(&mut visual, &mut cx)?;
        let edge = if in_details {
            item.left() + theme::border::HAIRLINE
        } else {
            item.right() - theme::border::HAIRLINE
        };
        visual.simulate_click(
            gpui::point(edge, item.center().y),
            gpui::Modifiers::default(),
        );
        cx.run_until_parked();
        flush(&mut cx)?;
        cx.refresh()?;
        assert_eq!(*requests.borrow(), [(ReplayAction::Reveal, path.clone())]);
        requests.borrow_mut().clear();
        assert!(visual.update(|window, _| window.try_find("popup-menu").is_none()));
        assert_eq!(visual.debug_bounds("match-summary").is_some(), in_details);
        assert_eq!(fs::read(&path)?, b"replay");
    }
    cx.quit();
    Ok(())
}

fn check_replay_menu(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) -> TestResult<gpui::Bounds<gpui::Pixels>> {
    use crate::test_support::{assert_cursor, pixels};
    use gpui_kit::component::ActiveTheme as _;

    let item = visual.update(|window, _| {
        let menu = window.within("popup-menu");
        let item = menu.find(0usize);
        assert!(item.visible());
        assert!(menu.try_find(1usize).is_none());
        item.bounds()
    });
    let action = bounds(visual, "dropdown-action")?;
    let icon = bounds(visual, "dropdown-action-icon")?;
    let tolerance = theme::border::HAIRLINE;
    let height = pixels(visual, theme::size::PICKER_ROW_HEIGHT);
    let inset = pixels(visual, theme::space::SECTION_GAP);
    assert!((action.left() - item.left()).abs() <= tolerance);
    assert!((action.right() - item.right()).abs() <= tolerance);
    assert!((item.size.height - height).abs() <= tolerance);
    assert_eq!(
        icon.size,
        gpui::size(theme::size::INLINE_ICON, theme::size::INLINE_ICON)
    );
    assert!((icon.left() - item.left() - inset).abs() <= tolerance);
    assert!((icon.center().y - item.center().y).abs() <= tolerance);
    let label = visual
        .update(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .find(|text| text.visible() && text.text() == "Open replay location")
        })
        .ok_or("missing replay location label")?;
    assert!((label.bounds().left() - icon.right() - inset).abs() <= tolerance);
    assert!(label.bounds().right() <= item.right() - inset + tolerance);
    assert_cursor(
        visual,
        cx,
        "dropdown-action",
        gpui::CursorStyle::PointingHand,
    )?;
    visual.update(|window, app| {
        let painted = window.pixel_snap_bounds(item).scale(window.scale_factor());
        assert!(window.painted_quads().iter().any(|quad| {
            quad.bounds == painted && quad.background.as_solid() == Some(app.theme().accent)
        }));
    });
    Ok(item)
}

#[test]
fn a_recording_removed_after_loading_cannot_be_revealed() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &["sample.dem"])?;
    let mut visual = open_matches(&mut cx)?;
    click_control("replay-options-0", &mut visual, &mut cx)?;
    fs::remove_file(root.path().join("sample.dem"))?;
    visual.update(|window, app| window.within("popup-menu").click(0usize, app));
    cx.run_until_parked();
    flush(&mut cx)?;
    cx.refresh()?;
    check_no_actions(&mut visual)?;
    bounds(&mut visual, "replay-file-notice")?;
    assert!(visual.debug_bounds("match-summary").is_none());
    cx.quit();
    Ok(())
}

#[test]
fn returning_from_the_file_manager_refreshes_play_and_reveal_after_a_move() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &["available.dem"])?;
    let mut visual = open_matches(&mut cx)?;
    let original = root.path().join("available.dem");
    let moved = root.path().join("relocated.dem");
    visual.update(|window, _| window.activate_window());
    let mut move_file = |visual: &mut VisualTestContext, from: &Path, to: &Path| -> TestResult {
        visual.deactivate_window();
        fs::rename(from, to)?;
        visual.update(|window, _| window.activate_window());
        flush(&mut cx)?;
        cx.refresh()?;
        Ok(())
    };
    bounds(&mut visual, "play-replay-0")?;
    move_file(&mut visual, &original, &moved)?;
    check_no_actions(&mut visual)?;
    move_file(&mut visual, &moved, &original)?;
    bounds(&mut visual, "play-replay-0")?;
    bounds(&mut visual, "replay-options-0")?;
    cx.quit();
    Ok(())
}

#[test]
fn missing_and_changed_files_leave_the_match_available_without_file_actions() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &["missing.dem", "changed.dem"])?;
    fs::remove_file(root.path().join("missing.dem"))?;
    fs::write(root.path().join("changed.dem"), b"replacement")?;
    let mut visual = open_matches(&mut cx)?;
    check_no_actions(&mut visual)?;
    follow("saved-match-0", &mut visual, &mut cx)?;
    bounds(&mut visual, "match-summary")?;
    assert!(visual.debug_bounds("play-replay-0").is_none());
    bounds(&mut visual, "scoreboard-card")?;
    bounds(&mut visual, "trend-chart")?;
    bounds(&mut visual, "difference-chart")?;
    cx.quit();
    Ok(())
}

#[test]
fn playback_rejects_replacement_bytes_with_the_same_size_and_timestamp() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &["changing.dem"])?;
    let mut visual = open_matches(&mut cx)?;
    let path = root.path().join("changing.dem");
    let modified = fs::metadata(&path)?.modified()?;
    fs::write(&path, b"edited")?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    let table = bounds(&mut visual, "match-table")?;
    follow("play-replay-0", &mut visual, &mut cx)?;
    flush(&mut cx)?;
    cx.refresh()?;
    check_no_actions(&mut visual)?;
    assert_eq!(table, bounds(&mut visual, "match-table")?);
    assert!(bounds(&mut visual, "replay-file-notice")?.bottom() <= table.top());
    cx.quit();
    Ok(())
}

#[test]
fn play_opens_the_viewer_only_for_a_still_linked_file() -> TestResult {
    use diesel::RunQueryDsl as _;
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    seed(&mut cx, root.path(), &["one.dem", "two.dem"])?;
    let (window, workspace) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Matches", &mut visual, &mut cx)?;
    follow("saved-match-0", &mut visual, &mut cx)?;
    let heading = bounds(&mut visual, "match-summary-heading")?;
    let play = bounds(&mut visual, "play-replay-0")?;
    assert!(heading.contains(&play.origin));
    assert!(play.right() <= heading.right() && play.bottom() <= heading.bottom());
    assert!(bounds(&mut visual, "summary-id")?.right() < play.left());
    block_on(cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            let connection = &mut db.connection;
            let matches = history::matches(connection, profile, None, 0)?;
            let files = replays::for_matches(connection, profile, &matches.rows)?;
            diesel::sql_query("UPDATE replays SET deleted_at = 1 WHERE id = ?")
                .bind::<diesel::sql_types::Text, _>(&files[0].id)
                .execute(connection)?;
            Ok(())
        })
    }))?;
    let chart = bounds(&mut visual, "trend-chart")?;
    follow("play-replay-0", &mut visual, &mut cx)?;
    assert!(cx.read(|app| workspace.read(app).page == crate::app::Page::Matches));
    bounds(&mut visual, "replay-file-notice")?;
    assert_eq!(chart, bounds(&mut visual, "trend-chart")?);
    super::breadcrumb("Matches", &mut visual, &mut cx)?;
    bounds(&mut visual, "saved-match-0")?;
    follow("play-replay-0", &mut visual, &mut cx)?;
    flush(&mut cx)?;
    assert!(cx.read(|app| workspace.read(app).page == crate::app::Page::Replays));
    super::travel(&mut visual, &mut cx, gpui::NavigationDirection::Back)?;
    bounds(&mut visual, "saved-match-0")?;
    assert!(visual.debug_bounds("match-summary").is_none());
    cx.quit();
    Ok(())
}
