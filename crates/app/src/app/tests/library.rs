mod directory;
mod matches;
mod profile;
mod saved;

use std::sync::Arc;
use std::time::Duration;

use gpui::{Modifiers, Pixels, TestAppContext, VisualTestContext, block_on, px, size};
use gpui_kit::base::test_support::texts;
use soular_analysis::{HeroId, MatchId, MatchTeam};
use soular_ids::SteamId;
use soular_test_support::TestResult;

use super::{click_control, open_workspace};
use crate::database::{self, DatabaseError, history, linked_player};
use crate::storage::{
    self,
    tests::{flush, install_temporary},
};
use crate::test_support::{bounds, pixels, selector, test_context};
use crate::theme::{self, space};

const FREQUENT_PLAYER: SteamId = SteamId((1 << 56) + 1_234_567_890);

#[test]
fn a_saved_match_can_be_inspected_and_linked_without_its_replay_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    set_library_time(&cx, history::tests::match_start(3));
    let fixture = history::tests::game();
    cx.update(|app| {
        storage::ReplayOpening::begin(app).accept(app, None, Some(Arc::new(fixture)));
    });
    flush(&mut cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for dimensions in [theme::size::MIN_WINDOW, size(px(1280.), px(860.))] {
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
        follow("sidebar-Matches", &mut visual, &mut cx)?;
        let row = bounds(&mut visual, "saved-match-0")?;
        assert!(row.left() >= theme::size::WIDE_SIDEBAR_WIDTH);
        assert!(row.right() <= dimensions.width);
        check_label(&mut visual, "saved-match-0", "3 hours ago")?;
        follow("saved-match-0", &mut visual, &mut cx)?;
        let icon = bounds(&mut visual, "score-account-icon-0")?;
        assert_eq!(icon.size.width, theme::size::PORTRAIT);
        let score = bounds(&mut visual, "score-player-0")?;
        assert!(icon.left() >= score.left() && icon.right() <= score.right());
        let summary = bounds(&mut visual, "match-summary")?;
        let back = bounds(&mut visual, "library-breadcrumbs")?;
        assert!(summary.right() <= dimensions.width);
        assert_eq!(back.left(), summary.left());
        assert!(back.bottom() < summary.top());
        check_label(&mut visual, "match-summary", "Match 123")?;
        follow("summary-id", &mut visual, &mut cx)?;
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("123"));
        check_label(&mut visual, "match-summary", "Played")?;
        check_label(&mut visual, "match-summary", "3 hours ago")?;
        assert!(visual.debug_bounds("play-replay-0").is_none());
        let heading = bounds(&mut visual, "match-summary-heading")?;
        assert!(bounds(&mut visual, "summary-id")?.is_contained_within(&heading));
        bounds(&mut visual, "match-winner-summary-0")?;
        bounds(&mut visual, "saved-time-60000")?;
        breadcrumb("Matches", &mut visual, &mut cx)?;
        for obsolete in ["library-tabs", "library-recents", "library-replays"] {
            assert!(visual.debug_bounds(obsolete).is_none());
        }
        assert!(visual.debug_bounds("saved-match-0").is_some());
        follow("sidebar-Players", &mut visual, &mut cx)?;
        assert!(visual.debug_bounds("library-player-2").is_some());
        assert!(visual.debug_bounds("library-player-3").is_none());
        follow("library-player-0", &mut visual, &mut cx)?;
        assert!(bounds(&mut visual, "player-summary")?.right() <= dimensions.width);
    }
    let profile = labels(&mut visual, "library-breadcrumbs")?
        .pop()
        .ok_or("missing player name")?;
    assert!(["Player 0", "Player 1", "Player 2"].contains(&profile.as_str()));
    click_control("link-player", &mut visual, &mut cx)?;
    flush(&mut cx)?;
    let link = cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            linked_player(&mut db.connection, profile)
        })
    });
    assert!(block_on(link)?.is_some());
    flush(&mut cx)?;
    cx.refresh()?;
    follow("player-games", &mut visual, &mut cx)?;
    follow("saved-match-0", &mut visual, &mut cx)?;
    for label in ["Matches", profile.as_str(), "Players"] {
        breadcrumb(label, &mut visual, &mut cx)?;
    }
    assert!(visual.debug_bounds("my-player").is_none());
    check_label(&mut visual, "library-player-0", &profile)?;
    assert!(
        !labels(&mut visual, "library-player-0")?
            .iter()
            .any(|label| label == "You")
    );
    follow("library-player-0", &mut visual, &mut cx)?;
    check_label(&mut visual, "player-summary", &profile)?;
    assert!(
        !labels(&mut visual, "profile-identity")?
            .iter()
            .any(|label| label == "You")
    );
    cx.quit();
    Ok(())
}

#[test]
fn a_previous_page_control_cannot_cancel_the_new_player_search() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    save_players(&cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    cx.simulate_window_resize(window, size(px(1440.), px(980.)));
    cx.refresh()?;
    follow("sidebar-Players", &mut visual, &mut cx)?;
    click_control("player-search", &mut visual, &mut cx)?;
    visual.simulate_input("former");
    click_control("library-next", &mut visual, &mut cx)?;
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    flush(&mut cx)?;
    cx.refresh()?;
    check_label(&mut visual, "library-page-count", "1 / 1")?;
    assert!(visual.debug_bounds("library-player-1").is_some());
    assert!(visual.debug_bounds("library-player-2").is_none());
    cx.quit();
    Ok(())
}

#[test]
fn the_player_table_keeps_its_sort_page_and_alias_search_across_profile_visits() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    install_temporary(&mut cx, root.path())?;
    let [frequent, leader] = save_players(&cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
    cx.refresh()?;
    follow("sidebar-Players", &mut visual, &mut cx)?;
    check_first_player(&mut visual, frequent)?;
    check_columns(&mut visual, theme::size::WIDE_SIDEBAR_WIDTH)?;
    click_control("sidebar-toggle", &mut visual, &mut cx)?;
    check_columns(&mut visual, theme::size::COLLAPSED_SIDEBAR_WIDTH)?;
    cx.simulate_window_resize(window, size(px(1440.), px(980.)));
    cx.refresh()?;
    settle_resize(&mut cx)?;
    check_columns(&mut visual, theme::size::COLLAPSED_SIDEBAR_WIDTH)?;

    follow("library-next", &mut visual, &mut cx)?;
    check_label(&mut visual, "library-page-count", "2 / 2")?;
    let (resume, pending) = std::sync::mpsc::channel();
    let gate = cx.read(|app| {
        storage::request(app, "test", move |_, _| {
            pending.recv().map_err(|_| DatabaseError::Disconnected)
        })
    });
    let previous_row = bounds(&mut visual, "library-player-0")?;
    let kills = bounds(&mut visual, "player-sort-kills")?;
    let arrow = bounds(&mut visual, "player-sort-arrow-matches")?;
    visual.simulate_mouse_move(kills.center(), None, Modifiers::default());
    cx.refresh()?;
    assert_eq!(bounds(&mut visual, "player-sort-kills")?, kills);
    assert_eq!(bounds(&mut visual, "player-sort-arrow-matches")?, arrow);
    assert!(visual.debug_bounds("player-sort-arrow-kills").is_none());
    click_control("player-sort-kills", &mut visual, &mut cx)?;
    assert_eq!(bounds(&mut visual, "library-player-0")?, previous_row);
    assert!(visual.debug_bounds("library-player-1").is_none());
    check_label(&mut visual, "library-page-count", "2 / 2")?;
    resume.send(())?;
    block_on(gate)?;
    flush(&mut cx)?;
    cx.refresh()?;
    check_label(&mut visual, "library-page-count", "1 / 2")?;
    check_first_player(&mut visual, leader)?;
    assert!(bounds(&mut visual, "player-sort-arrow-kills")?.is_contained_within(&kills));
    assert!(visual.debug_bounds("player-sort-arrow-matches").is_none());
    follow("library-next", &mut visual, &mut cx)?;
    check_first_player(&mut visual, frequent)?;
    follow("library-player-0", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("player-summary").is_some());
    breadcrumb("Players", &mut visual, &mut cx)?;
    check_label(&mut visual, "library-page-count", "2 / 2")?;
    check_first_player(&mut visual, frequent)?;

    click_control("player-search", &mut visual, &mut cx)?;
    visual.simulate_input("former");
    cx.update(|app| app.set_global(storage::Status::Recorded));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    flush(&mut cx)?;
    cx.refresh()?;
    check_label(&mut visual, "library-page-count", "1 / 1")?;
    assert!(visual.debug_bounds("library-player-1").is_some());
    assert!(visual.debug_bounds("library-player-2").is_none());
    check_first_player(&mut visual, leader)?;
    follow("library-player-0", &mut visual, &mut cx)?;
    breadcrumb("Players", &mut visual, &mut cx)?;
    check_first_player(&mut visual, leader)?;
    assert!(visual.debug_bounds("library-player-2").is_none());
    follow("player-sort-kills", &mut visual, &mut cx)?;
    check_first_player(&mut visual, frequent)?;
    click_control("player-search", &mut visual, &mut cx)?;
    for query in [
        "long player".to_owned(),
        "former alias".to_owned(),
        FREQUENT_PLAYER.to_string(),
        FREQUENT_PLAYER.account_id().to_string(),
    ] {
        replace_search(&query, &mut visual, &mut cx)?;
        check_first_player(&mut visual, frequent)?;
        assert!(visual.debug_bounds("library-player-1").is_none());
    }
    replace_search("zzzz", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("library-player-0").is_none());
    crate::test_support::assert_empty_search(&mut visual, "player-table", "No players found")?;
    assert!(visual.debug_bounds("player-search").is_some());
    cx.quit();
    Ok(())
}

fn save_players(cx: &TestAppContext) -> TestResult<[&'static str; 2]> {
    let scores = block_on(cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            db.connection.immediate_transaction(|connection| {
                let mut last = None;
                for index in 1..=10_u32 {
                    let mut game = history::tests::game();
                    game.match_id = Some(MatchId(u64::from(index)));
                    game.started_at = Some(history::tests::match_start(i64::from(index)));
                    for player in &mut game.players[1..] {
                        if let Some(id) = &mut player.steam_id {
                            id.0 += u64::from(index) * 2;
                            player.names[0].name = format!("Test {}", id.account_id().0);
                        }
                    }
                    if index == 1 {
                        game.winner = None;
                    } else if index == 2 {
                        game.winner = Some(MatchTeam::Sapphire);
                    }
                    game.players[0].steam_id = Some(FREQUENT_PLAYER);
                    if index < 10 {
                        game.players[0].hero_id = Some(HeroId(13));
                    }
                    game.players[0].values.kills = Some(0);
                    game.players[0].values.net_worth = Some(7_000);
                    game.players[0].values.hero_damage = Some(123_456);
                    game.players[0].values.hero_healing = Some(45_678);
                    game.players[0].names[0].name = if index == 1 {
                        "Former alias".into()
                    } else {
                        "Long player name ".repeat(12)
                    };
                    if index == 10 {
                        game.players[1].hero_id = None;
                        game.players[1].names[0].name = "Former teammate".into();
                        game.players[1].values.kills = Some(99);
                    }
                    last = history::record(
                        connection,
                        profile,
                        &game,
                        &database::new_id(),
                        i64::from(index),
                    )?;
                }
                let id = last.ok_or(DatabaseError::InvalidData)?;
                let scores = history::scoreboard(connection, profile, &id)?;
                database::link_player(connection, profile, scores[0].player_id.as_deref())?;
                Ok(scores)
            })
        })
    }))?;
    let [Some(frequent), Some(leader)] = [&scores[0].player_id, &scores[1].player_id] else {
        return Err("missing saved players".into());
    };
    Ok([frequent, leader].map(|id| selector(format!("player-identity-{id}"))))
}

fn follow(id: &'static str, visual: &mut VisualTestContext, cx: &mut TestAppContext) -> TestResult {
    click_control(id, visual, cx)?;
    flush(cx)?;
    cx.refresh()?;
    Ok(())
}

fn check_sort_layout(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    table: &str,
    columns: &[(&str, &str)],
) -> TestResult {
    for (key, title) in columns {
        let button = selector(format!("{table}-sort-{key}"));
        let before = bounds(visual, button)?;
        follow(button, visual, cx)?;
        let after = bounds(visual, button)?;
        assert_eq!(before, after, "{button}");
        let label = text_bounds(visual, button, title)?;
        let arrow = bounds(visual, selector(format!("{table}-sort-arrow-{key}")))?;
        assert_eq!(label.intersect(&after), label, "{button}: {after:?}");
        assert_eq!(arrow.intersect(&after), arrow, "{button}: {after:?}");
        assert!(
            label.right() <= arrow.left(),
            "{button}: {label:?} {arrow:?}"
        );
    }
    Ok(())
}

fn check_first_player(visual: &mut VisualTestContext, id: &'static str) -> TestResult {
    let first = bounds(visual, "library-player-0")?;
    let identity = bounds(visual, id)?;
    assert!(
        identity.is_contained_within(&first),
        "{identity:?} {first:?}"
    );
    Ok(())
}

fn settle_resize(cx: &mut TestAppContext) -> TestResult {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    flush(cx)?;
    cx.refresh()?;
    Ok(())
}

fn text_bounds(
    visual: &mut VisualTestContext,
    id: &'static str,
    value: &str,
) -> TestResult<gpui::Bounds<Pixels>> {
    let area = bounds(visual, id)?;
    visual.update(|window, _| {
        texts(window)
            .into_iter()
            .find(|label| {
                label.visible() && label.text() == value && area.contains(&label.bounds().center())
            })
            .map(|label| label.bounds())
            .ok_or_else(|| format!("missing {value} inside {id}").into())
    })
}

fn replace_search(
    query: &str,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) -> TestResult {
    visual.simulate_keystrokes("home shift-end");
    visual.simulate_input(query);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    flush(cx)?;
    cx.refresh()?;
    Ok(())
}

fn labels(visual: &mut VisualTestContext, id: &'static str) -> TestResult<Vec<String>> {
    let area = bounds(visual, id)?;
    Ok(visual.update(|window, _| {
        texts(window)
            .into_iter()
            .filter(|label| label.visible() && area.contains(&label.bounds().center()))
            .map(|label| label.text().to_owned())
            .collect()
    }))
}

fn check_label(visual: &mut VisualTestContext, id: &'static str, expected: &str) -> TestResult {
    let values = labels(visual, id)?;
    assert!(
        values.iter().any(|value| value == expected),
        "{id}: {expected} in {values:?}"
    );
    Ok(())
}

fn check_columns(visual: &mut VisualTestContext, sidebar: Pixels) -> TestResult {
    let inset = pixels(visual, space::PAGE_INSET);
    let viewport = visual.update(|window, _| window.viewport_size());
    let table = bounds(visual, "player-table")?;
    assert_eq!(table.left(), sidebar + inset);
    assert!(table.right() <= viewport.width - inset);
    assert!(visual.debug_bounds("my-player").is_none());
    let search = bounds(visual, "player-search")?;
    let first = bounds(visual, "library-player-0")?;
    assert_eq!(search.right(), table.right());
    assert_eq!(search.size.width, pixels(visual, theme::size::SEARCH_WIDTH));
    assert_eq!(search.size.height, pixels(visual, theme::size::CONTROL));
    assert_eq!(
        search.bottom() + pixels(visual, space::SECTION_GAP),
        table.top()
    );

    assert!(first.bottom() <= bounds(visual, "library-player-1")?.top());
    let mut right = first.left();
    for key in [
        "name",
        "steam-id",
        "friend-code",
        "matches",
        "wins",
        "losses",
        "win-rate",
        "kills",
        "deaths",
        "assists",
        "healing",
        "damage",
        "net-worth",
    ] {
        let header = selector(format!("player-sort-{key}"));
        let field = selector(format!("player-{key}-0"));
        if viewport.width == theme::size::MIN_WINDOW.width
            && matches!(key, "steam-id" | "friend-code")
        {
            assert!(visual.debug_bounds(header).is_none());
            assert!(visual.debug_bounds(field).is_none());
            continue;
        }
        let value = bounds(visual, field)?;
        assert!(
            value.intersect(&first) == value,
            "{key}: {value:?} {first:?}"
        );
        assert!(
            value.size.width > px(0.) && value.size.height > px(0.),
            "{key}"
        );
        let cell = bounds(visual, header)?;
        assert!(
            cell.size.width > px(0.) && cell.size.height > px(0.),
            "{header}"
        );
        assert!(
            cell.left() >= right && cell.bottom() <= first.top(),
            "{header}: {cell:?}"
        );
        if key == "matches" {
            let arrow = bounds(visual, "player-sort-arrow-matches")?;
            assert!(arrow.is_contained_within(&cell));
        }
        if key == "name" {
            assert!(value.left() >= cell.left() && value.right() <= cell.right());
        } else {
            assert_eq!(
                (value.left(), value.right()),
                (cell.left(), cell.right()),
                "{key}"
            );
        }
        right = cell.right();
    }
    if viewport.width > theme::size::MIN_WINDOW.width {
        let steam_id = bounds(visual, "player-steam-id-0")?;
        assert!(steam_id.right() <= bounds(visual, "player-friend-code-0")?.left());
        assert_eq!(
            labels(visual, "player-steam-id-0")?,
            [FREQUENT_PLAYER.to_string()]
        );
        assert_eq!(labels(visual, "player-friend-code-0")?, ["1234567890"]);
    }
    for (id, expected) in [
        ("player-matches-0", "10"),
        ("player-wins-0", "8"),
        ("player-losses-0", "1"),
        ("player-win-rate-0", "88.9%"),
        ("player-net-worth-0", "70k"),
    ] {
        assert_eq!(labels(visual, id)?, [expected], "{id}");
    }
    Ok(())
}

fn set_library_time(cx: &TestAppContext, millis: i64) {
    cx.executor()
        .scheduler_executor()
        .scheduler()
        .as_test()
        .unwrap()
        .clock()
        .set_utc_now(chrono::DateTime::from_timestamp_millis(millis).unwrap());
}

fn breadcrumb(label: &str, visual: &mut VisualTestContext, cx: &mut TestAppContext) -> TestResult {
    let center = text_bounds(visual, "library-breadcrumbs", label)?.center();
    visual.simulate_click(center, Modifiers::default());
    flush(cx)?;
    cx.refresh()?;
    Ok(())
}

fn travel(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    direction: gpui::NavigationDirection,
) -> TestResult {
    let position = bounds(visual, "sidebar-Players")?.center();
    let button = gpui::MouseButton::Navigate(direction);
    visual.simulate_mouse_down(position, button, Modifiers::default());
    visual.simulate_mouse_up(position, button, Modifiers::default());
    flush(cx)?;
    cx.refresh()?;
    Ok(())
}

#[test]
fn navigating_history_restores_the_filtered_directory_and_shared_tab() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    save_players(&cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Players", &mut visual, &mut cx)?;
    click_control("player-search", &mut visual, &mut cx)?;
    replace_search("former", &mut visual, &mut cx)?;
    follow("library-player-0", &mut visual, &mut cx)?;
    follow("profile-tab-shared", &mut visual, &mut cx)?;
    travel(&mut visual, &mut cx, gpui::NavigationDirection::Back)?;
    bounds(&mut visual, "library-player-1")?;
    assert!(visual.debug_bounds("library-player-2").is_none());
    travel(&mut visual, &mut cx, gpui::NavigationDirection::Forward)?;
    bounds(&mut visual, "peer-all-0")?;
    check_label(&mut visual, "library-breadcrumbs", "Players")?;
    breadcrumb("Players", &mut visual, &mut cx)?;
    bounds(&mut visual, "player-table")?;
    cx.quit();
    Ok(())
}

#[test]
fn a_stale_pager_cannot_jump_beyond_the_last_row_while_the_window_grows() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
    cx.refresh()?;
    let capacity = visual.update(|window, _| crate::table::page_size(window).get());
    let last = u32::try_from(capacity)? + 1;
    block_on(cx.read(|app| {
        storage::request(app, "test", move |db, profile| {
            db.connection.immediate_transaction(|connection| {
                let mut game = history::tests::game();
                for player in &mut game.players[1..] {
                    player.steam_id = None;
                }
                for index in 1..=last {
                    game.match_id = Some(MatchId(u64::from(index)));
                    game.players[0].steam_id = Some(SteamId(u64::from(index)));
                    history::record(
                        connection,
                        profile,
                        &game,
                        &database::new_id(),
                        i64::from(index),
                    )?;
                }
                Ok(())
            })
        })
    }))?;
    for (sidebar, row) in [
        ("sidebar-Matches", "saved-match"),
        ("sidebar-Players", "library-player"),
    ] {
        cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
        cx.refresh()?;
        follow(sidebar, &mut visual, &mut cx)?;
        let extra = selector(format!("{row}-{capacity}"));
        assert!(visual.debug_bounds(extra).is_none());
        cx.simulate_window_resize(window, theme::size::DEFAULT_WINDOW);
        cx.refresh()?;
        click_control("library-next", &mut visual, &mut cx)?;
        settle_resize(&mut cx)?;
        bounds(&mut visual, extra)?;
        check_label(&mut visual, "library-page-count", "1 / 1")?;
        cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
        cx.refresh()?;
        assert!(visual.debug_bounds(extra).is_none());
        settle_resize(&mut cx)?;
        follow("library-next", &mut visual, &mut cx)?;
        bounds(&mut visual, selector(format!("{row}-0")))?;
        assert!(visual.debug_bounds(selector(format!("{row}-1"))).is_none());
    }
    cx.quit();
    Ok(())
}

#[test]
fn directory_resizes_issue_only_one_read_per_burst_and_ignore_width_changes() -> TestResult {
    use std::sync::atomic::Ordering;

    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    save_players(&cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    let minimum = theme::size::MIN_WINDOW;
    let default = theme::size::DEFAULT_WINDOW;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for (sidebar, expected_queries) in [("sidebar-Players", 1), ("sidebar-Matches", 3)] {
        cx.simulate_window_resize(window, minimum);
        cx.refresh()?;
        follow(sidebar, &mut visual, &mut cx)?;
        let reads = storage::tests::query_count(&cx)?;
        cx.simulate_window_resize(window, size(default.width, minimum.height));
        cx.refresh()?;
        settle_resize(&mut cx)?;
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        for step in 1_u8..=16 {
            let height =
                minimum.height + (default.height - minimum.height) * (f32::from(step) / 16.);
            cx.simulate_window_resize(window, size(default.width, height));
            cx.refresh()?;
            cx.executor().advance_clock(Duration::from_millis(5));
        }
        flush(&mut cx)?;
        assert_eq!(reads.load(Ordering::Relaxed), 0, "{sidebar}");
        settle_resize(&mut cx)?;
        assert_eq!(reads.load(Ordering::Relaxed), expected_queries, "{sidebar}");
    }
    cx.quit();
    Ok(())
}
