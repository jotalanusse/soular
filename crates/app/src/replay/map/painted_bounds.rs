use std::collections::HashMap;

use gpui::{App, Bounds, Global, Pixels, VisualTestContext, Window, WindowId};

pub(in crate::replay) trait MapBounds {
    fn map_bounds(&mut self, name: &'static str) -> Option<Bounds<Pixels>>;
}

impl MapBounds for VisualTestContext {
    fn map_bounds(&mut self, name: &'static str) -> Option<Bounds<Pixels>> {
        self.update(|window, app| {
            app.try_global::<PaintedBounds>()?
                .0
                .get(&window.window_handle().window_id())?
                .get(name)
                .copied()
        })
    }
}

#[derive(Default)]
struct PaintedBounds(HashMap<WindowId, HashMap<&'static str, Bounds<Pixels>>>);
impl Global for PaintedBounds {}

pub(super) fn begin(window: &Window, app: &mut App) {
    app.default_global::<PaintedBounds>()
        .0
        .entry(window.window_handle().window_id())
        .or_default()
        .clear();
}

pub(super) fn record(window: &Window, app: &mut App, name: &'static str, bounds: Bounds<Pixels>) {
    app.default_global::<PaintedBounds>()
        .0
        .entry(window.window_handle().window_id())
        .or_default()
        .entry(name)
        .or_insert(bounds);
}
