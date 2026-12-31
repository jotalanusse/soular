use gpui_kit::component::select::SelectItem as _;

use super::*;
use crate::format::Clock;
use crate::replay::transcript::EventType;
use crate::theme::size::{OBJECTIVE_ARTWORK, PORTRAIT, TEAM_SYMBOL};

fn check_event_row(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    selector: &'static str,
) -> TestResult {
    use gpui_kit::component::tooltip::Tooltip;
    use std::time::Duration;

    let _observation = cx.update(|app| {
        app.observe_new::<Tooltip>(|_, _, _| panic!("hovering a match event opened a tooltip"))
    });
    let row = visual.debug_bounds(selector).ok_or(selector)?;
    let list = visual
        .debug_bounds("transcript-scroll")
        .ok_or("missing event list")?;
    assert_eq!(
        list.right() - row.right(),
        gpui_kit::component::scroll::Scrollbar::width()
    );
    visual.simulate_mouse_move(row.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    Ok(())
}

#[test]
fn the_match_win_seeks_to_victory_and_can_be_hidden() -> TestResult {
    for window in [crate::theme::size::MIN_WINDOW, size(px(1920.), px(900.))] {
        let Some(mut page) = ReplayPage::open(window)? else {
            return Ok(());
        };
        let tick = page.prepared.time.victory;
        let row = crate::test_support::selector(format!("transcript-victory-{}", tick.0));
        let marker =
            crate::test_support::selector(format!("transcript-team-marker-victory-{}", tick.0));
        center_page_on(&mut page.cx, &mut page.visual, row)?;
        let list = bounds(&mut page.visual, "transcript-scroll")?;
        let button = bounds(&mut page.visual, row)?;
        let team = bounds(&mut page.visual, marker)?;
        assert!(list.contains(&button.center()));
        assert!(button.contains(&team.center()));
        assert_eq!(team.size, size(TEAM_SYMBOL, TEAM_SYMBOL));

        let before = GameTick(tick.0 - 1);
        page.dashboard
            .update(&mut page.cx, |view, cx| view.pin_tick(before, cx));
        page.cx.refresh()?;
        assert_eq!(page.displayed(), before);
        click(&mut page.visual, row)?;
        page.cx.refresh()?;
        assert_eq!(page.displayed(), tick);

        center_page_on(&mut page.cx, &mut page.visual, "transcript-filter-trigger")?;
        click(&mut page.visual, "transcript-filter-trigger")?;
        page.cx.refresh()?;
        page.visual.simulate_input("Match wins");
        page.cx.refresh()?;
        page.visual.simulate_keystrokes("enter escape");
        page.cx.refresh()?;
        assert!(page.visual.debug_bounds(row).is_none());
        assert!(page.visual.debug_bounds("transcript-scroll").is_some());
        assert_eq!(page.displayed(), tick);
    }
    Ok(())
}

#[test]
fn a_soul_bag_pickup_displays_the_currency_glyph_in_the_target_slot() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(960.), px(3200.)))? else {
        return Ok(());
    };
    let tick = page
        .prepared
        .transcript
        .iter()
        .copied()
        .find(|event| EventType::from(*event) == EventType::SoulBag)
        .ok_or("missing soul bag pickup")?
        .tick();
    page.dashboard
        .update(&mut page.cx, |dashboard, cx| dashboard.pin_tick(tick, cx));
    page.cx.refresh()?;
    assert_eq!(
        page.visual
            .debug_bounds("transcript-objective-Souls")
            .ok_or("missing Souls glyph")?
            .size,
        size(OBJECTIVE_ARTWORK, OBJECTIVE_ARTWORK)
    );
    Ok(())
}

#[test]
fn transcript_rows_seek_to_exact_ticks_and_keep_future_events_visible() -> TestResult {
    let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    cx.simulate_window_resize(window, size(px(960.0), px(3200.0)));
    show_replay(&mut cx, &view, shared_replay(&replay)?)?;
    let (dashboard, start, first_tick, next_tick) = cx.read(|app| -> TestResult<_> {
        let view = view.read(app);
        let prepared = &view.opened.as_ref().ok_or("no replay")?.replay;
        Ok((
            view.dashboard.clone().ok_or("no dashboard")?,
            prepared.time.start,
            prepared.transcript[0].tick(),
            prepared.transcript[1].tick(),
        ))
    })?;
    dashboard.update(&mut cx, |dashboard, cx| {
        dashboard.pin_tick(start, cx);
    });
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(visual.debug_bounds("replay-playback-card").is_some());
    assert!(visual.debug_bounds("match-events-card").is_some());
    check_empty_picker(&mut visual, &mut cx, "transcript-filter-trigger")?;
    check_event_row(&mut visual, &mut cx, "transcript-event-1")?;
    for (row, tick) in [
        ("transcript-event-1", next_tick),
        ("transcript-event-0", first_tick),
    ] {
        let row = visual.debug_bounds(row).ok_or(row)?;
        visual.simulate_click(row.center(), Modifiers::default());
        cx.refresh()?;
        assert_eq!(cx.read(|app| dashboard.read(app).displayed_tick()), tick);
    }
    check_structure_seeks(&mut cx, &mut visual, &dashboard)?;
    check_rejuvenator_seeks(&mut cx, &mut visual, &dashboard, &view)?;
    for (tick, icon, side) in [
        (
            19_284,
            "transcript-objective-SurvivalBuff",
            OBJECTIVE_ARTWORK,
        ),
        (109_768, "transcript-objective-RejuvenatorCrystal", PORTRAIT),
        (50_399, "transcript-objective-Rift", OBJECTIVE_ARTWORK),
    ] {
        dashboard.update(&mut cx, |dashboard, cx| {
            dashboard.pin_tick(GameTick(tick), cx);
        });
        cx.refresh()?;
        assert_eq!(
            visual.debug_bounds(icon).ok_or(icon)?.size,
            size(side, side)
        );
    }
    dashboard.update(&mut cx, |dashboard, cx| {
        dashboard.pin_tick(GameTick(50_399), cx);
    });
    cx.refresh()?;
    let rift_row = "transcript-rift-50399";
    assert!(visual.debug_bounds(rift_row).is_some());
    check_rift_row(&mut visual, gpui::Axis::Horizontal)?;
    cx.simulate_window_resize(window, size(px(500.0), px(3200.0)));
    cx.refresh()?;
    check_rift_row(&mut visual, gpui::Axis::Horizontal)?;
    cx.simulate_window_resize(window, size(px(260.), px(3200.)));
    cx.refresh()?;
    check_rift_row(&mut visual, gpui::Axis::Vertical)?;
    check_event_row(&mut visual, &mut cx, rift_row)?;
    cx.simulate_window_resize(window, size(px(960.0), px(3200.0)));
    cx.refresh()?;
    click(&mut visual, "transcript-filter-trigger")?;
    cx.refresh()?;
    visual.simulate_input("Rifts");
    cx.refresh()?;
    visual.simulate_keystrokes("enter escape");
    cx.refresh()?;
    assert!(visual.debug_bounds(rift_row).is_none());
    Ok(())
}

fn check_structure_seeks(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    dashboard: &Entity<Dashboard>,
) -> TestResult {
    for (tick, actor, target, side) in [
        (
            22_349,
            "transcript-team-marker-structure-22349",
            "transcript-target-symbol-structure-22349",
            px(16.),
        ),
        (
            53_069,
            "transcript-team-marker-structure-53069",
            "transcript-target-symbol-structure-53069",
            px(16.),
        ),
        (
            117_362,
            "transcript-team-marker-structure-117362",
            "transcript-target-symbol-structure-117362",
            px(16.),
        ),
        (
            163_251,
            "transcript-team-marker-structure-163251",
            "transcript-target-symbol-structure-163251",
            px(16.),
        ),
        (
            205_760,
            "transcript-team-marker-structure-205760",
            "transcript-target-symbol-structure-205760",
            OBJECTIVE_ARTWORK,
        ),
        (
            231_434,
            "transcript-team-marker-structure-231434",
            "transcript-target-symbol-structure-231434",
            OBJECTIVE_ARTWORK,
        ),
    ] {
        dashboard.update(cx, |view, cx| {
            view.pin_tick(GameTick(tick - 1), cx);
        });
        cx.refresh()?;
        let team = visual.debug_bounds(actor).ok_or(actor)?;
        let structure = visual.debug_bounds(target).ok_or(target)?;
        assert_eq!(team.size, size(TEAM_SYMBOL, TEAM_SYMBOL));
        assert_eq!(structure.size, size(side, side));
        click(visual, target)?;
        cx.refresh()?;
        assert_eq!(
            cx.read(|app| dashboard.read(app).displayed_tick()),
            GameTick(tick)
        );
    }
    Ok(())
}

fn check_rejuvenator_seeks(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    dashboard: &Entity<Dashboard>,
    replay: &Entity<ReplayView>,
) -> TestResult {
    dashboard.update(cx, |view, cx| view.pin_tick(GameTick(109_255), cx));
    cx.refresh()?;
    click(visual, "transcript-rejuvenator-109256")?;
    cx.refresh()?;
    assert_eq!(
        cx.read(|app| dashboard.read(app).displayed_tick()),
        GameTick(109_256)
    );

    dashboard.update(cx, |view, cx| view.pin_tick(GameTick(109_768), cx));
    cx.refresh()?;
    for (tick, selector) in [
        (109_768, "transcript-rejuvenator-109768"),
        (109_781, "transcript-rejuvenator-109781"),
        (109_786, "transcript-rejuvenator-109786"),
    ] {
        let tick = GameTick(tick);
        cx.read(|app| -> TestResult {
            let prepared = &replay
                .read(app)
                .opened
                .as_ref()
                .ok_or("missing replay")?
                .replay;
            assert_eq!(Clock(prepared.elapsed_seconds(tick)).to_string(), "27:41");
            Ok(())
        })?;
        let bounds = visual
            .debug_bounds(selector)
            .ok_or("missing Rejuvenator row")?;
        visual.simulate_click(bounds.center(), Modifiers::default());
        cx.refresh()?;
        assert_eq!(cx.read(|app| dashboard.read(app).displayed_tick()), tick);
    }
    Ok(())
}

#[test]
fn an_empty_event_filter_says_no_events_match() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(960.0), px(3200.0)))? else {
        return Ok(());
    };
    assert!(page.visual.debug_bounds("transcript-empty").is_none());
    for event_type in EventType::ALL {
        click(&mut page.visual, "transcript-filter-trigger")?;
        page.cx.refresh()?;
        page.visual.simulate_input(&event_type.title());
        page.cx.refresh()?;
        page.visual.simulate_keystrokes("enter escape");
        page.cx.refresh()?;
    }
    assert!(page.visual.debug_bounds("transcript-empty").is_some());
    Ok(())
}
