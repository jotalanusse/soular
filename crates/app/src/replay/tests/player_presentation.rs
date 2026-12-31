use std::sync::Arc;

use gpui::{
    Entity, Hsla, Modifiers, Styled as _, StyledText, TestAppContext, VisualTestContext, point, px,
    size,
};
use gpui_kit::component::ActiveTheme as _;
use soular_analysis::{GameTick, LobbyPlayerSlot, MatchEventKind};
use soular_corpus::Corpus;
use soular_game_data::HeroArt;
use soular_ids::HeroId;
use soular_test_support::TestResult;

use super::open_test_window;
use crate::artwork::portrait;
use crate::replay::dashboard::{Dashboard, DashboardPage};
use crate::replay::layout::name_label;
use crate::replay::load::OpenedReplay;
use crate::replay::model::PreparedReplay;
use crate::replay::selection::Emphasis;
use crate::test_support::{bounds, selector};

pub(super) fn check_comparison_insets(visual: &mut VisualTestContext) -> TestResult {
    for (row, portrait, name, number, bar) in [
        (
            "lane-comparison-player-1",
            "lane-comparison-portrait-1",
            "lane-comparison-name-1",
            "lane-comparison-number-1",
            "lane-comparison-bar-1",
        ),
        (
            "lane-comparison-player-9",
            "lane-comparison-portrait-9",
            "lane-comparison-name-9",
            "lane-comparison-number-9",
            "lane-comparison-bar-9",
        ),
    ] {
        check_portrait(visual, portrait, name)?;
        let track = painted_fill(visual, bar)?;
        let border = visual.update(|_, cx| cx.theme().border);
        assert_eq!(Hsla { a: 1., ..track }, border, "{bar}");
        let row = bounds(visual, row)?;
        let avatar = bounds(visual, portrait)?;
        let number = bounds(visual, number)?;
        let bar = bounds(visual, bar)?;
        assert_eq!(bar.size.height, crate::theme::size::METER_HEIGHT);
        for element in [number, bar] {
            assert_eq!(avatar.left().min(element.left()) - row.left(), px(8.));
            assert_eq!(row.right() - avatar.right().max(element.right()), px(8.));
        }
    }
    Ok(())
}

pub(super) fn check_rounded_lane_row(
    visual: &mut VisualTestContext,
    selector: &'static str,
) -> TestResult {
    let row = bounds(visual, selector)?;
    visual.update(|window, cx| {
        let frame = window.pixel_snap_bounds(row).scale(window.scale_factor());
        let radius = cx.theme().radius.scale(window.scale_factor());
        assert!(
            window.painted_quads().iter().any(|quad| {
                quad.bounds == frame
                    && !quad.background.is_transparent()
                    && quad.corner_radii == gpui::Corners::all(radius)
            }),
            "missing rounded fill for {selector}"
        );
        Ok(())
    })
}

pub(super) fn check_selected_score_rows(visual: &mut VisualTestContext) -> TestResult {
    let first = bounds(visual, "scoreboard-player-1")?;
    let second = bounds(visual, "scoreboard-player-2")?;
    assert_eq!(first.bottom(), second.top());
    visual.update(|window, _| {
        let quads = window.painted_quads();
        for row in [first, second] {
            let frame = window.pixel_snap_bounds(row).scale(window.scale_factor());
            let fill = quads
                .iter()
                .find(|quad| quad.bounds == frame && !quad.background.is_transparent())
                .ok_or("missing full-width selected scoreboard highlight")?;
            assert_eq!(fill.corner_radii, gpui::Corners::default());
        }
        Ok(())
    })
}

pub(super) fn check_lineup_card_emphasis(
    visual: &mut VisualTestContext,
    emphasis: Emphasis,
) -> TestResult {
    let portrait_surface = visual.update(|_, cx| cx.theme().group_box);
    assert_eq!(
        painted_fill(visual, "lineup-header-1")?,
        portrait_surface.opacity(emphasis.opacity()),
    );
    let card = painted_fill(visual, "lineup-player-1")?;
    assert_eq!(card.a.to_bits(), emphasis.opacity().to_bits());
    Ok(())
}

pub(super) fn check_lineup_portrait_fit(visual: &mut VisualTestContext) -> TestResult {
    let portrait = bounds(visual, "lineup-portrait-9")?;
    let header = bounds(visual, "lineup-header-9")?;
    assert_eq!(portrait.top(), header.top());
    assert_eq!(portrait.bottom(), header.bottom());
    assert_eq!(
        portrait.size.height,
        crate::theme::size::LINEUP_PORTRAIT_HEIGHT
    );
    let aspect_ratio = crate::artwork::hero_card(HeroId(6))
        .ok_or("missing Abrams portrait")?
        .aspect_ratio;
    assert!(
        (portrait.size.width - portrait.size.height * aspect_ratio).abs() <= px(1.),
        "Abrams frame {:?}",
        portrait.size
    );
    Ok(())
}

pub(super) fn painted_fill(visual: &mut VisualTestContext, id: &'static str) -> TestResult<Hsla> {
    let bounds = bounds(visual, id)?;
    visual.update(|window, _| {
        let bounds = window
            .pixel_snap_bounds(bounds)
            .scale(window.scale_factor());
        window
            .painted_quads()
            .iter()
            .rev()
            .filter(|quad| quad.bounds == bounds)
            .find_map(|quad| quad.background.as_solid().filter(|color| color.a > 0.))
            .ok_or_else(|| format!("missing painted fill for {id}").into())
    })
}

fn check_abrams_portrait(visual: &mut VisualTestContext, scope: &str) -> TestResult {
    let path = crate::artwork::map_image("heroes/hero_atlas/small-portrait")
        .ok_or("missing small portrait")?;
    assert_eq!(
        portrait(HeroId(6), HeroArt::SmallPortrait).map(|art| art.path),
        Some(path)
    );
    let frame = bounds(visual, selector(format!("{scope}-portrait-9")))?;
    let image = bounds(visual, selector(format!("{scope}-portrait-image-{path}")))?;
    assert_eq!(image, frame);
    Ok(())
}

#[test]
fn names_keep_their_prefix_and_show_an_ellipsis_only_on_overflow() -> TestResult {
    let mut cx = TestAppContext::single();
    let (window, _) = open_test_window(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let long = "遊撃手 Orbit".repeat(15);
    for name in ["Orbit", long.as_str()] {
        let text = StyledText::new(name.to_owned());
        let layout = text.layout().clone();
        visual.draw(point(px(0.), px(0.)), size(px(96.), px(32.)), |_, _| {
            name_label(text).w(px(96.))
        });
        let shown = layout.wrapped_text();
        if name == long {
            let prefix = shown.strip_suffix('…').ok_or("missing trailing ellipsis")?;
            assert!(!prefix.is_empty() && name.starts_with(prefix));
        } else {
            assert_eq!(shown, name);
        }
    }
    Ok(())
}

#[test]
fn long_player_names_fit_the_dashboard_and_selection_mutes_its_painted_values() -> TestResult {
    let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut loaded = OpenedReplay::open(&replay.path)?;
    let prepared = Arc::get_mut(&mut loaded.replay).ok_or("shared test replay")?;
    let (kill_tick, victim, unrelated) = prepare_long_names(prepared)?;
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    view.update(&mut cx, |view, cx| {
        view.opened = Some(loaded);
        cx.notify();
    });
    cx.refresh()?;
    let dashboard = cx
        .read(|app| view.read(app).dashboard.clone())
        .ok_or("missing dashboard")?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for (width, height) in [(1480., 1200.), (960., 640.)] {
        cx.simulate_window_resize(window, size(px(width), px(height)));
        dashboard.update(&mut cx, |view, cx| {
            view.select_page(DashboardPage::Overview, cx);
        });
        cx.refresh()?;
        check_names(
            &mut visual,
            &[
                ("lineup-player-1", "lineup-name-1"),
                ("scoreboard-player-1", "score-name-1"),
            ],
        )?;
        check_portrait(&mut visual, "score-portrait-1", "score-name-1")?;
        check_abrams_portrait(&mut visual, "score")?;
        cx.simulate_window_resize(window, size(px(width), px(2400.)));
        cx.refresh()?;
        let clock = bounds(&mut visual, "transcript-clock-0")?;
        visual.simulate_mouse_move(clock.center(), None, Modifiers::default());
        cx.refresh()?;
        check_event_layout(&mut visual, width)?;
        dashboard.update(&mut cx, |view, cx| {
            view.select_page(DashboardPage::Comparison, cx);
            view.pin_tick(GameTick(90_000), cx);
        });
        cx.refresh()?;
        check_abrams_portrait(&mut visual, "lane-comparison")?;
        check_names(
            &mut visual,
            &[
                ("lane-comparison-player-1", "lane-comparison-name-1"),
                ("lane-comparison-player-9", "lane-comparison-name-9"),
                ("formation-player-1", "formation-name-1"),
                ("formation-player-9", "formation-name-9"),
            ],
        )?;
    }
    check_muted_fill(
        &mut visual,
        &mut cx,
        &dashboard,
        "lane-comparison-fill-9",
        LobbyPlayerSlot(1),
    )?;
    dashboard.update(&mut cx, |view, cx| {
        view.select_page(DashboardPage::Overview, cx);
        view.pin_tick(GameTick(2227), cx);
    });
    cx.refresh()?;
    check_muted_fill(
        &mut visual,
        &mut cx,
        &dashboard,
        "lineup-health-fill-1",
        LobbyPlayerSlot(9),
    )?;
    dashboard.update(&mut cx, |view, cx| {
        view.pin_tick(kill_tick, cx);
    });
    cx.refresh()?;
    let action = "transcript-action-0";
    check_muted_fill(&mut visual, &mut cx, &dashboard, action, unrelated)?;
    let full = painted_fill(&mut visual, action)?;
    dashboard.update(&mut cx, |view, cx| view.toggle_hero(victim, cx));
    cx.refresh()?;
    assert_eq!(painted_fill(&mut visual, action)?, full);
    Ok(())
}

fn prepare_long_names(
    prepared: &mut PreparedReplay,
) -> TestResult<(GameTick, LobbyPlayerSlot, LobbyPlayerSlot)> {
    for player in &mut prepared.roster {
        player.name = "VeryLongPlayer名".repeat(32);
    }
    let (kill, killer, victim) = prepared
        .transcript
        .iter()
        .find_map(|event| {
            let crate::replay::model::events::TranscriptEvent::Action(action) = event else {
                return None;
            };
            let MatchEventKind::HeroKilled {
                killer: Some(killer),
                victim,
            } = action.kind
            else {
                return None;
            };
            Some((*event, killer.lobby_player_slot, victim.lobby_player_slot))
        })
        .ok_or("missing credited kill")?;
    let unrelated = prepared
        .roster
        .iter()
        .map(|player| player.player.lobby_player_slot)
        .find(|&slot| slot != killer && slot != victim)
        .ok_or("missing third player")?;
    prepared.transcript = vec![kill];
    Ok((kill.tick(), victim, unrelated))
}

fn check_names(
    visual: &mut VisualTestContext,
    labels: &[(&'static str, &'static str)],
) -> TestResult {
    for &(card, label) in labels {
        let card = bounds(visual, card)?;
        let name = bounds(visual, label)?;
        assert!(
            name.size.width > px(0.) && name.left() >= card.left() && name.right() <= card.right(),
            "{label}: {name:?} outside {card:?}"
        );
    }
    Ok(())
}

fn check_event_layout(visual: &mut VisualTestContext, width: f32) -> TestResult {
    let row = bounds(visual, "transcript-event-0")?;
    let content = bounds(visual, "transcript-content-0")?;
    let clock = bounds(visual, "transcript-clock-0")?;
    assert_eq!(clock.size.width, bounds(visual, "match-clock")?.size.width);
    assert_eq!(clock.left() - row.left(), px(8.));
    assert_eq!(row.right() - content.right(), px(8.));
    check_portrait(
        visual,
        "transcript-actor-portrait-0",
        "transcript-actor-name-0",
    )?;
    check_portrait(
        visual,
        "transcript-target-portrait-0",
        "transcript-target-name-0",
    )?;
    let action = bounds(visual, "transcript-action-0")?;
    for id in [
        "transcript-actor-0",
        "transcript-action-0",
        "transcript-target-0",
    ] {
        let cell = bounds(visual, id)?;
        assert!(
            (cell.center().y - action.center().y).abs() <= px(1.),
            "{id} wrapped at width {width}"
        );
        assert!(
            row.contains(&cell.origin) && row.contains(&cell.bottom_right()),
            "{id} at width {width}: {cell:?} outside {row:?}"
        );
    }
    Ok(())
}

fn check_portrait(
    visual: &mut VisualTestContext,
    portrait_id: &'static str,
    name_id: &'static str,
) -> TestResult {
    let portrait = bounds(visual, portrait_id)?;
    let name = bounds(visual, name_id)?;
    assert_eq!(
        portrait.size,
        size(crate::theme::size::PORTRAIT, crate::theme::size::PORTRAIT),
        "{portrait_id}"
    );
    let gap = (name.left() - portrait.right()).max(portrait.left() - name.right());
    assert_eq!(gap, px(8.), "{portrait_id} to {name_id}");
    visual.update(|window, _| {
        let frame = window
            .pixel_snap_bounds(portrait)
            .scale(window.scale_factor());
        assert!(
            window
                .painted_quads()
                .iter()
                .all(|quad| { quad.bounds != frame || quad.background.is_transparent() }),
            "painted background for {portrait_id}"
        );
    });
    Ok(())
}

fn check_muted_fill(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    dashboard: &Entity<Dashboard>,
    id: &'static str,
    other: LobbyPlayerSlot,
) -> TestResult {
    let full = painted_fill(visual, id)?;
    for expected in [full.grayscale().opacity(Emphasis::Muted.opacity()), full] {
        dashboard.update(cx, |view, cx| view.toggle_hero(other, cx));
        cx.refresh()?;
        assert_eq!(painted_fill(visual, id)?, expected, "{id}");
    }
    Ok(())
}
