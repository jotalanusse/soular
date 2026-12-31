use gpui::{AppContext as _, VisualTestContext, px, size};
use gpui_kit::base::test_support::texts;
use soular_test_support::TestResult;

use super::Statistic;
use crate::reference::ReferencePage;
use crate::test_support::{bounds, click, open_window, pixels, selector, test_context};
use crate::theme::space;

#[test]
fn every_metric_card_shows_just_its_title_and_description() -> TestResult {
    let mut cx = test_context();
    let (window, _) = open_window(&mut cx, |window, app| {
        app.new(|cx| ReferencePage::new(window, cx))
    })?;
    cx.simulate_window_resize(window, size(px(1700.), px(1750.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let labels = visual.update(|window, _| texts(window));
    let list = bounds(&mut visual, "metric-list")?;
    for &statistic in Statistic::ALL {
        let card = bounds(&mut visual, selector(format!("metric-{}", statistic.key())))?;
        assert_eq!(card.intersect(&list), card, "{statistic:?}");
        let mut contents = labels
            .iter()
            .filter(|text| card.contains(&text.bounds().center()));
        for expected in [statistic.label(), statistic.description()] {
            let label = contents.next().ok_or("missing metric text")?;
            assert!(
                label.visible() && label.bounds().is_contained_within(&card),
                "{statistic:?}"
            );
            assert_eq!(label.text(), expected);
        }
        assert!(contents.next().is_none(), "{statistic:?}");
    }
    cx.quit();
    Ok(())
}

#[test]
fn metric_cards_flow_into_more_columns_as_the_page_widens() -> TestResult {
    let mut cx = test_context();
    let (window, _) = open_window(&mut cx, |window, app| {
        app.new(|cx| ReferencePage::new(window, cx))
    })?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for (width, columns) in [(720., 2), (1400., 4)] {
        cx.simulate_window_resize(window, size(px(width), px(640.)));
        cx.refresh()?;
        let gap = pixels(&mut visual, space::SECTION_GAP);
        let first = bounds(&mut visual, "metric-net_worth")?;
        let second = bounds(&mut visual, "metric-hero_damage")?;
        assert_eq!(first.top(), second.top());
        assert_eq!(second.left() - first.right(), gap);
        let next = Statistic::ALL[columns];
        let row = bounds(&mut visual, selector(format!("metric-{}", next.key())))?;
        assert_eq!(row.left(), first.left());
        assert_eq!(row.top() - first.bottom(), gap);
    }
    cx.quit();
    Ok(())
}

#[test]
fn metric_search_matches_rolling_titles_and_clears_back_to_all_cards() -> TestResult {
    let mut cx = test_context();
    let (window, _) = open_window(&mut cx, |window, app| {
        app.new(|cx| ReferencePage::new(window, cx))
    })?;
    cx.simulate_window_resize(window, size(px(720.), px(530.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click(&mut visual, "metric-search")?;
    visual.simulate_input("average");
    cx.run_until_parked();
    cx.refresh()?;
    assert!(visual.debug_bounds("metric-net_worth").is_none());
    assert!(visual.debug_bounds("metric-current_health").is_some());
    assert!(visual.debug_bounds("metric-maximum_health").is_some());

    visual.simulate_keystrokes("home shift-end backspace");
    cx.run_until_parked();
    cx.refresh()?;
    assert!(visual.debug_bounds("metric-net_worth").is_some());
    visual.simulate_input("unknown metric");
    cx.run_until_parked();
    cx.refresh()?;
    crate::test_support::assert_empty_search(&mut visual, "metric-list", "No metrics found")?;
    assert!(visual.debug_bounds("metric-grid").is_none());
    visual.simulate_keystrokes("home shift-end");
    visual.simulate_input("RIFT");
    cx.run_until_parked();
    cx.refresh()?;
    let result = bounds(&mut visual, "metric-rifts_won")?;
    let grid = bounds(&mut visual, "metric-grid")?;
    assert_eq!(result.top(), grid.top());
    assert!(result.size.width <= grid.size.width / 2.);
    assert!(result.size.height < bounds(&mut visual, "metric-list")?.size.height);
    assert!(visual.debug_bounds("metric-empty").is_none());
    cx.quit();
    Ok(())
}
