use super::*;
use crate::replay::charts::Plot;

#[test]
fn victory_scores_and_plots_exclude_later_controller_publications() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(1480.), px(2400.)))? else {
        return Ok(());
    };
    let prepared = &page.prepared;
    let victory = prepared.time.victory;
    page.view
        .update(&mut page.cx, |view, cx| view.pin_tick(victory, cx))?;
    page.cx.refresh()?;
    for selector in ["score-9-hero-damage-112,009", "score-9-hero-healing-73,998"] {
        assert!(page.visual.debug_bounds(selector).is_some(), "{selector}");
    }

    let selection = Selection::default();
    let statistic = Statistic::HeroDamage;
    let trend = Plot::trend(prepared, &selection, statistic);
    let difference = Plot::difference(prepared, &selection, statistic, &trend);
    let later = GameTick(victory.0 + 3);
    let team = MatchTeam::Sapphire;
    let series = prepared.statistics.series(Scope::Team(team), statistic);
    let damage = series.value_at(victory).ok_or("no team damage")?;
    assert_eq!(series.value_at(later), Some(damage + 17));
    assert_eq!(
        trend.trend_value_at(team, later),
        Some(i64::try_from(damage)?)
    );
    let winner = prepared.winner.ok_or("missing winner")?;
    let lead = prepared.difference(&selection, statistic, winner);
    assert_ne!(lead.value_at(victory), lead.value_at(later));
    assert_eq!(
        difference.difference_value_at(later),
        lead.value_at(victory)
    );
    Ok(())
}

#[test]
fn scoreboard_keeps_player_rows_aligned_in_wide_and_stacked_layouts() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(2200.), px(1400.)))? else {
        return Ok(());
    };
    check_scoreboard_layout(&mut page.cx, &mut page.visual, page.window, &page.dashboard)
}

fn check_scoreboard_columns(
    visual: &mut VisualTestContext,
    card: gpui::Bounds<Pixels>,
    width: f32,
) -> TestResult {
    let mut bounds = |id| visual.debug_bounds(id).ok_or(id);
    let columns = [
        bounds("score-heading-0-kills-Kills")?,
        bounds("score-heading-0-deaths-Deaths")?,
        bounds("score-heading-0-assists-Assists")?,
        bounds("score-heading-0-hero-healing-Healing")?,
        bounds("score-heading-0-hero-damage-Damage")?,
        bounds("score-heading-0-net-worth-Net worth")?,
    ];
    for [left, right] in columns.array_windows() {
        assert!(
            left.bottom() <= right.top()
                || (left.top() == right.top() && left.right() <= right.left()),
            "scoreboard column order at {width}"
        );
    }
    let line_height = bounds("score-player-heading-0")?.size.height;
    for column in columns {
        assert_eq!(
            column.size.height, line_height,
            "wrapped heading at {width}"
        );
        assert!(
            column.left() >= card.left() && column.right() <= card.right(),
            "scoreboard at {width}"
        );
    }
    Ok(())
}

fn check_scoreboard_layout(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
    dashboard: &Entity<Dashboard>,
) -> TestResult {
    for (width, side_by_side) in [
        (2200., true),
        (1680., true),
        (1280., false),
        (960., false),
        (640., false),
        (240., false),
    ] {
        cx.simulate_window_resize(window, size(px(width), px(1400.)));
        cx.refresh()?;
        let content_inset = crate::test_support::card_content_inset(visual);
        let card = visual
            .debug_bounds("scoreboard-card")
            .ok_or("scoreboard-card")?;
        check_scoreboard_columns(visual, card, width)?;
        let mut bounds = |id| visual.debug_bounds(id).ok_or(id);
        let header = bounds("scoreboard-heading")?;
        assert_eq!(header.left() - card.left(), content_inset);
        assert_eq!(header.top() - card.top(), content_inset);
        let divider = bounds("scoreboard-divider")?;
        let amber = bounds("score-total-0")?;
        let sapphire = bounds("score-total-1")?;
        if side_by_side {
            assert_eq!(divider.size.width, px(1.));
            assert!(amber.right() < divider.left() && divider.right() < sapphire.left());
            assert_eq!(divider.bottom(), amber.bottom());
        } else {
            assert_eq!(divider.size.height, px(1.));
            assert!(
                amber.bottom() < divider.top()
                    && divider.bottom() < bounds("score-team-marker-1")?.top()
            );
            assert_eq!(divider.size.width, amber.size.width);
        }
        for (heading, marker, portrait, row, total) in [
            (
                "score-player-heading-0",
                "score-team-marker-0",
                "score-portrait-1",
                "scoreboard-player-1",
                amber,
            ),
            (
                "score-player-heading-1",
                "score-team-marker-1",
                "score-portrait-9",
                "scoreboard-player-9",
                sapphire,
            ),
        ] {
            let portrait = bounds(portrait)?;
            let row = bounds(row)?;
            let marker = bounds(marker)?;
            assert_eq!(
                marker.size,
                size(
                    crate::theme::size::TEAM_MARKER,
                    crate::theme::size::TEAM_MARKER
                )
            );
            assert_eq!(portrait.left(), bounds(heading)?.left());
            assert_eq!(portrait.left(), marker.left());
            assert_eq!(portrait.left() - total.left(), px(8.));
            assert_eq!(total.size, row.size, "scoreboard width {width}");
            assert!(portrait.top() - row.top() >= px(5.));
            assert!(row.bottom() - portrait.bottom() >= px(4.));
        }
        check_transparent_backgrounds(visual, width)?;
        if side_by_side {
            let slot = LobbyPlayerSlot(1);
            let selected =
                |cx: &TestAppContext| cx.read(|app| dashboard.read(app).is_hero_selected(slot));
            let initial = selected(cx);
            center_page_on(cx, visual, "scoreboard-player-1")?;
            click(visual, "scoreboard-player-1")?;
            cx.refresh()?;
            assert_ne!(selected(cx), initial);
            click(visual, "scoreboard-player-1")?;
            cx.refresh()?;
            assert_eq!(selected(cx), initial);
        }
    }
    Ok(())
}

fn check_transparent_backgrounds(visual: &mut VisualTestContext, width: f32) -> TestResult {
    let transparent = [
        bounds(visual, "score-portrait-1")?,
        bounds(visual, "score-portrait-9")?,
        bounds(visual, "score-total-0")?,
        bounds(visual, "score-total-1")?,
    ];
    visual.update(|window, _| {
        let frames = transparent.map(|bounds| {
            window
                .pixel_snap_bounds(bounds)
                .scale(window.scale_factor())
        });
        assert!(
            window.painted_quads().iter().all(|quad| {
                !frames.contains(&quad.bounds)
                    || !quad.content_mask.bounds.contains(&quad.bounds.center())
                    || quad.background.is_transparent()
            }),
            "portraits and totals should show the scoreboard surface at width {width}"
        );
    });
    Ok(())
}
