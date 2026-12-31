mod equipment;
mod resizing;

use super::*;

const LINEUP_PAGE_SIZE: Size<Pixels> = size(px(2560.0), px(2000.0));

pub(super) fn check_dead_lineup_player(
    visual: &mut VisualTestContext,
    slot: u8,
    seconds: u32,
) -> TestResult {
    let id = |label: String| crate::test_support::selector(format!("lineup-{label}"));
    let portrait = bounds(visual, id(format!("portrait-{slot}")))?;
    let timer = bounds(visual, id(format!("respawn-{slot}-{seconds}")))?;
    let amount = bounds(visual, id(format!("health-value-{slot}-0")))?;
    let track = bounds(visual, id(format!("health-bar-{slot}")))?;
    assert!((timer.center().x - portrait.center().x).abs() <= px(1.));
    assert!((timer.center().y - portrait.center().y).abs() <= px(1.));
    assert!(timer.size.width <= portrait.size.width && timer.size.height <= portrait.size.height);
    visual.update(|window, _| {
        let label = window.pixel_snap_bounds(timer).scale(window.scale_factor());
        assert!(
            window
                .painted_quads()
                .iter()
                .all(|quad| quad.bounds != label || quad.background.is_transparent()),
            "respawn seconds should paint directly over the portrait"
        );
    });
    assert!(track.left() > portrait.right() && amount.bottom() <= track.top());
    assert!(track.size.width > px(0.) && track.size.height > px(0.));
    assert!(
        visual
            .debug_bounds(id(format!("health-fill-{slot}")))
            .is_none()
    );
    Ok(())
}

#[test]
fn the_hero_lineup_updates_with_the_cursor_and_filters_the_workspace() -> TestResult {
    let Some(ReplayPage {
        mut cx,
        mut visual,
        dashboard,
        prepared,
        ..
    }) = ReplayPage::open(LINEUP_PAGE_SIZE)?
    else {
        return Ok(());
    };
    check_lane_headers(
        &mut visual,
        prepared.artwork.ok_or("missing lineup artwork")?,
        [
            ("lineup-team-0", "lineup-team-marker-0"),
            ("lineup-team-1", "lineup-team-marker-1"),
        ],
    )?;
    let seek = |cx: &mut TestAppContext, tick| -> TestResult {
        dashboard.update(cx, |dashboard, cx| {
            dashboard.pin_tick(GameTick(tick), cx);
        });
        cx.refresh()?;
        Ok(())
    };
    let click_and_draw =
        |visual: &mut VisualTestContext, id, cx: &mut TestAppContext| -> TestResult {
            click(visual, id)?;
            cx.refresh()?;
            Ok(())
        };
    let tick = GameTick(40_777);
    seek(&mut cx, tick.0)?;
    check_dead_lineup_player(&mut visual, 1, 20)?;
    player_presentation::check_lineup_card_emphasis(&mut visual, Emphasis::Full)?;
    assert!(visual.debug_bounds("scoreboard-player-12").is_some());
    let selected_souls = |slot| {
        prepared
            .statistics
            .series(Scope::Player(LobbyPlayerSlot(slot)), Statistic::NetWorth)
            .value_at(tick)
            .and_then(|value| i64::try_from(value).ok())
    };
    let value = |cx: &TestAppContext, team| cx.read(|app| dashboard.read(app).trend_value(team));
    click_and_draw(&mut visual, "lineup-player-1", &mut cx)?;
    assert!(visual.debug_bounds("scoreboard-player-1").is_some());
    assert!(visual.debug_bounds("scoreboard-player-2").is_some());
    assert!(visual.debug_bounds("scoreboard-player-12").is_some());
    assert_eq!(value(&cx, MatchTeam::Amber), selected_souls(1));
    assert_eq!(value(&cx, MatchTeam::Sapphire), None);
    click_and_draw(&mut visual, "lineup-player-2", &mut cx)?;
    player_presentation::check_selected_score_rows(&mut visual)?;
    assert!(visual.debug_bounds("scoreboard-player-2").is_some());
    assert_eq!(
        value(&cx, MatchTeam::Amber),
        selected_souls(1).zip(selected_souls(2)).map(|(a, b)| a + b),
    );
    click_and_draw(&mut visual, "lineup-team-1", &mut cx)?;
    player_presentation::check_lineup_card_emphasis(&mut visual, Emphasis::Muted)?;
    assert!(visual.debug_bounds("scoreboard-player-1").is_some());
    assert!(visual.debug_bounds("scoreboard-player-12").is_some());
    assert_eq!(value(&cx, MatchTeam::Amber), None);
    assert_eq!(
        value(&cx, MatchTeam::Sapphire),
        prepared
            .statistics
            .series(Scope::Team(MatchTeam::Sapphire), Statistic::NetWorth)
            .value_at(tick)
            .and_then(|value| i64::try_from(value).ok()),
    );
    click_and_draw(&mut visual, "lineup-team-1", &mut cx)?;
    assert!(visual.debug_bounds("scoreboard-player-1").is_some());
    assert!(visual.debug_bounds("scoreboard-player-12").is_some());

    click_and_draw(&mut visual, "lineup-player-1", &mut cx)?;
    assert!(visual.map_bounds("map-player").is_some());
    click(&mut visual, "replay-tab-Comparison")?;
    cx.refresh()?;
    assert!(visual.debug_bounds("tactical-map").is_none());
    assert!(cx.read(|app| dashboard.read(app).is_hero_selected(LobbyPlayerSlot(1))));
    click(&mut visual, "replay-tab-Overview")?;
    cx.refresh()?;
    Ok(())
}

#[test]
fn team_selection_follows_the_same_labels_across_both_pages() -> TestResult {
    let Some(mut page) = ReplayPage::open(LINEUP_PAGE_SIZE)? else {
        return Ok(());
    };
    let overview = ["lineup", "score"];
    let comparison = ["lane-comparison", "formations"];
    let sapphire = Some(MatchTeam::Sapphire);
    let amber = Some(MatchTeam::Amber);
    let initial = bounds(&mut page.visual, "score-team-1")?;
    for (control, scopes, selected) in [
        ("score-team-1", overview, sapphire),
        ("replay-tab-Comparison", comparison, sapphire),
        ("formations-team-0", comparison, amber),
        ("lane-comparison-team-0", comparison, None),
        ("replay-tab-Overview", overview, None),
        ("lineup-team-1", overview, sapphire),
    ] {
        click(&mut page.visual, control)?;
        page.cx.refresh()?;
        for scope in scopes {
            check_team_indicator(&mut page.visual, scope, selected)?;
        }
    }
    assert_eq!(bounds(&mut page.visual, "score-team-1")?, initial);
    Ok(())
}

fn check_team_indicator(
    visual: &mut VisualTestContext,
    scope: &str,
    selected: Option<MatchTeam>,
) -> TestResult {
    for team in MatchTeam::ALL {
        let index = team.index();
        let id = crate::test_support::selector(format!("{scope}-team-selection-{index}"));
        if selected != Some(team) {
            assert!(visual.debug_bounds(id).is_none(), "{id}");
            continue;
        }
        let toggle = bounds(
            visual,
            crate::test_support::selector(format!("{scope}-team-{index}")),
        )?;
        let line = bounds(visual, id)?;
        assert_eq!(line.left(), toggle.left());
        assert_eq!(line.right(), toggle.right());
        assert_eq!(line.bottom(), toggle.bottom());
        assert_eq!(line.size.height, crate::theme::border::TEAM_SELECTION);
        assert_eq!(
            player_presentation::painted_fill(visual, id)?,
            crate::theme::color::team(team).accent
        );
    }
    Ok(())
}

#[test]
fn the_lineup_shows_abilities_health_and_respawns_at_the_cursor() -> TestResult {
    let Some(ReplayPage {
        mut cx,
        mut visual,
        dashboard,
        ..
    }) = ReplayPage::open(LINEUP_PAGE_SIZE)?
    else {
        return Ok(());
    };
    dashboard.update(&mut cx, |dashboard, cx| {
        dashboard.pin_tick(GameTick(90_000), cx);
    });
    cx.refresh()?;
    check_lineup_abilities(&mut cx, &mut visual)?;
    check_lineup_vitals(&mut cx, &mut visual, &dashboard)?;
    assert_eq!(
        cx.read(|app| dashboard.read(app).displayed_tick()),
        GameTick(42_019)
    );
    Ok(())
}

fn check_lineup_vitals(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    dashboard: &Entity<Dashboard>,
) -> TestResult {
    let mut seek = |tick| {
        dashboard.update(cx, |view, cx| view.pin_tick(GameTick(tick), cx));
        cx.refresh()
    };
    for (tick, value) in [
        (2262, "lineup-health-value-1-855"),
        (2263, "lineup-health-value-1-856"),
    ] {
        seek(tick)?;
        check_lineup_health(visual, value)?;
    }
    for tick in [42_012, 42_013, 42_018] {
        seek(tick)?;
        check_dead_lineup_player(visual, 1, 0)?;
    }
    player_presentation::check_lineup_card_emphasis(visual, Emphasis::Full)?;
    seek(42_019)?;
    assert!(visual.debug_bounds("lineup-respawn-1-0").is_none());
    player_presentation::check_lineup_card_emphasis(visual, Emphasis::Full)?;
    check_lineup_health(visual, "lineup-health-value-1-1783")
}

fn check_lineup_health(visual: &mut VisualTestContext, value: &'static str) -> TestResult {
    let mut bounds = |id| visual.debug_bounds(id).ok_or(id);
    let portrait = bounds("lineup-portrait-1")?;
    let bar = bounds("lineup-health-bar-1")?;
    let fill = bounds("lineup-health-fill-1")?;
    let amount = bounds(value)?;
    assert_eq!(fill.left(), bar.left());
    assert_eq!(fill.size.height, bar.size.height);
    assert!(fill.size.width > px(0.) && fill.right() <= bar.right());
    let name = bounds("lineup-name-1")?;
    assert_eq!(name.left() - portrait.right(), px(4.));
    for element in [bar, amount] {
        assert_eq!(element.left(), name.left());
        assert_eq!(element.right(), name.right());
    }
    let header = bounds("lineup-header-1")?;
    assert_eq!(header.right() - name.right(), px(4.));
    assert_eq!(amount.top() - name.bottom(), px(2.));
    assert_eq!(bar.top() - amount.bottom(), px(2.));
    let above = name.top() - header.top();
    let below = header.bottom() - bar.bottom();
    assert!(above >= px(4.) && below >= px(4.) && (above - below).abs() <= px(1.));
    Ok(())
}

fn check_lineup_abilities(cx: &mut TestAppContext, visual: &mut VisualTestContext) -> TestResult {
    let slots = [
        "lineup-ability-9-1",
        "lineup-ability-9-2",
        "lineup-ability-9-3",
        "lineup-ability-9-4",
    ]
    .map(|selector| visual.debug_bounds(selector));
    let [Some(first), Some(second), Some(passive), Some(fourth)] = slots else {
        return Err("missing an Abrams signature ability icon".into());
    };
    let portrait = visual
        .debug_bounds("lineup-portrait-9")
        .ok_or("missing Abrams portrait")?;
    assert_eq!(
        portrait.size.height,
        crate::theme::size::LINEUP_PORTRAIT_HEIGHT
    );
    for ability in [first, second, passive, fourth] {
        assert_eq!(ability.size, size(first.size.width, first.size.width));
    }
    assert!(portrait.bottom() < first.top());
    for [left, right] in [[first, second], [second, passive], [passive, fourth]] {
        assert_eq!(right.top(), left.top());
        assert_eq!(right.left() - left.right(), px(4.));
    }
    let art = visual
        .debug_bounds("lineup-ability-art-9-3")
        .ok_or("missing Abrams passive artwork")?;
    let art_side = passive.size.width - crate::theme::size::ABILITY_ART_INSET * 2.;
    assert_eq!(art.size, size(art_side, art_side));
    assert_eq!(art.center(), passive.center());
    assert!(visual.debug_bounds("lineup-cooldown-9-3").is_none());
    assert!(visual.debug_bounds("lineup-cooldown-9-4").is_some());
    check_hover_tooltips(
        cx,
        visual,
        &[
            ("lineup-ability-9-3", true),
            ("lineup-ability-9-4", true),
            ("lineup-portrait-9", false),
        ],
    )
}
