use gpui::{
    AppContext as _, Context, IntoElement, Pixels, Render, ScrollHandle, Styled as _,
    VisualTestContext, Window, div, px, size,
};
use gpui_kit::component::scroll::Scrollbar;
use soular_test_support::TestResult;

use crate::test_support::{bounds, open_window, test_context};

#[derive(Default)]
struct Page {
    scroll: ScrollHandle,
    is_tall: bool,
    frame: usize,
    widths: Vec<(usize, Pixels)>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frame += 1;
        super::page("viewport", &self.scroll, cx, |view, width, _, _| {
            view.widths.push((view.frame, width));
            div().h(if view.is_tall { px(800.) } else { px(100.) })
        })
    }
}

#[test]
fn changes_in_overflow_settle_before_the_first_paint_and_stable_frames_measure_once() -> TestResult
{
    let mut cx = test_context();
    let (window, page) = open_window(&mut cx, |_, app| app.new(|_| Page::default()))?;
    let dimensions = size(px(600.), px(400.));
    cx.simulate_window_resize(window, dimensions);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let full = dimensions.width;
    let narrow = full - Scrollbar::width();
    for (tall, expected) in [(true, narrow), (true, narrow), (false, full), (false, full)] {
        page.update(&mut cx, |view, cx| {
            view.widths.clear();
            view.is_tall = tall;
            cx.notify();
        });
        cx.refresh()?;
        let frames = cx.read(|app| page.read(app).widths.clone());
        let first = frames.first().ok_or("missing initial measurement")?.0;
        let measurements: Vec<_> = frames
            .iter()
            .take_while(|(frame, _)| *frame == first)
            .map(|(_, width)| *width)
            .collect();
        assert_eq!(measurements.last(), Some(&expected));
        assert_eq!(
            measurements.len(),
            if measurements[0] == expected { 1 } else { 2 }
        );
        assert_eq!(bounds(&mut visual, "viewport")?.size.width, expected);
    }
    cx.quit();
    Ok(())
}
