use gpui_kit::base::ElementExt as _;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::{Context, Div, ParentElement as _, Pixels, Styled as _, Window, div};

use crate::library::players::{Tab, pair};
use crate::library::{Content, Library};
use crate::theme::{border, size, space};

#[derive(Clone, Copy, Default, PartialEq)]
pub(in crate::library::players) struct SharedLayout {
    pub(super) height: Pixels,
    peers: usize,
    encounters: usize,
}

impl SharedLayout {
    fn fit(top: Pixels, window: &Window) -> Self {
        let rem = window.rem_size();
        let height = (window.viewport_size().height - top - space::PAGE_INSET.to_pixels(rem))
            .max(Pixels::ZERO);
        let gap = space::SECTION_GAP.to_pixels(rem);
        let frame = (space::CARD_INSET.to_pixels(rem) + border::HAIRLINE) * 2.;
        let control = size::CONTROL.to_pixels(rem);
        let pager = gap + size::COMPACT_CONTROL.to_pixels(rem);
        let title = control + gap;
        let header = size::COMPACT_CONTROL.to_pixels(rem);
        let available = height - frame - title - header - pager;
        let row_inset = space::ITEM_GAP.to_pixels(rem) * 2. + border::HAIRLINE;
        let peer_row = size::PRIMARY_CONTROL.to_pixels(rem) + row_inset;
        let rows = |space: Pixels, row: Pixels| {
            usize::from(space.max(Pixels::ZERO)) / usize::from(row.ceil())
        };
        Self {
            height,
            peers: rows(available, peer_row),
            encounters: rows(available, crate::table::row_height(window)),
        }
    }

    pub(in crate::library::players) fn peer_page_size(self) -> usize {
        self.peers.max(1)
    }

    pub(in crate::library::players) fn encounters(self) -> usize {
        self.encounters.max(1)
    }
}

impl Library {
    pub(in crate::library) fn shared_viewport(&self, cx: &Context<Self>) -> Option<Div> {
        if self.profile.tab != Tab::Shared || !matches!(self.content, Some(Ok(Content::Player(..))))
        {
            return None;
        }
        let surface = crate::scroll::measured_by(
            cx.entity(),
            |view, app| view.read(app).profile.shared_layout,
            |view, _, _, window, cx| {
                let content = view.body(window, cx);
                crate::scroll::scroll_area_with_gutter(
                    "library",
                    &view.scroll,
                    content,
                    Scrollbar::width(),
                )
            },
        );
        Some(div().size_full().min_h_0().child(surface))
    }

    pub(super) fn shared_panes(&self, cx: &Context<Self>) -> Div {
        let view = cx.entity();
        let scroll = self.scroll.clone();
        let current = self.profile.shared_layout;
        pair().on_prepaint(move |bounds, window, cx| {
            let layout = SharedLayout::fit(bounds.top() - scroll.offset().y, window);
            if current != layout {
                view.update(cx, |view, _| view.profile.shared_layout = layout);
            }
        })
    }
}
