#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, ScrollBounce};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::{
    App, Div, InteractiveElement as _, IntoElement as _, ListAlignment, ListOffset, ListState,
    ParentElement as _, Pixels, Size, Stateful, Styled as _, div, list, px, transparent_black,
};

use super::ScrollRegion;
use crate::theme::size::{EVENT_LIST_OVERDRAW, EVENT_ROW_HEIGHT};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct RowLayout {
    pub(super) font_size: Pixels,
    pub(super) may_wrap: bool,
}

#[derive(Clone)]
pub(super) struct EventViewport {
    scroll: ListState,
    followed: Rc<Cell<Option<FollowedEvent>>>,
}

impl EventViewport {
    pub(super) fn new(event_count: usize) -> Self {
        Self {
            scroll: ListState::new(event_count, ListAlignment::Top, EVENT_LIST_OVERDRAW),
            followed: Rc::default(),
        }
    }

    pub(super) fn reset(&self, event_count: usize) {
        self.followed.set(None);
        self.scroll.reset(event_count);
    }

    pub(super) fn render(
        &self,
        active: usize,
        layout: RowLayout,
        region: ScrollRegion,
        row: impl Fn(usize, &App) -> Div + 'static,
    ) -> Stateful<Div> {
        if self
            .followed
            .get()
            .is_some_and(|previous| previous.layout != layout)
        {
            self.reset(self.scroll.item_count());
        }
        let rows = list(self.scroll.clone(), move |position, _, app| {
            row(position, app).into_any_element()
        })
        .size_full();
        let viewport = self.clone();
        let items = div()
            .size_full()
            .child(rows)
            .on_prepaint(move |_, window, cx| {
                let estimate = EVENT_ROW_HEIGHT.to_pixels(window.rem_size());
                if viewport.follow(active, estimate, layout) {
                    let view = window.current_view();
                    cx.defer(move |cx| cx.notify(view));
                }
            });
        let items = crate::scroll::with_gutter(items, &self.scroll);
        let scroll = self.scroll.clone();
        div()
            .id("transcript-scroll")
            .debug_selector(|| "transcript-scroll".to_owned())
            .relative()
            .size_full()
            .child(ScrollBounce::new("match-event-list", &self.scroll, items))
            .on_prepaint(move |bounds, window, _| {
                if crate::scroll::overflows(&scroll) {
                    region.register(bounds, window);
                }
            })
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(&self.scroll)
                        .viewport_from_layout()
                        .styles(|styles| {
                            styles.track(|track| {
                                track
                                    .bg(transparent_black())
                                    .border_color(transparent_black())
                            })
                        }),
                ),
            )
    }

    fn follow(&self, active: usize, estimate: Pixels, layout: RowLayout) -> bool {
        let viewport = self.scroll.viewport_bounds();
        let mut position = FollowedEvent {
            index: active,
            viewport: viewport.size,
            layout,
            should_verify_seek: false,
        };
        let previous = self.followed.get();
        if previous == Some(position) {
            return false;
        }
        let row = self.scroll.bounds_for_item(active);
        let resized = previous.is_none_or(|last| last.viewport.width != viewport.size.width);
        if resized {
            let _ = self.scroll.clone().with_uniform_item_height(estimate);
        }
        let visible =
            row.is_some_and(|row| row.top() >= viewport.top() && row.bottom() <= viewport.bottom());
        if !visible {
            self.scroll.scroll_to(ListOffset {
                item_ix: active,
                offset_in_item: px(0.),
            });
            if !previous.is_some_and(|last| last.index == active && last.should_verify_seek) {
                let height = row.map_or(estimate, |row| row.size.height);
                self.scroll
                    .scroll_by(-((viewport.size.height - height).max(px(0.)) / 2.));
                position.should_verify_seek = layout.may_wrap;
            }
        }
        self.followed.set(Some(position));
        resized || !visible
    }
}

#[derive(Clone, Copy, PartialEq)]
struct FollowedEvent {
    index: usize,
    viewport: Size<Pixels>,
    layout: RowLayout,
    should_verify_seek: bool,
}
