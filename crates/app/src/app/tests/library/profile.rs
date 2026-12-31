use std::sync::atomic::Ordering;

use gpui::{
    Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, block_on, point, px,
};
use gpui_kit::component::ActiveTheme as _;
use soular_analysis::{HeroId, MatchId, MatchTeam};
use soular_test_support::TestResult;

use super::{check_label, follow, labels, open_workspace};
use crate::database::{self, history};
use crate::storage::{
    self,
    tests::{install_temporary, query_count},
};
use crate::test_support::{bounds, selector, test_context};
use crate::theme::size;

#[test]
fn recorded_names_open_beside_the_player_and_dismiss_with_escape_or_an_outside_click() -> TestResult
{
    with_profile(|visual, cx| {
        let summary = bounds(visual, "player-summary")?;
        let trigger = bounds(visual, "profile-names-trigger")?;
        assert!(trigger.is_contained_within(&summary));
        assert!(visual.debug_bounds("profile-names-list").is_none());
        activate("profile-names-trigger", visual, cx)?;
        check_label(visual, "profile-names-list", "Recorded names")?;
        check_label(visual, "profile-names-list", "Player 0")?;
        check_label(visual, "profile-names-list", "Former name")?;
        visual.simulate_keystrokes("escape");
        cx.refresh()?;
        assert!(visual.debug_bounds("profile-names-list").is_none());
        activate("profile-names-trigger", visual, cx)?;
        bounds(visual, "profile-names-list")?;
        let outside = bounds(visual, "profile-totals")?.right_center();
        visual.simulate_click(outside, Modifiers::default());
        cx.refresh()?;
        assert!(visual.debug_bounds("profile-names-list").is_none());
        Ok(())
    })
}

#[test]
fn profile_identifiers_copy_without_opening_the_score_and_history_separates_the_counts()
-> TestResult {
    with_profile(|visual, cx| {
        let player = history::tests::game().players[0]
            .steam_id
            .ok_or("missing test player")?;
        let summary = labels(visual, "player-summary")?;
        assert!(
            !summary
                .iter()
                .any(|label| matches!(label.as_str(), "Win" | "Loss"))
        );
        let totals = labels(visual, "profile-totals")?;
        assert_eq!(
            totals,
            [
                "Games",
                "3",
                "Wins",
                "2",
                "Losses",
                "1",
                "Win rate",
                "66.7%",
                "Kills",
                "19",
                "Deaths",
                "6",
                "Assists",
                "21",
                "Healing",
                "33",
                "Damage",
                "45",
                "Net worth",
                "57"
            ]
        );
        for (button, expected) in [
            ("profile-steam-id", player.0.to_string()),
            ("profile-friend-code", player.account_id().0.to_string()),
            ("history-match-id-103", "103".to_owned()),
        ] {
            activate(button, visual, cx)?;
            let copied = cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(copied.as_deref(), Some(expected.as_str()), "{button}");
            assert!(visual.debug_bounds("match-summary").is_none());
            follow("toast-success", visual, cx)?;
        }
        reveal("history-headings", visual, cx)?;
        let headings = labels(visual, "history-headings")?;
        assert_eq!(
            headings,
            [
                "Hero",
                "Match ID",
                "Played",
                "Duration",
                "Result",
                "Kills",
                "Deaths",
                "Assists",
                "Healing",
                "Damage",
                "Net worth"
            ]
        );
        reveal("history-match-0", visual, cx)?;
        check_history_columns(visual)?;
        let row = labels(visual, "history-match-0")?;
        assert!(
            row.ends_with(&["6", "2", "7", "11", "15", "19"].map(str::to_owned)),
            "{row:?}"
        );
        activate("history-cell-hero-0", visual, cx)?;
        check_label(visual, "match-summary", "Match 103")
    })
}

fn check_history_columns(visual: &mut VisualTestContext) -> TestResult {
    let row = bounds(visual, "history-match-0")?;
    let mut previous = row.left();
    for key in [
        "hero",
        "match",
        "played",
        "duration",
        "result",
        "kills",
        "deaths",
        "assists",
        "healing",
        "damage",
        "net-worth",
    ] {
        let heading = bounds(visual, selector(format!("history-sort-{key}")))?;
        let value = bounds(visual, selector(format!("history-cell-{key}-0")))?;
        assert!(value.is_contained_within(&row), "{key} {value:?} {row:?}");
        assert!(previous < value.left(), "{key}");
        assert_eq!(heading.left(), value.left(), "{key}");
        assert_eq!(heading.right(), value.right(), "{key}");
        previous = value.right();
    }
    Ok(())
}

#[test]
fn history_sort_arrows_fit_beside_the_full_headings_without_shifting_columns() -> TestResult {
    with_profile(|visual, cx| {
        reveal("history-headings", visual, cx)?;
        super::check_sort_layout(
            visual,
            cx,
            "history",
            &[
                ("hero", "Hero"),
                ("match", "Match ID"),
                ("played", "Played"),
                ("duration", "Duration"),
                ("result", "Result"),
                ("kills", "Kills"),
                ("deaths", "Deaths"),
                ("assists", "Assists"),
                ("healing", "Healing"),
                ("damage", "Damage"),
                ("net-worth", "Net worth"),
            ],
        )
    })
}

#[test]
fn history_sorts_before_paging_and_keeps_unknown_dates_last_in_both_directions() -> TestResult {
    with_profile(|visual, cx| {
        open_paginated_history(visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "103")?;
        bounds(visual, "history-sort-arrow-played")?;
        activate("history-next", visual, cx)?;
        reveal("history-match-id-99", visual, cx)?;
        reveal("history-page-count", visual, cx)?;
        check_label(visual, "history-page-count", "2 / 2")?;
        activate("history-sort-played", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "215")?;
        activate("history-next", visual, cx)?;
        reveal("history-match-id-99", visual, cx)?;
        reveal("history-page-count", visual, cx)?;
        check_label(visual, "history-page-count", "2 / 2")?;
        activate("history-sort-match", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "99")?;
        activate("history-sort-match", visual, cx)?;
        check_label(visual, "history-cell-match-0", "215")?;
        activate("history-sort-kills", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "102")?;
        bounds(visual, "history-sort-arrow-kills")?;
        activate("history-cell-hero-0", visual, cx)?;
        check_label(visual, "match-summary", "Match 102")?;
        reveal("library-breadcrumbs", visual, cx)?;
        super::breadcrumb("Player 0", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "102")?;
        bounds(visual, "history-sort-arrow-kills")?;
        activate("profile-tab-baseline", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "102")?;
        bounds(visual, "history-sort-arrow-kills")?;
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "60")
    })
}

#[test]
fn history_keeps_ten_rows_and_never_queries_the_database_to_sort_page_or_resize() -> TestResult {
    with_profile(|visual, cx| {
        open_paginated_history(visual, cx)?;
        let queries = query_count(cx)?;
        reveal("history-match-9", visual, cx)?;
        check_label(visual, "history-cell-match-9", "206")?;
        assert!(visual.debug_bounds("history-match-10").is_none());
        activate("history-next", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "207")?;
        let (window, dimensions) =
            visual.update(|window, _| (window.window_handle(), window.viewport_size()));
        let resized = if dimensions == size::MIN_WINDOW {
            size::DEFAULT_WINDOW
        } else {
            size::MIN_WINDOW
        };
        cx.simulate_window_resize(window, resized);
        cx.refresh()?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "207")?;
        reveal("history-match-9", visual, cx)?;
        check_label(visual, "history-cell-match-9", "99")?;
        reveal("history-page-count", visual, cx)?;
        check_label(visual, "history-page-count", "2 / 2")?;
        activate("history-prev", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "103")?;
        activate("history-sort-match", visual, cx)?;
        check_label(visual, "history-cell-match-0", "99")?;
        assert_eq!(queries.load(Ordering::Relaxed), 0);
        Ok(())
    })
}

#[test]
fn hero_shares_reflect_all_matches_and_the_rows_are_read_only() -> TestResult {
    with_profile(|visual, cx| {
        let share = bounds(visual, "profile-hero-heading-share")?;
        for (row, percentage) in [("hero-row-0", "66.7%"), ("hero-row-1", "33.3%")] {
            let value = super::text_bounds(visual, row, percentage)?;
            assert_eq!(value.left(), share.left());
            assert!(value.right() <= share.right());
        }
        let headings = labels(visual, "profile-hero-labels")?;
        assert_eq!(
            headings,
            [
                "Hero",
                "Share of games",
                "Games",
                "Wins",
                "Losses",
                "Win rate",
                "Kills",
                "Deaths",
                "Assists",
                "Healing",
                "Damage",
                "Net worth"
            ]
        );
        for (id, expected) in [
            ("hero-row-0", ["10", "4", "14", "22", "30", "38"]),
            ("hero-row-1", ["9", "2", "7", "11", "15", "19"]),
        ] {
            let values = labels(visual, id)?;
            assert!(values.ends_with(&expected.map(str::to_owned)), "{values:?}");
        }
        activate("hero-row-0", visual, cx)?;
        assert_eq!(labels(visual, "profile-hero-title")?, ["Heroes played"]);
        check_label(visual, "hero-row-1", "33.3%")?;
        reveal("history-match-2", visual, cx)?;
        check_label(visual, "history-match-2", "101")?;
        reveal("history-page-count", visual, cx)?;
        check_label(visual, "history-page-count", "1 / 1")?;
        Ok(())
    })
}

fn open_paginated_history(visual: &mut VisualTestContext, cx: &mut TestAppContext) -> TestResult {
    block_on(cx.read(|app| {
        storage::request(app, "test", move |db, profile| {
            db.connection.immediate_transaction(|connection| {
                let mut replay = history::tests::game();
                for id in (200_u32..=215).chain([99]) {
                    replay.match_id = Some(MatchId(u64::from(id)));
                    replay.duration_ms = if id == 207 { 120_000 } else { 60_000 };
                    replay.started_at =
                        (id != 99).then(|| history::tests::match_start(-i64::from(id)));
                    history::record(connection, profile, &replay, &database::new_id(), 1)?;
                }
                Ok(())
            })
        })
    }))?;
    reveal("library-breadcrumbs", visual, cx)?;
    super::breadcrumb("Players", visual, cx)?;
    activate("library-player-0", visual, cx)
}

#[test]
fn sorting_shared_players_preserves_an_explicit_partner_and_filters_their_games() -> TestResult {
    with_profile(|visual, cx| {
        activate("profile-tab-shared", visual, cx)?;
        let queries = query_count(cx)?;
        for (column, name) in [
            ("games", "Player 2"),
            ("games", "Player 1"),
            ("against", "Player 2"),
            ("against", "Player 1"),
            ("with", "Player 1"),
            ("with", "Player 1"),
            ("player", "Player 1"),
            ("player", "Player 2"),
        ] {
            activate(selector(format!("peers-sort-{column}")), visual, cx)?;
            bounds(visual, selector(format!("peers-sort-arrow-{column}")))?;
            check_label(visual, "peer-all-0", name)?;
        }
        activate("peer-against-1", visual, cx)?;
        activate("peers-sort-games", visual, cx)?;
        check_label(visual, "peer-all-0", "Player 1")?;
        check_peer_highlight(visual, Some("peer-against-0"))?;
        reveal("encounter-title", visual, cx)?;
        check_label(visual, "encounter-title", "Player “Player 1”")?;
        reveal("encounter-0", visual, cx)?;
        check_label(visual, "encounter-cell-match-0", "102")?;
        assert!(visual.debug_bounds("encounter-1").is_none());
        assert_eq!(queries.load(Ordering::Relaxed), 0);
        Ok(())
    })
}

#[test]
fn shared_history_sorts_all_games_before_paging_without_reading_storage() -> TestResult {
    with_profile(|visual, cx| {
        open_paginated_history(visual, cx)?;
        activate("profile-tab-shared", visual, cx)?;
        let queries = query_count(cx)?;
        reveal("encounter-0", visual, cx)?;
        check_label(visual, "encounter-cell-match-0", "103")?;
        activate("encounters-page-count", visual, cx)?;
        for (column, first) in [
            ("duration", "207"),
            ("match", "99"),
            ("match", "215"),
            ("played", "103"),
            ("played", "215"),
        ] {
            activate(selector(format!("encounters-sort-{column}")), visual, cx)?;
            bounds(visual, selector(format!("encounters-sort-arrow-{column}")))?;
            reveal("encounter-0", visual, cx)?;
            check_label(visual, "encounter-cell-match-0", first)?;
        }
        assert_eq!(queries.load(Ordering::Relaxed), 0);
        Ok(())
    })
}

#[test]
fn leader_tables_sort_independently_and_open_the_visible_opponent() -> TestResult {
    with_profile(|visual, cx| {
        let queries = query_count(cx)?;
        for table in ["teammates", "opponents"] {
            bounds(visual, selector(format!("{table}-sort-arrow-games")))?;
            for (key, label) in [
                ("player", "Player"),
                ("games", "Games"),
                ("wins", "Wins"),
                ("losses", "Losses"),
                ("win-rate", "Win rate"),
            ] {
                let button = selector(format!("{table}-sort-{key}"));
                reveal(button, visual, cx)?;
                check_label(visual, button, label)?;
            }
        }
        for (column, name) in [
            ("wins", "Player 2"),
            ("losses", "Player 1"),
            ("player", "Player 1"),
            ("player", "Player 2"),
            ("win-rate", "Player 2"),
            ("win-rate", "Player 1"),
        ] {
            activate(selector(format!("opponents-sort-{column}")), visual, cx)?;
            bounds(visual, selector(format!("opponents-sort-arrow-{column}")))?;
            bounds(visual, "teammates-sort-arrow-games")?;
            reveal("leader-against-0", visual, cx)?;
            check_label(visual, "leader-against-0", name)?;
        }
        activate("leader-against-0", visual, cx)?;
        reveal("encounter-title", visual, cx)?;
        check_label(visual, "encounter-title", "Player “Player 1”")?;
        reveal("encounter-0", visual, cx)?;
        check_label(visual, "encounter-cell-match-0", "102")?;
        assert_eq!(queries.load(Ordering::Relaxed), 0);
        Ok(())
    })
}

fn check_peer_highlight(visual: &mut VisualTestContext, active: Option<&str>) -> TestResult {
    for control in ["peer-row-0", "peer-row-1", "peer-with-0", "peer-against-0"] {
        let area = bounds(visual, control)?;
        let highlighted = visual.update(|window, cx| {
            let frame = window.pixel_snap_bounds(area).scale(window.scale_factor());
            let fill = cx
                .theme()
                .foreground
                .opacity(crate::theme::opacity::SELECTION_LAYER);
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.bounds == frame && quad.background.as_solid() == Some(fill))
        });
        assert_eq!(
            highlighted,
            control == "peer-row-0" || active == Some(control),
            "{control}"
        );
    }
    Ok(())
}

#[test]
fn shared_games_follow_the_selected_player_and_side_across_score_visits() -> TestResult {
    with_profile(|visual, cx| {
        activate("profile-tab-shared", visual, cx)?;
        assert!(visual.debug_bounds("hero-row-0").is_none());
        assert!(visual.debug_bounds("peer-with-1").is_none());
        let matches = bounds(visual, "shared-encounters")?;
        let first = bounds(visual, "encounter-0")?;
        let inset = crate::test_support::card_content_inset(visual);
        let header = bounds(visual, "encounter-headings")?;
        let title = bounds(visual, "encounter-title")?;
        assert_eq!(title.top() - matches.top(), inset);
        assert!(title.bottom() < header.top());
        reveal("encounter-title", visual, cx)?;
        check_label(visual, "encounter-title", "Player “Player 1”")?;
        bounds(visual, "peers-sort-arrow-games")?;
        bounds(visual, "encounters-sort-arrow-played")?;
        assert_eq!(first.top(), header.bottom());
        assert!(visual.debug_bounds("peer-open").is_none());
        reveal("encounter-headings", visual, cx)?;
        assert_eq!(
            labels(visual, "encounter-headings")?,
            ["Players", "Match ID", "Played", "Duration", "Result"]
        );
        reveal("peer-with-0", visual, cx)?;
        check_label(visual, "peer-with-0", "2 wins")?;
        check_label(visual, "peer-against-0", "1 loss")?;
        let all = bounds(visual, "peer-all-0")?;
        let with = bounds(visual, "peer-with-0")?;
        let against = bounds(visual, "peer-against-0")?;
        assert!(all.right() <= with.left() && with.right() <= against.left());
        for (control, sample_count) in [
            ("peer-with-0", 2),
            ("peer-with-0", 3),
            ("peer-against-0", 1),
            ("peer-against-0", 3),
            ("peer-with-0", 2),
            ("peer-all-0", 3),
            ("peer-with-0", 2),
            ("peer-against-0", 1),
        ] {
            activate(control, visual, cx)?;
            check_peer_highlight(visual, (sample_count < 3).then_some(control))?;
            for (index, id) in ["encounter-0", "encounter-1", "encounter-2"]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    visual.debug_bounds(id).is_some(),
                    index < sample_count,
                    "{control} {id}"
                );
            }
        }
        reveal("encounter-0", visual, cx)?;
        for value in ["vs", "102", "2 hours ago", "1:00", "Loss"] {
            check_label(visual, "encounter-0", value)?;
        }
        activate("encounter-0", visual, cx)?;
        check_label(visual, "match-summary", "Match 102")?;
        reveal("library-breadcrumbs", visual, cx)?;
        super::breadcrumb("Player 0", visual, cx)?;
        assert!(visual.debug_bounds("encounter-0").is_some());
        assert!(visual.debug_bounds("encounter-1").is_none());
        activate("peer-all-1", visual, cx)?;
        reveal("encounter-title", visual, cx)?;
        check_label(visual, "encounter-title", "Player “Player 2”")?;
        reveal("encounter-0", visual, cx)?;
        check_label(visual, "encounter-cell-match-0", "101")?;
        activate("encounter-match-id-101", visual, cx)?;
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("101"));
        assert!(visual.debug_bounds("match-summary").is_none());
        check_label(visual, "encounter-cell-match-0", "101")?;
        Ok(())
    })
}

#[test]
fn the_baseline_compares_earlier_matches_in_the_chosen_scope_and_units() -> TestResult {
    with_profile(|visual, cx| {
        let queries = query_count(cx)?;
        activate("profile-tab-baseline", visual, cx)?;
        assert!(visual.debug_bounds("hero-row-0").is_none());
        reveal("history-match-0", visual, cx)?;
        check_history_columns(visual)?;
        activate("history-match-id-102", visual, cx)?;
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("102"));
        follow("toast-success", visual, cx)?;
        assert!(visual.debug_bounds("match-summary").is_none());
        reveal("baseline-selection", visual, cx)?;
        let reference = bounds(visual, "baseline-reference")?;
        let pace = bounds(visual, "baseline-pace")?;
        let limit = bounds(visual, "baseline-limit")?;
        assert!(reference.right() <= pace.left() && pace.right() <= limit.left());
        let header = bounds(visual, "baseline-selection")?;
        assert_eq!(limit.right(), header.right());
        for control in [reference, pace, limit] {
            assert!(control.left() >= header.left() && control.right() <= header.right());
            assert!(control.top() >= header.top() && control.bottom() <= header.bottom());
        }
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "60")?;
        check_label(visual, "baseline-readings-kills", "40")?;
        activate("baseline-pace", visual, cx)?;
        visual.simulate_keystrokes("down enter");
        cx.refresh()?;
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "6")?;
        check_label(visual, "baseline-readings-kills", "4")?;
        reveal("baseline-readings-distance_traveled", visual, cx)?;
        check_label(visual, "baseline-readings-distance_traveled", "1.25 km")?;
        check_label(visual, "baseline-readings-distance_traveled", "500 m")?;
        activate("history-cell-hero-1", visual, cx)?;
        assert!(visual.debug_bounds("match-summary").is_none());
        reveal("baseline-empty", visual, cx)?;
        assert!(visual.debug_bounds("baseline-comparison").is_none());
        activate("baseline-reference", visual, cx)?;
        visual.simulate_keystrokes("down enter");
        cx.refresh()?;
        assert!(visual.debug_bounds("baseline-empty").is_none());
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "9")?;
        check_label(visual, "baseline-readings-kills", "4")?;
        activate("history-cell-hero-2", visual, cx)?;
        reveal("baseline-empty", visual, cx)?;
        activate("history-cell-hero-0", visual, cx)?;
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "6.5")?;
        activate("profile-tab-overview", visual, cx)?;
        assert!(visual.debug_bounds("baseline-comparison").is_none());
        assert!(visual.debug_bounds("hero-row-0").is_some());
        assert_eq!(queries.load(Ordering::Relaxed), 0);
        Ok(())
    })
}

#[test]
fn baseline_selection_follows_the_match_across_history_pages_and_reordering() -> TestResult {
    with_profile(|visual, cx| {
        open_paginated_history(visual, cx)?;
        let queries = query_count(cx)?;
        activate("profile-tab-baseline", visual, cx)?;
        reveal("history-match-4", visual, cx)?;
        check_label(visual, "history-cell-match-4", "201")?;
        assert!(visual.debug_bounds("history-match-5").is_none());
        reveal("history-page-count", visual, cx)?;
        check_label(visual, "history-page-count", "1 / 4")?;
        activate("history-next", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "202")?;
        activate("history-next", visual, cx)?;
        activate("profile-tab-overview", visual, cx)?;
        reveal("history-page-count", visual, cx)?;
        check_label(visual, "history-page-count", "2 / 2")?;
        activate("profile-tab-baseline", visual, cx)?;
        reveal("history-page-count", visual, cx)?;
        check_label(visual, "history-page-count", "3 / 4")?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "207")?;
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "60")?;
        activate("history-cell-hero-0", visual, cx)?;
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "10")?;
        activate("history-sort-match", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "99")?;
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "10")?;
        activate("history-cell-hero-0", visual, cx)?;
        reveal("baseline-empty", visual, cx)?;
        assert!(visual.debug_bounds("baseline-comparison").is_none());
        activate("history-cell-hero-3", visual, cx)?;
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "60")?;
        activate("profile-tab-overview", visual, cx)?;
        reveal("history-match-0", visual, cx)?;
        check_label(visual, "history-cell-match-0", "99")?;
        bounds(visual, "history-sort-arrow-match")?;
        assert_eq!(queries.load(Ordering::Relaxed), 0);
        activate("history-cell-hero-3", visual, cx)?;
        check_label(visual, "match-summary", "Match 103")
    })
}

#[test]
fn baseline_limit_counts_earlier_games_across_pages_without_reloading_history() -> TestResult {
    with_profile(|visual, cx| {
        open_paginated_history(visual, cx)?;
        let queries = query_count(cx)?;
        activate("profile-tab-baseline", visual, cx)?;
        reveal("baseline-readings-kills", visual, cx)?;
        check_label(visual, "baseline-readings-kills", "21")?;
        for (keys, mean) in [
            ("up enter", "24"),
            ("down down enter", "20.67"),
            ("down enter", "20.59"),
        ] {
            activate("baseline-limit", visual, cx)?;
            visual.simulate_keystrokes(keys);
            cx.refresh()?;
            reveal("baseline-readings-kills", visual, cx)?;
            check_label(visual, "baseline-readings-kills", "60")?;
            check_label(visual, "baseline-readings-kills", mean)?;
        }
        assert_eq!(queries.load(Ordering::Relaxed), 0);
        Ok(())
    })
}

fn with_profile(
    check: impl Fn(&mut VisualTestContext, &mut TestAppContext) -> TestResult,
) -> TestResult {
    for dimensions in [size::MIN_WINDOW, size::DEFAULT_WINDOW] {
        let root = tempfile::tempdir()?;
        let mut cx = test_context();
        cx.update(|app| app.set_reduce_motion(true));
        install_temporary(&mut cx, root.path())?;
        super::set_library_time(&cx, history::tests::match_start(3));
        save_history(&cx)?;
        let (window, _) = open_workspace(&mut cx)?;
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
        let mut visual = VisualTestContext::from_window(window, &cx);
        follow("sidebar-Players", &mut visual, &mut cx)?;
        super::click_control("player-search", &mut visual, &mut cx)?;
        super::replace_search("Player 0", &mut visual, &mut cx)?;
        follow("library-player-0", &mut visual, &mut cx)?;
        check_label(&mut visual, "player-summary", "Player 0")?;
        let library = bounds(&mut visual, "library")?;
        for id in [
            "library-breadcrumbs",
            "player-games",
            "link-player",
            "player-summary",
            "profile-tab-overview",
            "profile-tab-shared",
            "profile-tab-baseline",
        ] {
            let control = bounds(&mut visual, id)?;
            assert!(
                control.is_contained_within(&library),
                "{id}: {control:?} {library:?}"
            );
        }
        check(&mut visual, &mut cx)?;
        cx.quit();
    }
    Ok(())
}

fn save_history(cx: &TestAppContext) -> TestResult {
    block_on(cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            db.connection.immediate_transaction(|connection| {
                for (hour, number, kills) in [(2, 103_u32, 6), (1, 102, 9), (0, 101, 4)] {
                    let mut game = history::tests::game();
                    game.match_id = Some(MatchId(u64::from(number)));
                    game.started_at = Some(history::tests::match_start(hour));
                    let values = &mut game.players[0].values;
                    values.kills = Some(kills);
                    values.deaths = Some(2);
                    values.assists = Some(7);
                    values.hero_healing = Some(11);
                    values.hero_damage = Some(15);
                    values.net_worth = Some(19);
                    values.distance_mm = Some(if number == 103 { 1_250_000 } else { 500_000 });
                    if number != 101 {
                        game.players[2].steam_id = None;
                    }
                    if number == 102 {
                        game.players[0].names[0].name = "Former name".to_owned();
                        game.players[0].hero_id = Some(HeroId(5));
                        game.players[1].team = MatchTeam::Sapphire;
                        game.winner = Some(MatchTeam::Sapphire);
                    }
                    history::record(connection, profile, &game, &database::new_id(), 3 - hour)?;
                }
                Ok(())
            })
        })
    }))?;
    Ok(())
}

fn activate(
    id: &'static str,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) -> TestResult {
    reveal(id, visual, cx)?;
    follow(id, visual, cx)
}

fn reveal(id: &'static str, visual: &mut VisualTestContext, cx: &mut TestAppContext) -> TestResult {
    let page = bounds(visual, "library")?;
    let target = bounds(visual, id)?;
    if target.top() < page.top() || target.bottom() > page.bottom() {
        let position = page.center();
        visual.simulate_mouse_move(position, None, Modifiers::default());
        visual.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), position.y - target.center().y)),
            ..Default::default()
        });
        cx.refresh()?;
    }
    let visible = bounds(visual, id)?;
    assert!(
        visible.size.width > px(0.) && visible.size.height > px(0.),
        "{id}"
    );
    assert!(
        visible.is_contained_within(&page),
        "{id}: {visible:?} {page:?}"
    );
    Ok(())
}
