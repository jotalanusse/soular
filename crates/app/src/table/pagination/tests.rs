use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, VisualTestContext, Window,
    div,
};
use soular_test_support::TestResult;

use super::{Page, pagination};
use crate::test_support::{bounds, click, open_window, test_context};

const CONTROLS: [&str; 3] = ["records-prev", "records-page-count", "records-next"];

struct Pager {
    page: usize,
    count: usize,
    visits: Vec<usize>,
}

impl Render for Pager {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = Page::<()> {
            rows: Vec::new(),
            page_count: self.count,
        };
        div().child(pagination(
            "records",
            self.page,
            &entries,
            |view, page, _| {
                view.page = page;
                view.visits.push(page);
            },
            cx,
        ))
    }
}

#[test]
fn arrows_keep_their_positions_and_only_navigate_to_available_pages() -> TestResult {
    let mut cx = test_context();
    let (window, pager) = open_window(&mut cx, |_, app| {
        app.new(|_| Pager {
            page: 0,
            count: 100,
            visits: Vec::new(),
        })
    })?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let positions = CONTROLS
        .map(|id| bounds(&mut visual, id))
        .into_iter()
        .collect::<TestResult<Vec<_>>>()?;
    for pair in positions.windows(2) {
        assert!(pair[0].right() < pair[1].left());
        assert_eq!(pair[0].center().y, pair[1].center().y);
    }
    for (button, current) in [
        ("records-prev", 1),
        ("records-next", 2),
        ("records-page-count", 1),
        ("records-page-count", 100),
        ("records-next", 100),
        ("records-prev", 99),
        ("records-page-count", 1),
        ("records-page-count", 100),
        ("records-page-count", 1),
    ] {
        click(&mut visual, button)?;
        cx.refresh()?;
        for (id, initial) in CONTROLS.into_iter().zip(&positions) {
            assert_eq!(bounds(&mut visual, id)?, *initial);
        }
        let expected = format!("{current} / 100");
        assert!(visual.update(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .any(|text| text.visible() && text.text() == expected)
        }));
    }
    cx.read(|app| assert_eq!(pager.read(app).visits, [1, 0, 99, 98, 0, 99, 0]));
    cx.quit();
    Ok(())
}

#[test]
fn a_shorter_result_set_recovers_and_disables_all_controls_on_one_or_zero_pages() -> TestResult {
    let mut cx = test_context();
    let (window, pager) = open_window(&mut cx, |_, app| {
        app.new(|_| Pager {
            page: usize::MAX,
            count: 1,
            visits: Vec::new(),
        })
    })?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click(&mut visual, "records-prev")?;
    cx.refresh()?;
    for button in CONTROLS {
        click(&mut visual, button)?;
    }
    cx.read(|app| assert_eq!(pager.read(app).visits, [0]));
    pager.update(&mut cx, |pager, cx| {
        pager.count = 0;
        cx.notify();
    });
    cx.refresh()?;
    for button in CONTROLS {
        click(&mut visual, button)?;
    }
    cx.read(|app| assert_eq!(pager.read(app).visits, [0]));
    assert!(visual.update(|window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .any(|text| text.visible() && text.text() == "0 / 0")
    }));
    cx.quit();
    Ok(())
}

#[test]
fn pager_reserves_three_digits_and_expands_only_for_longer_totals() -> TestResult {
    let mut cx = test_context();
    let (window, pager) = open_window(&mut cx, |_, app| {
        app.new(|_| Pager {
            page: 0,
            count: 1,
            visits: Vec::new(),
        })
    })?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let mut previous = bounds(&mut visual, "records-prev")?;
    let next = bounds(&mut visual, "records-next")?;
    for count in [0_usize, 1, 9, 10, 99, 100, 999, 1_000, 9_999, 10_000] {
        pager.update(&mut cx, |pager, cx| {
            pager.count = count;
            pager.page = count.saturating_sub(1);
            cx.notify();
        });
        cx.refresh()?;
        let left = bounds(&mut visual, "records-prev")?;
        let counter = bounds(&mut visual, "records-page-count")?;
        assert_eq!(bounds(&mut visual, "records-next")?, next);
        if matches!(count, 1_000 | 10_000) {
            assert!(left.left() < previous.left());
        } else {
            assert_eq!(left, previous);
        }
        previous = left;
        let expected = format!("{count} / {count}");
        assert!(
            visual.update(|window, _| {
                gpui_kit::base::test_support::texts(window)
                    .into_iter()
                    .any(|text| {
                        text.visible()
                            && text.text() == expected
                            && text.bounds().intersect(&counter) == text.bounds()
                    })
            }),
            "{expected} must fit in {counter:?}"
        );
    }
    cx.quit();
    Ok(())
}
