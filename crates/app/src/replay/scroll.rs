use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    Bounds, DispatchPhase, HitboxBehavior, HitboxId, IntoElement, Pixels, Point, ScrollEvent,
    ScrollHandle, ScrollSource, Styled as _, TouchPhase, Window, canvas, px,
};

use super::dashboard::DashboardPage;

pub(super) const GESTURE_TIMEOUT: Duration = Duration::from_millis(200);

#[derive(Clone, Default)]
pub(super) struct ScrollRegion(Rc<Cell<Option<HitboxId>>>);

impl ScrollRegion {
    pub(super) fn register(&self, bounds: Bounds<Pixels>, window: &mut Window) -> HitboxId {
        let id = window.insert_hitbox(bounds, HitboxBehavior::Normal).id;
        self.0.set(Some(id));
        id
    }

    fn under_pointer(&self, window: &Window) -> bool {
        self.0
            .get()
            .is_some_and(|id| id.should_handle_scroll(window))
    }
}

#[derive(Clone, Default)]
pub(super) struct ReplayScroll {
    overview: ScrollHandle,
    comparison: ScrollHandle,
    pub(super) map: ScrollRegion,
    pub(super) transcript: ScrollRegion,
    gesture: Rc<Cell<Option<Gesture>>>,
}

impl ReplayScroll {
    pub(super) fn page(&self, page: DashboardPage) -> &ScrollHandle {
        match page {
            DashboardPage::Overview => &self.overview,
            DashboardPage::Comparison => &self.comparison,
        }
    }

    pub(super) fn reset(&self) {
        self.gesture.set(None);
    }

    fn surface(&self, window: &Window) -> Surface {
        if self.map.under_pointer(window) {
            Surface::Map
        } else if self.transcript.under_pointer(window) {
            Surface::Transcript
        } else {
            Surface::Page
        }
    }

    fn owner(&self, surface: Surface, event: &ScrollEvent, delta: Pixels, now: Instant) -> Surface {
        if matches!(
            event.touch_phase,
            TouchPhase::Started | TouchPhase::Cancelled
        ) {
            self.reset();
        }
        let owner = self
            .gesture
            .get()
            .filter(|gesture| {
                gesture.source == event.source
                    && now.duration_since(gesture.last_motion) < GESTURE_TIMEOUT
            })
            .map_or(surface, |gesture| gesture.owner);
        if event.touch_phase != TouchPhase::Cancelled && delta != px(0.) {
            self.gesture.set(Some(Gesture {
                owner,
                source: event.source,
                last_motion: now,
            }));
        }
        owner
    }

    pub(super) fn capture(&self, page: DashboardPage) -> impl IntoElement + use<> {
        let scroll = self.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal).id,
            move |_, hitbox, window, _| {
                let view = window.current_view();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, app| {
                    if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    let surface = match page {
                        DashboardPage::Overview => scroll.surface(window),
                        DashboardPage::Comparison => Surface::Page,
                    };
                    let handle = scroll.page(page);
                    let delta = event.delta.pixel_delta(window.line_height());
                    let owner =
                        scroll.owner(surface, event, delta.y, app.background_executor().now());
                    if surface == owner
                        && (owner != Surface::Page || handle.bounds().contains(&event.position))
                    {
                        return;
                    }
                    app.stop_propagation();
                    if owner == Surface::Page && scroll_page(handle, delta) {
                        app.notify(view);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Surface {
    Page,
    Map,
    Transcript,
}

#[derive(Clone, Copy)]
struct Gesture {
    owner: Surface,
    source: ScrollSource,
    last_motion: Instant,
}

fn scroll_page(page: &ScrollHandle, delta: Point<Pixels>) -> bool {
    if delta.x.abs() > delta.y.abs() {
        return false;
    }
    let mut offset = page.offset();
    let y = (offset.y + delta.y).clamp(-page.max_offset().y, px(0.));
    if offset.y == y {
        return false;
    }
    offset.y = y;
    page.set_offset(offset);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_views_and_input_sources_do_not_inherit_another_gesture() {
        let first = ReplayScroll::default();
        let second = ReplayScroll::default();
        let now = Instant::now();
        let wheel = ScrollEvent::default();
        let touch = ScrollEvent {
            source: ScrollSource::Touch,
            ..Default::default()
        };
        let claim = |scroll: &ReplayScroll, surface, event: &ScrollEvent| {
            scroll.owner(surface, event, px(-16.), now)
        };
        assert_eq!(claim(&first, Surface::Map, &wheel), Surface::Map);
        assert_eq!(claim(&second, Surface::Page, &wheel), Surface::Page);
        assert_eq!(claim(&first, Surface::Transcript, &wheel), Surface::Map);
        assert_eq!(
            claim(&first, Surface::Transcript, &touch),
            Surface::Transcript
        );
    }
}
