use gpui_kit::{Pixels, px};

pub(crate) const GUARDIAN: Pixels = px(18.);
pub(crate) const WALKER: Pixels = px(15.);
pub(crate) const BASE_GUARDIAN: Pixels = px(8.);
pub(crate) const SHRINE: Pixels = px(12.);
pub(crate) const TIMELINE_STRUCTURE: Pixels = px(12.);
pub(crate) const TRANSCRIPT_STRUCTURE: Pixels = px(16.);
pub(crate) const TIMELINE: Pixels = px(18.);

pub(crate) fn camp(map_side: Pixels) -> Pixels {
    (map_side * 0.022).clamp(px(8.), px(14.))
}

pub(crate) fn shop(map_side: Pixels) -> Pixels {
    (map_side * 0.016).clamp(px(7.), px(10.))
}
