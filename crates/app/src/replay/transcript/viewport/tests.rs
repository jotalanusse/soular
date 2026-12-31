use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Pixels, Render, Styled as _, Window,
    div, px, size,
};
use soular_test_support::TestResult;

use super::{EventViewport, RowLayout, ScrollRegion};
use crate::test_support::{open_window, test_context};
use crate::theme::size::EVENT_ROW_HEIGHT;

const EVENTS: usize = 1_000;

struct Feed {
    viewport: EventViewport,
    rendered: Rc<Cell<usize>>,
    active: usize,
    may_wrap: bool,
}

impl Render for Feed {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rendered = self.rendered.clone();
        let may_wrap = self.may_wrap;
        let height = EVENT_ROW_HEIGHT.to_pixels(window.rem_size());
        div().w_full().h(height * 5.).child(self.viewport.render(
            self.active,
            RowLayout {
                font_size: window.rem_size(),
                may_wrap,
            },
            ScrollRegion::default(),
            move |index, _| {
                rendered.set(rendered.get() + 1);
                let lines = if may_wrap && index.is_multiple_of(2) {
                    2.
                } else {
                    1.
                };
                div().w_full().h(height * lines)
            },
        ))
    }
}

#[test]
fn a_virtual_transcript_keeps_its_scroll_extent_and_follows_distant_seeks() -> TestResult {
    let mut cx = test_context();
    let viewport = EventViewport::new(EVENTS);
    let scroll = viewport.scroll.clone();
    let rendered = Rc::new(Cell::new(0));
    let (window, feed) = open_window(&mut cx, |_, app| {
        app.new(|_| Feed {
            viewport,
            rendered: rendered.clone(),
            active: 0,
            may_wrap: false,
        })
    })?;
    let row_height = scroll.viewport_bounds().size.height / 5.;
    for (width, active, may_wrap) in [(650., 755, false), (420., 220, false), (260., 800, true)] {
        rendered.set(0);
        cx.simulate_window_resize(window, size(px(width), px(480.)));
        feed.update(&mut cx, |feed, cx| {
            feed.active = active;
            feed.may_wrap = may_wrap;
            cx.notify();
        });
        cx.refresh()?;
        cx.run_until_parked();
        let viewport = scroll.viewport_bounds();
        let row = scroll.bounds_for_item(active).ok_or("missing sought row")?;
        assert!(row.top() >= viewport.top() && row.bottom() <= viewport.bottom());
        let extent = scroll.max_offset_for_scrollbar().y + viewport.size.height;
        assert!(extent >= row_height * 1_000.);
        if may_wrap {
            assert_eq!(row.size.height, row_height * 2.);
        } else {
            assert_eq!(row.center().y, viewport.center().y);
        }
        assert!(rendered.get() < EVENTS / 2);
    }
    feed.update(&mut cx, |feed, cx| {
        feed.active = 0;
        feed.viewport.reset(2);
        cx.notify();
    });
    cx.refresh()?;
    assert_eq!(scroll.max_offset_for_scrollbar().y, Pixels::ZERO);
    Ok(())
}
