use gpui::{VisualTestContext, px, size};
use gpui_kit::base::test_support::texts;
use gpui_kit::component::scroll::Scrollbar;
use soular_test_support::TestResult;

use super::{click_control, open_workspace};
use crate::test_support::{bounds, pixels};
use crate::theme::{self, space};

#[test]
fn the_roster_adds_a_fourth_card_only_when_the_stat_rows_fit() -> TestResult {
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("sidebar-Heroes", &mut visual, &mut cx)?;

    let card = pixels(&mut visual, theme::size::MIN_WIDE_HERO_CONTENT_WIDTH)
        + theme::border::HAIRLINE * 2.;
    let gap = pixels(&mut visual, space::SECTION_GAP);
    let inset = pixels(&mut visual, space::PAGE_INSET);
    let four_card_width =
        theme::size::WIDE_SIDEBAR_WIDTH + inset * 2. + Scrollbar::width() + card * 4. + gap * 3.;
    for (width, columns) in [
        (theme::size::MIN_WINDOW.width, 1),
        (theme::size::DEFAULT_WINDOW.width, 2),
        (four_card_width, 4),
        (four_card_width - px(1.), 3),
    ] {
        cx.simulate_window_resize(window, size(width, theme::size::DEFAULT_WINDOW.height));
        cx.refresh()?;
        let picker = bounds(&mut visual, "hero-game-version")?;
        let roster = bounds(&mut visual, "hero-roster")?;
        assert_eq!(picker.top(), inset);
        assert_eq!(picker.right(), width - inset);
        assert_eq!(roster.top(), picker.bottom() + gap);
        check_roster(&mut visual, columns)?;
    }
    click_control("sidebar-toggle", &mut visual, &mut cx)?;
    check_roster(&mut visual, 4)
}

#[test]
fn the_stats_move_below_the_portrait_when_one_group_cannot_fit_beside_it() -> TestResult {
    let mut cx = crate::test_support::test_context();
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, size(px(440.), px(900.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("sidebar-Heroes", &mut visual, &mut cx)?;
    let portrait = bounds(&mut visual, "catalog-portrait-6")?;
    let gun = bounds(&mut visual, "catalog-6-Gun")?;
    assert_eq!(gun.left(), portrait.left());
    assert_eq!(gun.top(), portrait.bottom());
    check_roster(&mut visual, 1)
}

fn check_roster(visual: &mut VisualTestContext, columns: usize) -> TestResult {
    let labels = visual.update(|window, _| texts(window));
    let damage = labels.iter().filter(|text| text.text() == "Bullet damage");
    let first = damage
        .clone()
        .next()
        .ok_or("missing Bullet damage")?
        .bounds();
    assert_eq!(
        damage
            .filter(|text| text.bounds().top() == first.top())
            .count(),
        columns
    );
    let gap = pixels(visual, space::ITEM_GAP);
    let padding = pixels(visual, space::SECTION_GAP);
    let card = bounds(visual, "catalog-card-6")?;
    for (name, selector) in [
        ("Gun", "catalog-6-Gun"),
        ("Spirit", "catalog-6-Spirit"),
        ("Vitality", "catalog-6-Vitality"),
    ] {
        let group = bounds(visual, selector)?;
        assert!(
            group.is_contained_within(&card),
            "{name}: {group:?} {card:?}"
        );
        let mut readings = labels
            .iter()
            .filter(|text| group.contains(&text.bounds().center()));
        let heading = readings.next().ok_or("missing group heading")?;
        assert_eq!(heading.text(), name);
        let mut count = 0;
        while let Some(label) = readings.next() {
            let value = readings.next().ok_or("missing stat value")?.bounds();
            let bounds = label.bounds();
            assert_eq!(bounds.size.height, value.size.height, "{}", label.text());
            assert_eq!(bounds.top(), value.top(), "{}", label.text());
            assert!(
                bounds.right() + gap <= value.left(),
                "{}: {bounds:?} {value:?}",
                label.text()
            );
            assert!(
                value.right() + padding <= group.right(),
                "{}: {value:?} {group:?}",
                label.text()
            );
            count += 1;
        }
        assert_eq!(count, 4, "{name}");
    }
    Ok(())
}
