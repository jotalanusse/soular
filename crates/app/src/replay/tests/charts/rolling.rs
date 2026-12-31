use std::rc::Rc;

use super::*;
use crate::replay::charts::Plot;
use crate::replay::model::statistics::{Attribution, Measurement, Period};
use crate::test_support::selector;

pub(in crate::replay::tests) fn check_windows(replay: &PreparedReplay) {
    let mut ticks = vec![
        replay.time.start,
        GameTick(replay.time.start.0.midpoint(replay.time.victory.0)),
        replay.time.victory,
    ];
    for pause in replay.clock().pauses() {
        ticks.push(pause.start);
        if let Some(resume) = pause.resume {
            ticks.extend([
                GameTick(resume.0 - 1),
                resume,
                replay.time.clamp(GameTick(resume.0.saturating_add(1))),
            ]);
        }
    }
    for period in Period::ALL {
        let Some(secs) = period.seconds() else {
            continue;
        };
        let query = Measurement::new(Statistic::NetWorth, period);
        let plot = Plot::trend(replay, &Selection::default(), query);
        for team in MatchTeam::ALL {
            assert_eq!(
                plot.trend_value_at(team, replay.time.start),
                Some(0),
                "opening change for {team:?}"
            );
        }
        let mut samples = ticks.clone();
        let time = |i| replay.clock().game_time_at(GameTick(i));
        let full = time(replay.time.start.0) + f32::from(secs);
        samples.push(replay.time.clamp(GameTick(
            replay.time.start.0 + replay.time.ticks_for_seconds(15),
        )));
        if let Some(first) =
            (replay.time.start.0..=replay.time.victory.0).find(|&i| time(i) >= full)
        {
            samples.extend([
                GameTick(first - 1),
                GameTick(first),
                replay.time.clamp(GameTick(first + 1)),
            ]);
        }
        for tick in samples {
            for team in MatchTeam::ALL {
                let scope = Scope::Team(team);
                let expected = change(replay, scope, query.statistic, tick, secs);
                assert_eq!(
                    plot.trend_value_at(team, tick),
                    expected,
                    "{tick}, {secs} s, {team:?}"
                );
                assert_eq!(query.value_at(replay, scope, tick), expected);
            }
        }
    }
}

fn choose(page: &mut ReplayPage, id: &'static str, keys: &str) -> TestResult {
    click(&mut page.visual, id)?;
    page.cx.refresh()?;
    page.visual.simulate_keystrokes(keys);
    page.cx.refresh()?;
    Ok(())
}

fn start_at(replay: &PreparedReplay, end: GameTick, seconds: u16) -> GameTick {
    let time = |tick| replay.clock().game_time_at(GameTick(tick));
    let target = time(end.0) - f32::from(seconds);
    let mut low = replay.time.start.0;
    let mut high = end.0;
    if time(low) > target {
        return replay.time.start;
    }
    while low < high {
        let middle = high - (high - low) / 2;
        if time(middle) <= target {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    GameTick(low)
}

fn change(
    replay: &PreparedReplay,
    scope: Scope,
    statistic: Statistic,
    tick: GameTick,
    seconds: u16,
) -> Option<i64> {
    let values = replay.statistics.series(scope, statistic);
    let earlier = start_at(replay, tick, seconds);
    values
        .value_at(tick)?
        .checked_signed_diff(values.value_at(earlier)?)
}

#[test]
fn both_charts_and_lane_rows_have_independent_windows_and_preserve_the_cursor() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let tick = GameTick(90_000);
    page.dashboard
        .update(&mut page.cx, |view, cx| view.pin_tick(tick, cx));
    page.cx.refresh()?;
    choose(&mut page, "trend-picker-period", "down down enter")?;
    let replay = page.prepared.clone();
    let reference = replay.winner.ok_or("missing winner")?;
    let gain = |team, seconds| {
        change(
            &replay,
            Scope::Team(team),
            Statistic::NetWorth,
            tick,
            seconds,
        )
    };
    let recent = gain(reference, 60).ok_or("no team gain")?;
    let other = gain(reference.opponent(), 60).ok_or("no opposing gain")?;
    assert_ne!(Some(recent), gain(reference, 30));
    assert_eq!(
        page.cx
            .read(|app| page.dashboard.read(app).trend_value(reference)),
        Some(recent)
    );
    choose(&mut page, "difference-picker-period", "down down enter")?;
    choose(&mut page, "trend-picker-period", "up enter")?;
    assert_eq!(page.displayed(), tick);
    page.cx.read(|app| {
        let dashboard = page.dashboard.read(app);
        assert_eq!(dashboard.trend_value(reference), gain(reference, 30));
        assert_eq!(dashboard.difference_value(), Some(recent - other));
    });
    check_controls(&mut page.visual)?;
    page.cx
        .simulate_window_resize(page.window, size(px(960.), px(2000.)));
    page.cx.refresh()?;
    check_controls(&mut page.visual)?;
    click(&mut page.visual, "replay-tab-Comparison")?;
    page.cx.refresh()?;
    choose(
        &mut page,
        "lane-comparison-metric-period",
        "down down enter",
    )?;
    let slot = LobbyPlayerSlot(9);
    let player = |page: &ReplayPage| {
        page.cx
            .read(|app| page.dashboard.read(app).lane_comparison_value(slot, app))
    };
    assert_eq!(
        player(&page),
        change(&replay, Scope::Player(slot), Statistic::NetWorth, tick, 60)
    );
    choose(&mut page, "lane-comparison-metric-period", "up enter")?;
    assert_eq!(
        player(&page),
        change(&replay, Scope::Player(slot), Statistic::NetWorth, tick, 30)
    );
    choose(&mut page, "lane-comparison-metric-period", "up enter")?;
    assert_eq!(
        player(&page),
        replay
            .statistics
            .series(Scope::Player(slot), Statistic::NetWorth)
            .value_at(tick)
            .map(i64::try_from)
            .transpose()?
    );
    assert_eq!(page.displayed(), tick);
    Ok(())
}

fn check_controls(visual: &mut VisualTestContext) -> TestResult {
    for id in ["trend", "difference"] {
        let card = bounds(visual, selector(format!("{id}-chart-card")))?;
        let plot = bounds(visual, selector(format!("{id}-chart")))?;
        let mut previous = None;
        for suffix in ["picker", "picker-period"] {
            let control = bounds(visual, selector(format!("{id}-{suffix}")))?;
            assert!(card.left() < control.left() && control.right() < card.right());
            assert!(control.bottom() < plot.top());
            if let Some(right) = previous {
                assert!(right < control.left());
            }
            previous = Some(control.right());
        }
    }
    Ok(())
}

#[test]
fn five_minutes_shows_the_opening_balance_change_in_both_charts_and_lane_comparison() -> TestResult
{
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let replay = page.prepared.clone();
    let start = replay.time.start;
    let tick = GameTick(start.0 + replay.time.ticks_for_seconds(90));
    let team = replay.winner.ok_or("no winner")?;
    let gain = |scope| -> TestResult<i64> {
        let history = replay.statistics.series(scope, Statistic::NetWorth);
        let balance = history.value_at(start).ok_or("missing opening balance")?;
        let now = history.value_at(tick).ok_or("missing early balance")?;
        Ok(now
            .checked_signed_diff(balance)
            .ok_or("wealth change out of range")?)
    };
    let first = gain(Scope::Team(team))?;
    let second = gain(Scope::Team(team.opponent()))?;
    assert!(first > 0 && second > 0);
    for id in ["trend-picker-period", "difference-picker-period"] {
        choose(&mut page, id, "down down down enter")?;
    }
    let (trend, difference) = charts(&mut page.visual)?;
    for chart in [trend, difference] {
        let area = event_overlay::time_bounds(chart.inset(crate::theme::border::HAIRLINE));
        let x = event_overlay::tick_x(tick, replay.time, area);
        let pointer = point(x, area.center().y);
        page.visual
            .simulate_mouse_move(pointer, None, Modifiers::default());
        page.cx.refresh()?;
        assert_eq!(page.displayed(), tick);
        page.cx.read(|app| {
            let view = page.dashboard.read(app);
            assert_eq!(view.trend_value(team), Some(first));
            assert_eq!(view.difference_value(), Some(first - second));
        });
        page.visual.simulate_click(pointer, Modifiers::default());
        page.cx.refresh()?;
    }
    click(&mut page.visual, "replay-tab-Comparison")?;
    page.cx.refresh()?;
    choose(
        &mut page,
        "lane-comparison-metric-period",
        "down down down enter",
    )?;
    assert_eq!(page.displayed(), tick);
    for row in &replay.roster {
        let slot = row.player.lobby_player_slot;
        let value = page
            .cx
            .read(|app| page.dashboard.read(app).lane_comparison_value(slot, app));
        assert_eq!(value, Some(gain(Scope::Player(slot))?));
    }
    Ok(())
}

#[test]
fn equal_opening_totals_have_the_same_compact_readout_in_both_periods() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let time = page.prepared.time;
    let tick = GameTick(time.start.0 + time.ticks_for_seconds(15));
    for id in ["trend", "difference"] {
        select_statistic(
            &mut page.visual,
            &mut page.cx,
            selector(format!("{id}-picker")),
            Statistic::BagSouls.label(),
        )?;
        let readout_size = |page: &mut ReplayPage| -> TestResult<Size<Pixels>> {
            let chart = bounds(&mut page.visual, selector(format!("{id}-chart")))?;
            let axis = event_overlay::time_bounds(chart.inset(crate::theme::border::HAIRLINE));
            let position = point(event_overlay::tick_x(tick, time, axis), axis.center().y);
            page.visual
                .simulate_mouse_move(position, None, Modifiers::default());
            page.cx.refresh()?;
            assert_eq!(page.displayed(), tick);
            Ok(bounds(&mut page.visual, selector(format!("{id}-chart-readout")))?.size)
        };
        let cumulative = readout_size(&mut page)?;
        choose(
            &mut page,
            selector(format!("{id}-picker-period")),
            "down down down enter",
        )?;
        assert_eq!(readout_size(&mut page)?, cumulative, "{id}");
    }
    Ok(())
}

#[test]
fn hover_tracks_both_the_pickup_and_its_expiry_on_the_exact_tick() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    for id in ["trend-picker", "difference-picker"] {
        select_statistic(
            &mut page.visual,
            &mut page.cx,
            id,
            Statistic::BagSouls.label(),
        )?;
        choose(
            &mut page,
            selector(format!("{id}-period")),
            "down down enter",
        )?;
    }
    let replay = &page.prepared;
    let team = replay.winner.ok_or("no winner")?;
    let pickup = GameTick(21_594);
    let then = replay.clock().game_time_at(pickup);
    let expiry = (pickup.0..=replay.time.victory.0)
        .map(GameTick)
        .find(|&tick| replay.clock().game_time_at(tick) >= then + 60.)
        .ok_or("no expiry")?;
    let (trend, diff) = charts(&mut page.visual)?;
    let plots = page.cx.read(|app| page.dashboard.read(app).plots());
    for chart in [trend, diff] {
        let area = event_overlay::time_bounds(chart.inset(crate::theme::border::HAIRLINE));
        for tick in [
            GameTick(pickup.0 - 1),
            pickup,
            GameTick(expiry.0 - 1),
            expiry,
        ] {
            let x = event_overlay::tick_x(tick, replay.time, area);
            page.visual
                .simulate_mouse_move(point(x, area.center().y), None, Modifiers::default());
            page.cx.refresh()?;
            assert_eq!(page.displayed(), tick);
            let amount = |team| change(replay, Scope::Team(team), Statistic::BagSouls, tick, 60);
            let expected = amount(team)
                .zip(amount(team.opponent()))
                .map(|(a, b)| a - b);
            page.cx.read(|app| {
                let dashboard = page.dashboard.read(app);
                for (before, after) in plots.iter().zip(dashboard.plots()) {
                    assert!(Rc::ptr_eq(before, &after), "cursor movement rebuilt a plot");
                }
                for side in MatchTeam::ALL {
                    assert_eq!(
                        dashboard.trend_value(side),
                        amount(side),
                        "team {side:?} on {tick}"
                    );
                }
                assert_eq!(
                    dashboard.difference_value(),
                    expected,
                    "difference on {tick}"
                );
            });
        }
    }
    Ok(())
}

#[test]
fn every_rolling_chart_matches_the_selected_subject_at_the_same_tick() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let replay = shared_replay(&demo)?.replay;
    let slot = LobbyPlayerSlot(9);
    let team = replay
        .named_player(slot)
        .ok_or("missing player")?
        .player
        .team;
    let winner = replay.winner.ok_or("missing winner")?;
    let mut player = Selection::default();
    player.toggle(slot);
    let mut side = Selection::default();
    side.focus_team(&replay.roster, team);
    let baseline = Plot::trend(&replay, &player, Statistic::NetWorth);
    for stat in Statistic::available_for(Attribution::Team) {
        let (selection, scope) = match stat.attribution() {
            Attribution::Player => (&player, Scope::Player(slot)),
            Attribution::Team => (&side, Scope::Team(team)),
        };
        for period in [
            Period::ThirtySeconds,
            Period::OneMinute,
            Period::FiveMinutes,
        ] {
            let query = Measurement::new(stat, period);
            let trend = Plot::trend(&replay, selection, query);
            let shared = Plot::difference(&replay, selection, query, &trend);
            let separate = Plot::difference(&replay, selection, query, &baseline);
            for tick in [
                replay.time.start,
                GameTick(replay.time.start.0 + 1),
                GameTick(replay.time.start.0 + replay.time.ticks_for_seconds(15)),
                GameTick(21_594),
                GameTick(90_000),
                replay.time.victory,
            ] {
                let expected = query.value_at(&replay, scope, tick);
                assert_eq!(
                    trend.trend_value_at(team, tick),
                    expected,
                    "{query:?}, {tick}"
                );
                assert_eq!(trend.trend_value_at(team.opponent(), tick), None);
                let lead = if stat == Statistic::TeamCohesion {
                    None
                } else {
                    expected.map(|value| if team == winner { value } else { -value })
                };
                for plot in [&shared, &separate] {
                    assert_eq!(plot.difference_value_at(tick), lead, "{query:?}, {tick}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn five_minute_health_fits_the_plots_and_lane_rows_at_the_same_tick() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let tick = GameTick(90_000);
    page.dashboard
        .update(&mut page.cx, |view, cx| view.pin_tick(tick, cx));
    let metric = Measurement::new(Statistic::MaximumHealth, Period::FiveMinutes);
    for id in ["trend-picker", "difference-picker"] {
        select_statistic(&mut page.visual, &mut page.cx, id, metric.statistic.label())?;
        choose(
            &mut page,
            selector(format!("{id}-period")),
            "down down down enter",
        )?;
    }
    for width in [960., 2200.] {
        page.cx
            .simulate_window_resize(page.window, size(px(width), px(2800.)));
        page.cx.refresh()?;
        for chart in ["trend-chart", "difference-chart"] {
            check_chart_axis(&mut page.visual, chart)?;
            let readout = bounds(&mut page.visual, selector(format!("{chart}-readout")))?;
            let plot = bounds(&mut page.visual, chart)?;
            assert!(readout.left() >= plot.left() && readout.right() <= plot.right());
        }
    }
    click(&mut page.visual, "replay-tab-Comparison")?;
    page.cx.refresh()?;
    select_statistic(
        &mut page.visual,
        &mut page.cx,
        "lane-comparison-metric",
        metric.statistic.label(),
    )?;
    choose(
        &mut page,
        "lane-comparison-metric-period",
        "down down down enter",
    )?;
    let slot = LobbyPlayerSlot(9);
    let raw = page
        .cx
        .read(|app| page.dashboard.read(app).lane_comparison_value(slot, app))
        .ok_or("missing average maximum health")?;
    assert_eq!(
        Some(raw),
        metric.value_at(&page.prepared, Scope::Player(slot), tick)
    );
    assert_ne!(raw % 1_000, 0, "the fixture must exercise fractional HP");
    let expected = crate::format::Count((raw.unsigned_abs() + 500) / 1_000).to_string();
    assert_eq!(metric.value_label(raw), expected);
    for width in [2200., 960.] {
        page.cx
            .simulate_window_resize(page.window, size(px(width), px(1400.)));
        page.cx.refresh()?;
        let row = bounds(&mut page.visual, "lane-comparison-player-9")?;
        let name = bounds(&mut page.visual, "lane-comparison-name-9")?;
        let number = bounds(&mut page.visual, "lane-comparison-number-9")?;
        let labels = page
            .visual
            .update(|window, _| gpui_kit::base::test_support::texts(window));
        let label = labels
            .iter()
            .find(|label| number.contains(&label.bounds().center()))
            .ok_or("missing lane health label")?;
        assert!(number.is_contained_within(&row));
        assert!(number.right() < name.left());
        assert_eq!(label.text(), expected);
        assert_eq!(page.displayed(), tick);
    }
    Ok(())
}

#[test]
fn changing_statistic_keeps_the_period_and_uses_the_new_aggregation() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    choose(&mut page, "trend-picker-period", "down down down enter")?;
    let replay = page.prepared.clone();
    let tick = GameTick(90_000);
    page.dashboard
        .update(&mut page.cx, |view, cx| view.pin_tick(tick, cx));
    for statistic in [
        Statistic::CurrentHealth,
        Statistic::ParryRate,
        Statistic::HeroDamage,
    ] {
        select_statistic(
            &mut page.visual,
            &mut page.cx,
            "trend-picker",
            statistic.label(),
        )?;
        let measurement = Measurement::new(statistic, Period::FiveMinutes);
        page.cx.read(|app| {
            let view = page.dashboard.read(app);
            for team in MatchTeam::ALL {
                assert_eq!(
                    view.trend_value(team),
                    measurement.value_at(&replay, Scope::Team(team), tick),
                    "{statistic:?}, {team:?}"
                );
            }
        });
        assert_eq!(page.displayed(), tick);
    }
    Ok(())
}
