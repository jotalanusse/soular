#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Render,
    StyleRefinement, Styled as _, WeakEntity, Window, div,
};

use super::{Dashboard, DashboardLayout};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    Map,
    Playback,
    Lineup,
    Trend,
    Difference,
    Scoreboard,
    Transcript,
}

impl Panel {
    pub(super) const fn index(self) -> usize {
        self as usize
    }
}

pub(super) struct Panels([Entity<PanelView>; 7]);

impl Panels {
    pub(super) fn new(cx: &mut Context<Dashboard>) -> Self {
        let owner = cx.weak_entity();
        Self(
            [
                Panel::Map,
                Panel::Playback,
                Panel::Lineup,
                Panel::Trend,
                Panel::Difference,
                Panel::Scoreboard,
                Panel::Transcript,
            ]
            .map(|kind| {
                cx.new(|_| PanelView {
                    owner: owner.clone(),
                    kind,
                    #[cfg(any(test, feature = "frame-bench"))]
                    draws: 0,
                    layout: None,
                    geometry: Rc::default(),
                })
            }),
        )
    }

    pub(super) fn invalidate(&self, kind: Panel, cx: &mut gpui_kit::App) {
        cx.notify(self.0[kind.index()].entity_id());
    }

    pub(super) fn invalidate_reading(&self, kind: Panel, cx: &mut gpui_kit::App) {
        if !self.0[kind.index()].read(cx).geometry.clipped.get() {
            self.invalidate(kind, cx);
        }
    }

    #[cfg(any(test, feature = "frame-bench"))]
    pub(super) fn draws(&self, cx: &gpui_kit::App) -> [usize; 7] {
        self.0.each_ref().map(|view| view.read(cx).draws)
    }

    pub(super) fn remeasure_charts(&self, cx: &mut gpui_kit::App) {
        for kind in [Panel::Trend, Panel::Difference] {
            self.0[kind.index()].read(cx).geometry.height.set(None);
            self.invalidate(kind, cx);
        }
    }

    pub(super) fn element(
        &self,
        kind: Panel,
        layout: DashboardLayout,
        cx: &mut Context<Dashboard>,
    ) -> AnyElement {
        let view = &self.0[kind.index()];
        let geometry = view.update(cx, |panel, _| {
            if panel
                .layout
                .replace(layout)
                .is_some_and(|previous| !layout.preserves_height(previous, kind))
            {
                panel.geometry.height.set(None);
            }
            panel.geometry.clone()
        });
        if matches!(kind, Panel::Map | Panel::Lineup) {
            return view.clone().into_any_element();
        }
        let is_resizing = layout.resize == crate::window_resize::Phase::Active;
        if kind == Panel::Transcript {
            if is_resizing {
                return visible_panel(view.clone(), geometry)
                    .size_full()
                    .into_any_element();
            }
            return view
                .clone()
                .cached(StyleRefinement::default().size_full())
                .into_any_element();
        }
        if let Some(height) = geometry.height.get() {
            if is_resizing && kind == Panel::Scoreboard {
                return visible_panel(view.clone(), geometry)
                    .w_full()
                    .h(height)
                    .into_any_element();
            }
            return view
                .clone()
                .cached(StyleRefinement::default().w_full().h(height))
                .into_any_element();
        }
        div()
            .grid()
            .min_w_0()
            .child(view.clone())
            .on_children_prepainted(move |bounds, window, _| {
                if let [panel] = bounds.as_slice() {
                    geometry.height.set(Some(panel.size.height));
                    geometry.record_visibility(panel, window);
                }
            })
            .into_any_element()
    }
}

#[derive(Default)]
struct PanelGeometry {
    height: Cell<Option<Pixels>>,
    clipped: Cell<bool>,
}

impl PanelGeometry {
    fn record_visibility(&self, bounds: &gpui_kit::Bounds<Pixels>, window: &Window) {
        self.clipped
            .set(!window.content_mask().bounds.intersects(bounds));
    }
}

struct PanelView {
    #[cfg(any(test, feature = "frame-bench"))]
    draws: usize,
    owner: WeakEntity<Dashboard>,
    kind: Panel,
    layout: Option<DashboardLayout>,
    geometry: Rc<PanelGeometry>,
}

impl Render for PanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "frame-bench"))]
        {
            self.draws += 1;
        }
        let content = self
            .layout
            .and_then(|layout| {
                self.owner
                    .update(cx, |dashboard, cx| {
                        dashboard.panel_content(self.kind, layout, window, cx)
                    })
                    .ok()
            })
            .unwrap_or_else(|| div().into_any_element());
        let panel = if self.kind == Panel::Transcript {
            div().size_full().relative().child(content)
        } else if self.geometry.height.get().is_some() {
            div().size_full().grid().grid_cols(1).child(content)
        } else {
            return content;
        };
        if matches!(self.kind, Panel::Scoreboard | Panel::Transcript) {
            let geometry = self.geometry.clone();
            return panel
                .on_prepaint(move |bounds, window, _| geometry.record_visibility(&bounds, window))
                .into_any_element();
        }
        panel.into_any_element()
    }
}

fn visible_panel(
    view: Entity<PanelView>,
    geometry: Rc<PanelGeometry>,
) -> impl IntoElement + gpui_kit::Styled {
    gpui_kit::canvas(
        move |bounds, window, cx| {
            geometry.record_visibility(&bounds, window);
            if geometry.clipped.get() {
                return None;
            }
            let mut panel = view.into_any_element();
            panel.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            Some(panel)
        },
        |_, panel, window, cx| {
            if let Some(mut panel) = panel {
                panel.paint(window, cx);
            }
        },
    )
}
