mod continuous;
pub(super) mod rolling;

use super::*;
use crate::format::Clock;

const CHARTS_PAGE_SIZE: Size<Pixels> = size(px(2200.0), px(1440.0));
const WIDE_CHARTS_PAGE_SIZE: Size<Pixels> = size(px(3200.0), px(1440.0));

#[test]
fn the_recorded_winner_can_have_a_negative_net_worth_lead_at_victory() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let Some(replay) = corpus.selected_demo(MatchId(139_906_674))? else {
        return Ok(());
    };
    let prepared = shared_replay(&replay)?.replay;
    let winner = prepared.winner.ok_or("missing recorded winner")?;
    assert_eq!(
        prepared
            .difference(&Selection::default(), Statistic::NetWorth, winner)
            .value_at(prepared.time.victory),
        Some(-66_889)
    );
    assert!(prepared.time_marks.len() >= 6);
    for (index, &(tick, minute)) in prepared.time_marks.iter().enumerate() {
        assert_eq!(minute, u64::try_from(index)? * 5);
        let label = format!("{minute}:00");
        assert_eq!(Clock(prepared.elapsed_seconds(tick)).to_string(), label);
        if tick > prepared.time.start {
            assert_ne!(
                Clock(prepared.elapsed_seconds(GameTick(tick.0 - 1))).to_string(),
                label
            );
        }
    }
    Ok(())
}

fn charts(
    visual: &mut VisualTestContext,
) -> TestResult<(gpui::Bounds<Pixels>, gpui::Bounds<Pixels>)> {
    Ok((
        bounds(visual, "trend-chart")?,
        bounds(visual, "difference-chart")?,
    ))
}

#[test]
fn both_charts_share_one_frame_axis_and_event_markers() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let visual = &mut page.visual;
    assert!(visual.debug_bounds("hero-lineup").is_some());
    assert!(visual.debug_bounds("match-events-heading").is_some());
    let (metric, lead) = charts(visual)?;
    let picker = bounds(visual, "trend-picker")?;
    check_empty_picker(visual, &mut page.cx, "trend-picker")?;
    assert!(picker.bottom() < metric.top());
    let period = bounds(visual, "trend-picker-period")?;
    assert!(picker.right() < period.left());
    assert!((period.right() - metric.right()).abs() <= px(1.));
    for plot in ["trend-chart", "difference-chart"] {
        check_chart_axis(visual, plot)?;
    }
    assert!(visual.debug_bounds("trend-event-49034").is_some());
    for id in [
        "trend-event-109256",
        "difference-event-109256",
        "timeline-event-109256",
    ] {
        assert!(visual.debug_bounds(id).is_some(), "{id}");
    }
    assert_eq!(metric.left(), lead.left());
    assert_eq!(metric.size, lead.size);
    assert!(
        metric.inset(crate::theme::border::HAIRLINE).size.height
            > crate::theme::size::MIN_PLOT_HEIGHT
    );
    check_chart_times(visual, &page.prepared, metric, lead)?;
    page.cx
        .simulate_window_resize(page.window, size(CHARTS_PAGE_SIZE.width, px(640.)));
    page.cx.refresh()?;
    let (shorter, difference) = charts(visual)?;
    assert_eq!(shorter.size, difference.size);
    assert_eq!(shorter.size.width, metric.size.width);
    assert_eq!(
        shorter.inset(crate::theme::border::HAIRLINE).size.height,
        crate::theme::size::MIN_PLOT_HEIGHT
    );
    check_chart_times(visual, &page.prepared, shorter, difference)
}

#[test]
fn guardian_markers_and_chart_readouts_follow_the_cursor() -> TestResult {
    for page_size in [CHARTS_PAGE_SIZE, WIDE_CHARTS_PAGE_SIZE] {
        let Some(mut page) = ReplayPage::open(page_size)? else {
            return Ok(());
        };
        let (metric, lead) = charts(&mut page.visual)?;
        check_chart_readouts(&mut page, metric, lead)?;
        check_guardian_markers(
            &mut page.visual,
            &mut page.cx,
            &page.dashboard,
            &page.prepared,
        )?;
    }
    Ok(())
}

#[test]
fn both_readouts_and_cursors_move_on_tick_changes_without_a_window_refresh() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let (trend, difference) = charts(&mut page.visual)?;
    let time = page.prepared.time;
    for tick in [time.tick_at_fraction(0.25), time.tick_at_fraction(0.75)] {
        page.visual.update(|window, cx| {
            page.dashboard
                .update(cx, |view, cx| view.pin_tick(tick, cx));
            window.draw(cx).clear(cx);
        });
        assert_eq!(page.displayed(), tick);
        for (plot, id) in [
            (trend, "trend-chart-readout"),
            (difference, "difference-chart-readout"),
        ] {
            let axes = event_overlay::time_bounds(plot.inset(crate::theme::border::HAIRLINE));
            let x = event_overlay::tick_x(tick, time, axes);
            check_cursor(&mut page.visual, plot, x)?;
            let chip = bounds(&mut page.visual, id)?;
            assert!(plot.contains(&chip.center()));
            assert_eq!(chip.center().x < plot.center().x, x < plot.center().x);
        }
    }
    Ok(())
}

#[test]
fn every_visible_playback_label_previews_and_commits_its_exact_tick() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let time = page.prepared.time;
    let mut checked_late_mark = false;
    let modifiers = Modifiers::default();
    for dimensions in [CHARTS_PAGE_SIZE, crate::theme::size::MIN_WINDOW] {
        page.cx.simulate_window_resize(page.window, dimensions);
        page.cx.refresh()?;
        let first = bounds(&mut page.visual, "timeline-time-start")?;
        let last = bounds(&mut page.visual, "timeline-time-end")?;
        let seek = bounds(&mut page.visual, "replay-seek")?;
        let mut targets = vec![(first, time.start), (last, time.victory)];
        let labels = page
            .visual
            .update(|window, _| gpui_kit::base::test_support::texts(window));
        for label in labels {
            let center = label.bounds().center();
            if !label.visible()
                || !seek.contains(&center)
                || center.y < first.top()
                || first.contains(&center)
                || last.contains(&center)
            {
                continue;
            }
            let &(tick, minute) = page
                .prepared
                .time_marks
                .iter()
                .find(|(_, minute)| Clock(*minute * 60).to_string() == label.text())
                .ok_or_else(|| format!("unexpected time label {}", label.text()))?;
            checked_late_mark |= minute > 30;
            targets.push((label.bounds(), tick));
        }
        assert!(targets.len() > 2);
        for (label, expected) in targets {
            let x = if expected == time.victory {
                label.left() + px(2.)
            } else {
                label.right() - px(2.)
            };
            let hit = point(x, label.center().y);
            page.visual.simulate_mouse_move(hit, None, modifiers);
            page.cx.refresh()?;
            assert_eq!(page.displayed(), expected, "hover at {hit:?}");
            page.visual.simulate_click(hit, modifiers);
            page.visual
                .simulate_mouse_move(point(px(1.), px(1.)), None, modifiers);
            page.cx.refresh()?;
            assert_eq!(page.displayed(), expected, "click at {hit:?}");
        }
        let rail = bounds(&mut page.visual, "replay-seek-rail")?;
        page.visual.simulate_click(rail.center(), modifiers);
        page.visual
            .simulate_mouse_move(point(px(1.), px(1.)), None, modifiers);
        page.cx.refresh()?;
        assert_eq!(page.displayed(), time.tick_at_fraction(0.5));
    }
    assert!(checked_late_mark, "expected a mark beyond thirty minutes");
    Ok(())
}

#[test]
fn linked_plots_keep_the_pinned_tick_until_a_playback_command() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let time = page.prepared.time;
    let (metric, lead) = charts(&mut page.visual)?;
    let modifiers = Modifiers::default();
    page.visual
        .simulate_mouse_move(metric.center(), None, modifiers);
    page.cx.refresh()?;
    assert_eq!(page.displayed(), time.tick_at_fraction(0.5));
    for plot in [metric, lead] {
        check_cursor(&mut page.visual, plot, plot.center().x)?;
    }
    page.visual.update(|window, _| {
        let scale = window.scale_factor();
        let amber = crate::theme::color::team(MatchTeam::Amber).accent;
        assert!(
            window.painted_quads().iter().any(|quad| {
                quad.background.as_solid() == Some(amber)
                    && quad.bounds.size == size(px(12.), px(12.)).scale(scale)
                    && (quad.bounds.center().x.0 - metric.center().x.scale(scale).0).abs() <= scale
                    && metric.scale(scale).contains(&quad.bounds.center())
                    && quad.corner_radii.top_left == px(6.).scale(scale)
            }),
            "hover must paint the solid Amber Hand circle on the metric curve"
        );
    });
    let first = bounds(&mut page.visual, "trend-event-160151")?;
    let second = bounds(&mut page.visual, "trend-event-160164")?;
    assert_eq!(first.center().x, second.center().x);
    assert_eq!(first.bottom(), second.top());
    page.visual.simulate_click(second.center(), modifiers);
    page.visual
        .simulate_mouse_move(point(px(1.0), px(1.0)), None, modifiers);
    page.cx.refresh()?;
    assert_eq!(page.displayed(), GameTick(160_164));
    let plot = event_overlay::time_bounds(lead.inset(px(1.0)));
    let quarter = point(plot.left() + plot.size.width * 0.25, lead.center().y);
    page.visual.simulate_mouse_move(quarter, None, modifiers);
    page.cx.refresh()?;
    assert_eq!(page.displayed(), time.tick_at_fraction(0.25));
    page.visual.simulate_click(quarter, modifiers);
    page.visual
        .simulate_mouse_move(point(px(1.0), px(1.0)), None, modifiers);
    page.cx.refresh()?;
    assert_eq!(page.displayed(), time.tick_at_fraction(0.25));
    page.visual
        .simulate_keystrokes("home shift-right end escape");
    page.cx.refresh()?;
    let pinned = time.tick_at_fraction(0.25);
    assert_eq!(page.displayed(), pinned);
    page.visual.simulate_keystrokes("right");
    page.cx.refresh()?;
    let skip = i64::from(time.ticks_for_seconds(crate::shortcuts::SKIP_SECONDS));
    assert_eq!(page.displayed(), time.step(pinned, skip));
    Ok(())
}

#[test]
fn the_playback_guide_and_transport_tooltips_follow_playback() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    check_playback_guide(&mut page.visual, &mut page.cx, &page.dashboard)?;
    let buttons = [("replay-rewind", true), ("replay-fast-forward", true)];
    check_hover_tooltips(&mut page.cx, &mut page.visual, &buttons)
}

#[test]
fn crowded_event_markers_stack_in_a_narrow_window() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(680.), px(3200.)))? else {
        return Ok(());
    };
    check_crowded_markers(&mut page.visual)?;
    assert_eq!(page.displayed(), page.prepared.time.victory);
    Ok(())
}

fn check_playback_guide(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    dashboard: &Entity<Dashboard>,
) -> TestResult {
    let marker = visual
        .debug_bounds("timeline-event-22349")
        .ok_or("no playback marker")?;
    let modifiers = Modifiers::default();
    visual.simulate_click(marker.center() + point(px(3.), px(0.)), modifiers);
    visual.simulate_mouse_move(point(px(1.), px(1.)), None, modifiers);
    cx.refresh()?;
    assert_eq!(
        cx.read(|app| dashboard.read(app).displayed_tick()),
        GameTick(22_349)
    );

    let rail = visual
        .debug_bounds("replay-seek-rail")
        .ok_or("no playback rail")?;
    let progress = visual
        .debug_bounds("replay-seek-progress")
        .ok_or("no playback progress")?;
    let handle = visual
        .debug_bounds("replay-seek-handle")
        .ok_or("no playback handle")?;
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let quads = window.painted_quads();
        let dot_size = size(px(2.), px(2.)).scale(scale);
        let dots = quads.iter().enumerate().filter(|(_, quad)| {
            let bounds = quad.bounds;
            bounds.size == dot_size
                && (bounds.center().x.0 - marker.center().x.scale(scale).0).abs() <= scale
                && bounds.top() >= marker.bottom().scale(scale)
                && bounds.bottom() <= rail.center().y.scale(scale)
        });
        let mut dot_bounds = Vec::new();
        for (_, quad) in dots.clone() {
            if !dot_bounds.contains(&quad.bounds) {
                dot_bounds.push(quad.bounds);
            }
        }
        assert_eq!(dot_bounds.len(), 3);
        let (dot_index, dot) = dots
            .max_by_key(|(_, quad)| quad.bounds.bottom())
            .expect("last guide dot");
        for foreground in [rail, progress, handle] {
            let bounds = window.pixel_snap_bounds(foreground).scale(scale);
            let index = quads
                .iter()
                .position(|quad| quad.bounds == bounds)
                .expect("painted timeline element");
            assert!(
                dot.bounds.intersects(&bounds),
                "guide must cross {foreground:?}"
            );
            assert!(dot_index < index, "guide must paint behind {foreground:?}");
        }
    });
    Ok(())
}

fn check_crowded_markers(visual: &mut VisualTestContext) -> TestResult {
    for (a, b) in [
        ("trend-event-22349", "trend-event-27261"),
        ("difference-event-22349", "difference-event-27261"),
    ] {
        let first = visual.debug_bounds(a).ok_or(a)?;
        let second = visual.debug_bounds(b).ok_or(b)?;
        assert_eq!(first.center().x, second.center().x);
        assert_eq!(first.bottom(), second.top());
    }
    assert!(visual.debug_bounds("timeline-overflow").is_none());
    assert!(visual.debug_bounds("difference-overflow").is_some());
    assert!(visual.debug_bounds("trend-overflow").is_some());
    Ok(())
}

fn check_guardian_markers(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    dashboard: &Entity<Dashboard>,
    prepared: &PreparedReplay,
) -> TestResult {
    let first = GameTick(22_349);
    let second = GameTick(27_261);
    assert_eq!(Clock(prepared.elapsed_seconds(first)).to_string(), "5:49");
    assert_eq!(Clock(prepared.elapsed_seconds(second)).to_string(), "7:05");
    for (plot, first_id, second_id) in [
        ("trend-chart", "trend-event-22349", "trend-event-27261"),
        (
            "difference-chart",
            "difference-event-22349",
            "difference-event-27261",
        ),
    ] {
        let bounds = visual.debug_bounds(plot).ok_or(plot)?;
        let axis = event_overlay::time_bounds(bounds.inset(px(1.)));
        let left = visual.debug_bounds(first_id).ok_or(first_id)?;
        let right = visual.debug_bounds(second_id).ok_or(second_id)?;
        visual.update(|window, _| {
            let scale = window.scale_factor();
            let badge = left.scale(scale);
            let side = px(12.).scale(scale);
            let sapphire = crate::theme::color::team(MatchTeam::Sapphire).accent;
            assert!(
                scene_paints(window.rendered_scene()).iter().any(|path| {
                    path.color.as_solid() == Some(sapphire)
                        && badge.contains(&path.bounds.center())
                        && (path.bounds.size.width - side).0.abs() < 0.1
                        && (path.bounds.size.height - side).0.abs() < 0.1
                }),
                "the Sapphire Guardian must paint a 12 px triangle inside its seek target"
            );
        });
        let first_x = event_overlay::tick_x(first, prepared.time, axis);
        let second_x = event_overlay::tick_x(second, prepared.time, axis);
        let grouped = second_x - first_x < crate::theme::replay_icon::TIMELINE + px(4.);
        if grouped {
            assert_eq!(left.bottom(), right.top());
            assert_eq!(left.center().x, right.center().x);
        } else {
            assert_eq!(left.top(), right.top());
            assert!(left.right() <= right.left());
        }
        let second_anchor = if grouped { first_x } else { second_x };
        for (tick, badge, x) in [(first, left, first_x), (second, right, second_anchor)] {
            assert!((badge.center().x - x).abs() <= px(1.));
            visual.simulate_click(badge.center(), Modifiers::default());
            visual.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::default());
            cx.refresh()?;
            assert_eq!(cx.read(|app| dashboard.read(app).displayed_tick()), tick);
            check_cursor(
                visual,
                bounds,
                event_overlay::tick_x(tick, prepared.time, axis),
            )?;
        }
    }
    Ok(())
}

fn check_cursor(
    visual: &mut VisualTestContext,
    plot: gpui::Bounds<Pixels>,
    x: Pixels,
) -> TestResult {
    let color = player_presentation::painted_fill(visual, "replay-seek-progress")?;
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let area = plot.inset(crate::theme::border::HAIRLINE).scale(scale);
        let width = window.pixel_snap(px(1.)).scale(scale);
        let line = window
            .rendered_scene()
            .quads
            .iter()
            .find(|quad| {
                quad.background.as_solid() == Some(color)
                    && quad.bounds.size.width == width
                    && quad.bounds.top() == area.top()
                    && quad.bounds.bottom() == area.bottom()
            })
            .expect("solid cursor spanning the plot");
        assert!((line.bounds.center().x.0 - x.scale(scale).0).abs() <= 0.5);
    });
    Ok(())
}

fn check_chart_readouts(
    page: &mut ReplayPage,
    metric: gpui::Bounds<Pixels>,
    lead: gpui::Bounds<Pixels>,
) -> TestResult {
    let ReplayPage {
        visual,
        cx,
        dashboard,
        ..
    } = page;
    let plots = [
        (metric, "trend-chart-readout"),
        (lead, "difference-chart-readout"),
    ];
    let initial = [bounds(visual, plots[0].1)?, bounds(visual, plots[1].1)?];
    for (plot, _) in plots {
        let axis = event_overlay::time_bounds(plot.inset(crate::theme::border::HAIRLINE));
        for x in [axis.right(), axis.left()] {
            visual.simulate_mouse_move(point(x, axis.center().y), None, Modifiers::default());
            cx.refresh()?;
            for (chart, id) in plots {
                let badge = bounds(visual, id)?;
                assert!(badge.size.width > px(0.) && badge.size.height > px(0.));
                assert_eq!(chart.intersect(&badge), badge);
                if x == axis.left() {
                    assert!(badge.right() < chart.center().x);
                } else {
                    assert!(badge.left() > chart.center().x);
                }
            }
        }
    }
    visual.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::default());
    cx.refresh()?;
    for ((chart, id), original) in plots.into_iter().zip(initial) {
        assert!(original.left() > chart.center().x);
        assert_eq!(bounds(visual, id)?, original);
    }
    for playing in [true, false] {
        click(visual, "replay-play-pause")?;
        cx.refresh()?;
        assert_eq!(cx.read(|app| dashboard.read(app).is_playing()), playing);
        for (chart, id) in plots {
            assert!(bounds(visual, id)?.right() < chart.center().x);
        }
    }
    Ok(())
}

fn check_chart_times(
    visual: &mut VisualTestContext,
    prepared: &PreparedReplay,
    metric: gpui::Bounds<Pixels>,
    lead: gpui::Bounds<Pixels>,
) -> TestResult {
    for (start, end) in [
        ("timeline-time-start", "timeline-time-end"),
        ("trend-chart-time-start", "trend-chart-time-end"),
        ("difference-chart-time-start", "difference-chart-time-end"),
    ] {
        let first = visual.debug_bounds(start).ok_or(start)?;
        let last = visual.debug_bounds(end).ok_or(end)?;
        assert!(first.right() < last.left());
    }
    let time = prepared.time;
    let (five_minutes, _) = prepared.time_marks.get(1).ok_or("no five-minute label")?;
    for (label, marker, chart) in [
        ("trend-chart-time-5", "trend-event-3", metric),
        ("difference-chart-time-5", "difference-event-3", lead),
    ] {
        let plot = event_overlay::time_bounds(chart.inset(px(1.0)));
        let label = visual
            .debug_bounds(label)
            .ok_or_else(|| format!("missing {label}, chart width {:?}", chart.size.width))?;
        assert!(label.top() >= chart.bottom());
        assert!(
            (label.center().x - event_overlay::tick_x(*five_minutes, time, plot)).abs() <= px(1.0)
        );
        let badge = visual
            .debug_bounds(marker)
            .ok_or("missing chart event badge")?;
        assert!(
            (badge.center().x - event_overlay::tick_x(GameTick(3), time, plot)).abs() <= px(1.0)
        );
        assert!(badge.top() > plot.top() + px(1.0) && badge.bottom() <= chart.bottom());
    }
    Ok(())
}

fn check_chart_axis(visual: &mut VisualTestContext, plot: &'static str) -> TestResult {
    let chart = visual.debug_bounds(plot).ok_or(plot)?;
    let card = visual
        .debug_bounds(match plot {
            "trend-chart" => "trend-chart-card",
            _ => "difference-chart-card",
        })
        .ok_or("missing chart card")?;
    let labels = match plot {
        "trend-chart" => ["trend-chart-y-0", "trend-chart-y-1", "trend-chart-y-2"],
        _ => [
            "difference-chart-y-0",
            "difference-chart-y-1",
            "difference-chart-y-2",
        ],
    };
    let first = visual.debug_bounds(labels[0]).ok_or(labels[0])?;
    assert!((first.top() - chart.top()).abs() <= px(1.));
    let content_edge = card.left() + crate::test_support::card_content_inset(visual);

    for label in labels {
        let label = visual.debug_bounds(label).ok_or(label)?;
        assert_eq!(label.left(), content_edge);
        assert!(label.right() <= chart.left());
    }
    assert!(chart.left() > content_edge);
    let (zero, grid) = visual.update(|window, cx| {
        let theme = gpui_kit::component::ActiveTheme::theme(cx);
        let area = window.pixel_snap_bounds(chart).scale(window.scale_factor());
        let quads = window.painted_quads();
        let lines = |color| {
            quads
                .iter()
                .filter(|quad| {
                    quad.background.as_solid() == Some(color) && area.contains(&quad.bounds.origin)
                })
                .count()
        };
        (lines(theme.input), lines(theme.border))
    });
    assert_eq!(zero, 1, "{plot} zero line");
    assert!(grid >= 2, "{plot} grid lines");
    Ok(())
}

#[test]
fn the_playback_row_reads_paused_while_the_match_clock_is_paused() -> TestResult {
    let mut demos = Corpus::open_workspace()?.present_demos(DemoSelection::Tracked)?;
    demos.sort_by_key(|demo| demo.manifest_entry.size_bytes);
    let mut paused_demo = None;
    for demo in demos {
        if !soular_match_summary::MatchSummary::read(&demo.path)?
            .match_pauses
            .is_empty()
        {
            paused_demo = Some(demo);
            break;
        }
    }
    let Some(demo) = paused_demo else {
        return Ok(());
    };
    let loaded = shared_replay(&demo)?;
    let prepared = Arc::clone(&loaded.replay);
    let time = prepared.time;
    let paused = (time.start.0..=time.victory.0)
        .map(GameTick)
        .find(|&tick| prepared.is_paused_at(tick))
        .ok_or("Valve lists a pause the clock does not have")?;
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    cx.simulate_window_resize(window, CHARTS_PAGE_SIZE);
    show_replay(&mut cx, &view, loaded)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for (tick, is_paused) in [(paused, true), (time.start, false)] {
        view.update(&mut cx, |view, cx| view.pin_tick(tick, cx))?;
        cx.refresh()?;
        assert_eq!(
            visual.debug_bounds("match-clock-paused").is_some(),
            is_paused,
            "{tick}"
        );
        let clock = visual
            .debug_bounds("match-clock")
            .ok_or("missing match clock")?;
        for child in ["match-clock-time", "match-clock-paused"] {
            if let Some(line) = visual.debug_bounds(child) {
                assert!(
                    line.top() >= clock.top() && line.bottom() <= clock.bottom(),
                    "{child} {line:?} outside {clock:?}"
                );
            }
        }
        let seek = visual
            .debug_bounds("replay-seek")
            .ok_or("missing seek slider")?;
        let label = visual
            .debug_bounds("timeline-time-start")
            .ok_or("missing start time")?;
        assert!(label.bottom() <= seek.bottom(), "{label:?} below {seek:?}");
    }
    Ok(())
}
