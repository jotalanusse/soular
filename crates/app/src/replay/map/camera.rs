use gpui_kit::{Bounds, Pixels, Point, point, size};

pub(super) const MAX_ZOOM: f32 = 3.0;

#[derive(Clone, Copy)]
pub(in crate::replay) struct MapCamera {
    pub(super) zoom: f32,
    pub(super) center: Point<f32>,
    pub(super) drag_from: Option<Point<Pixels>>,
}

impl MapCamera {
    pub(super) fn terrain(self, viewport: Bounds<Pixels>) -> Bounds<Pixels> {
        let side = self.side(viewport);
        let center = self.clamped_center(viewport);
        Bounds::new(
            viewport.center() - point(side * center.x, side * center.y),
            size(side, side),
        )
    }

    fn side(self, viewport: Bounds<Pixels>) -> Pixels {
        viewport.size.width.min(viewport.size.height) * self.zoom
    }

    fn clamped_center(self, viewport: Bounds<Pixels>) -> Point<f32> {
        let side = self.side(viewport);
        let clamp = |center: f32, span: Pixels| {
            let half_view = (span / side / 2.0).min(0.5);
            center.clamp(half_view, 1.0 - half_view)
        };
        point(
            clamp(self.center.x, viewport.size.width),
            clamp(self.center.y, viewport.size.height),
        )
    }

    pub(super) fn zoom_at(
        &mut self,
        zoom: f32,
        pointer: Point<Pixels>,
        viewport: Bounds<Pixels>,
    ) -> bool {
        let zoom = zoom.clamp(1.0, MAX_ZOOM);
        if zoom.to_bits() == self.zoom.to_bits() || viewport.is_empty() {
            return false;
        }
        let delta = pointer - viewport.center();
        let old_side = self.side(viewport);
        let anchor = self.clamped_center(viewport) + point(delta.x / old_side, delta.y / old_side);
        self.zoom = zoom;
        let new_side = self.side(viewport);
        self.center = anchor - point(delta.x / new_side, delta.y / new_side);
        self.center = self.clamped_center(viewport);
        true
    }

    pub(super) fn pan_by(&mut self, delta: Point<Pixels>, viewport: Bounds<Pixels>) -> bool {
        if viewport.is_empty() {
            return false;
        }
        let previous = self.clamped_center(viewport);
        let side = self.side(viewport);
        self.center = previous - point(delta.x / side, delta.y / side);
        self.center = self.clamped_center(viewport);
        self.center != previous
    }
}

impl Default for MapCamera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            center: point(0.5, 0.5),
            drag_from: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;

    use super::*;

    #[test]
    fn rectangular_views_fit_the_map_and_pan_only_past_overflowing_edges() {
        for (width, height) in [(400., 200.), (200., 400.), (200., 200.)] {
            let view = Bounds::new(point(px(31.), px(17.)), size(px(width), px(height)));
            let mut camera = MapCamera::default();
            let fit = camera.terrain(view);
            assert_eq!(fit.center(), view.center());
            assert_eq!(fit.size, size(px(200.), px(200.)));
            assert_eq!(fit.intersect(&view), fit);
            let pointer = view.center() + point(px(25.), px(-25.));
            let world = pointer - fit.origin;
            camera.zoom_at(8., pointer, view);
            assert_eq!(camera.zoom.to_bits(), MAX_ZOOM.to_bits());
            assert_eq!(camera.terrain(view).origin + world * 3., pointer);
            camera.pan_by(point(px(1000.), px(1000.)), view);
            assert_eq!(camera.terrain(view).origin, view.origin);
            camera.pan_by(point(px(-1000.), px(-1000.)), view);
            let error = camera.terrain(view).bottom_right() - view.bottom_right();
            assert!(error.x.abs() < px(0.001) && error.y.abs() < px(0.001));

            camera.zoom_at(1.5, view.center(), view);
            let terrain = camera.terrain(view);
            if view.size.width > terrain.size.width {
                assert_eq!(terrain.center().x, view.center().x);
            }
            if view.size.height > terrain.size.height {
                assert_eq!(terrain.center().y, view.center().y);
            }
            camera.zoom_at(1., pointer, view);
            assert_eq!(camera.terrain(view), fit);
        }
    }
}
