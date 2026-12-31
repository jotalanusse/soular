use super::*;
use crate::replay::model::statistics::LineShape;

const CONTINUOUS: [Statistic; 9] = [
    Statistic::NetWorth,
    Statistic::HeroDamage,
    Statistic::HeroHealing,
    Statistic::ObjectiveDamage,
    Statistic::LastHits,
    Statistic::DistanceTraveled,
    Statistic::TeamCohesion,
    Statistic::CurrentHealth,
    Statistic::MaximumHealth,
];

#[test]
fn only_the_selected_statistics_use_continuous_lines() {
    for &statistic in Statistic::ALL {
        let expected = if CONTINUOUS.contains(&statistic) {
            LineShape::Continuous
        } else {
            LineShape::Step
        };
        assert_eq!(statistic.shape(), expected, "{statistic:?}");
    }
}

#[test]
fn cohesion_displays_fixed_precision_and_leaves_incomplete_selections_blank() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    let stat = Statistic::TeamCohesion;
    for picker in ["trend-picker", "difference-picker"] {
        select_statistic(&mut page.visual, &mut page.cx, picker, stat.label())?;
    }
    let team = page.prepared.winner.ok_or("missing winner")?;
    let totals = |team| page.prepared.statistics.series(Scope::Team(team), stat);
    let other = totals(team.opponent());
    let (tick, value, lead) = totals(team)
        .samples
        .iter()
        .find_map(|sample| {
            let value = sample.value?;
            let difference = value.checked_signed_diff(other.value_at(sample.tick)?)?;
            (difference != 0).then_some((sample.tick, value, difference))
        })
        .ok_or("missing team cohesion readings")?;
    page.dashboard
        .update(&mut page.cx, |view, cx| view.pin_tick(tick, cx));
    page.cx.refresh()?;
    page.cx
        .simulate_window_resize(page.window, size(CHARTS_PAGE_SIZE.width, px(2800.)));
    page.cx.refresh()?;
    let labels = page
        .visual
        .update(|window, _| gpui_kit::base::test_support::texts(window));
    for chart in ["trend-chart", "difference-chart"] {
        for index in 0..3 {
            let mark = bounds(
                &mut page.visual,
                crate::test_support::selector(format!("{chart}-y-{index}")),
            )?;
            let label = labels
                .iter()
                .find(|item| mark.contains(&item.bounds().center()))
                .ok_or_else(|| {
                    format!(
                        "missing {chart} label {index} at {mark:?} among {} text runs",
                        labels.len()
                    )
                })?;
            let (_, decimals) = label
                .text()
                .split_once('.')
                .ok_or("missing decimal point")?;
            assert!(
                label.visible()
                    && decimals.len() == 2
                    && decimals.bytes().all(|c| c.is_ascii_digit())
            );
        }
    }
    let value = i64::try_from(value)?;
    let readings = |page: &ReplayPage| {
        page.cx.read(|app| {
            let dashboard = page.dashboard.read(app);
            (dashboard.trend_value(team), dashboard.difference_value())
        })
    };
    assert_eq!(readings(&page), (Some(value), Some(lead)));
    click(&mut page.visual, "lineup-player-1")?;
    page.cx.refresh()?;
    assert_eq!(readings(&page), (None, None));
    click(
        &mut page.visual,
        crate::test_support::selector(format!("lineup-team-{}", team.index())),
    )?;
    page.cx.refresh()?;
    assert_eq!(readings(&page), (Some(value), None));

    click(&mut page.visual, "replay-tab-Comparison")?;
    page.cx.refresh()?;
    click(&mut page.visual, "lane-comparison-metric")?;
    page.cx.refresh()?;
    page.visual.simulate_input(stat.label());
    page.cx.refresh()?;
    assert!(page.visual.debug_bounds("picker-empty").is_some());
    Ok(())
}

#[test]
fn hovering_continuous_lines_reads_the_published_values_on_both_sides_of_a_change() -> TestResult {
    let Some(mut page) = ReplayPage::open(CHARTS_PAGE_SIZE)? else {
        return Ok(());
    };
    for statistic in [
        Statistic::HeroDamage,
        Statistic::HeroHealing,
        Statistic::ObjectiveDamage,
        Statistic::LastHits,
        Statistic::CurrentHealth,
        Statistic::MaximumHealth,
    ] {
        for picker in ["trend-picker", "difference-picker"] {
            select_statistic(&mut page.visual, &mut page.cx, picker, statistic.label())?;
        }
        check_change(&mut page, statistic)?;
    }
    Ok(())
}

fn check_change(page: &mut ReplayPage, statistic: Statistic) -> TestResult {
    let prepared = &page.prepared;
    let team = prepared.winner.ok_or("no recorded winner")?;
    let totals = prepared.statistics.series(Scope::Team(team), statistic);
    let opponents = prepared
        .statistics
        .series(Scope::Team(team.opponent()), statistic);
    let (change, before, after) = totals
        .samples
        .windows(2)
        .filter_map(|pair| Some((pair[1].tick, pair[0].value?, pair[1].value?)))
        .filter(|(tick, _, _)| *tick <= prepared.time.victory)
        .max_by_key(|(_, before, after)| before.abs_diff(*after))
        .ok_or_else(|| format!("no change in {statistic:?}"))?;
    assert_ne!(before, after);
    let (trend, difference) = charts(&mut page.visual)?;
    for (chart, readout) in [
        (trend, "trend-chart-readout"),
        (difference, "difference-chart-readout"),
    ] {
        let axis = event_overlay::time_bounds(chart.inset(crate::theme::border::HAIRLINE));
        for (tick, value) in [(GameTick(change.0 - 1), before), (change, after)] {
            let x = event_overlay::tick_x(tick, prepared.time, axis);
            page.visual
                .simulate_mouse_move(point(x, axis.center().y), None, Modifiers::default());
            page.cx.refresh()?;
            assert_eq!(page.displayed(), tick, "{statistic:?} on {readout}");
            let chip = bounds(&mut page.visual, readout)?;
            assert!(chart.contains(&chip.center()));
            let other = opponents
                .value_at(tick)
                .ok_or("missing opposing team value")?;
            let total = i64::try_from(value)?;
            let lead = total - i64::try_from(other)?;
            page.cx.read(|app| {
                let dashboard = page.dashboard.read(app);
                assert_eq!(
                    dashboard.trend_value(team),
                    Some(total),
                    "{statistic:?} at {tick}"
                );
                assert_eq!(
                    dashboard.difference_value(),
                    Some(lead),
                    "{statistic:?} at {tick}"
                );
            });
        }
    }
    Ok(())
}
