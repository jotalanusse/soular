use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::LazyLock;

use gpui_kit::{Bounds, Hsla, PathBuilder, Pixels, Point, Window, point, size};

static TRIANGLE: LazyLock<[Point<f32>; 3]> = LazyLock::new(|| regular_vertices(TAU / 3.));
static PENTAGON: LazyLock<[Point<f32>; 5]> = LazyLock::new(|| regular_vertices(TAU / 5.));

#[derive(Clone, Copy)]
pub(super) enum MarkerSurface {
    Map,
    Timeline,
    Transcript,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StructureShape {
    Triangle,
    Square,
    Circle,
    Pentagon,
}

impl StructureShape {
    pub(super) fn paint(
        self,
        window: &mut Window,
        center: Point<Pixels>,
        side: Pixels,
        (color, interior): (Hsla, Hsla),
        surface: MarkerSurface,
    ) {
        let contours = self.contours(center, side, surface);
        for (contour, tint) in contours.into_iter().zip([color, interior]) {
            if let Ok(path) = contour.build() {
                window.paint_path(path, tint);
            }
        }
    }

    fn contours(
        self,
        center: Point<Pixels>,
        side: Pixels,
        surface: MarkerSurface,
    ) -> [PathBuilder; 2] {
        const SVG_STROKE_RATIO: f32 = 2. / 24.;
        let stroke = match surface {
            MarkerSurface::Map => crate::theme::border::MAP_STROKE,
            MarkerSurface::Timeline => crate::theme::replay_icon::TIMELINE * SVG_STROKE_RATIO,
            MarkerSurface::Transcript => crate::theme::size::OBJECTIVE_ARTWORK * SVG_STROKE_RATIO,
        };
        let corner_radii = [stroke + stroke / 2., stroke / 2.];

        match self {
            Self::Circle => [side / 2., side / 2. - stroke].map(|radius| {
                let mut path = PathBuilder::fill();
                circle(&mut path, center, radius);
                path
            }),
            Self::Square => rounded_contours(
                &[
                    point(-1., -1.),
                    point(1., -1.),
                    point(1., 1.),
                    point(-1., 1.),
                ],
                center,
                side,
                surface,
                corner_radii,
            ),
            Self::Triangle => rounded_contours(&TRIANGLE, center, side, surface, corner_radii),
            Self::Pentagon => rounded_contours(&PENTAGON, center, side, surface, corner_radii),
        }
    }
}

pub(super) fn paint_circle(
    window: &mut Window,
    center: Point<Pixels>,
    radius: Pixels,
    mut path: PathBuilder,
    color: Hsla,
) {
    if radius <= Pixels::ZERO {
        return;
    }
    circle(&mut path, center, radius);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub(super) fn marker_fill(color: Hsla, surface: Hsla) -> Hsla {
    surface.blend(color.opacity(crate::theme::opacity::MARKER_FILL))
}

pub(super) fn centered_square(center: Point<Pixels>, side: Pixels) -> Bounds<Pixels> {
    let inset = side / 2.0;
    Bounds::new(center - point(inset, inset), size(side, side))
}

fn regular_vertices<const N: usize>(step: f32) -> [Point<f32>; N] {
    let mut angle = -FRAC_PI_2;
    std::array::from_fn(|_| {
        let (y, x) = angle.sin_cos();
        angle += step;
        point(x, y)
    })
}

fn rounded_contours<const N: usize>(
    vertices: &[Point<f32>; N],
    center: Point<Pixels>,
    side: Pixels,
    surface: MarkerSurface,
    radii: [Pixels; 2],
) -> [PathBuilder; 2] {
    let min = vertices
        .iter()
        .copied()
        .fold(vertices[0], |a, b| point(a.x.min(b.x), a.y.min(b.y)));
    let max = vertices
        .iter()
        .copied()
        .fold(vertices[0], |a, b| point(a.x.max(b.x), a.y.max(b.y)));
    let extent = max - min;
    let ink = match surface {
        MarkerSurface::Map => Bounds::from_corners(
            center + min.map(|v| side * (v / 2.)),
            center + max.map(|v| side * (v / 2.)),
        ),
        MarkerSurface::Timeline => centered_square(center, side),
        MarkerSurface::Transcript => {
            let height = side * (extent.y / extent.x);
            Bounds::new(center - point(side / 2., height / 2.), size(side, height))
        }
    };
    let core = ink.inset(radii[0]);
    let corners = vertices.map(|v| {
        core.origin
            + point(
                core.size.width * ((v.x - min.x) / extent.x),
                core.size.height * ((v.y - min.y) / extent.y),
            )
    });
    let normals: [_; N] = std::array::from_fn(|i| {
        let edge = corners[(i + 1) % N] - corners[i];
        let edge = edge.map(f32::from);
        let edge_length = edge.x.hypot(edge.y);
        point(edge.y / edge_length, -edge.x / edge_length)
    });
    radii.map(|radius| {
        let mut path = PathBuilder::fill();
        let offset = |i: usize| normals[i].map(|v| radius * v);
        path.move_to(corners[0] + offset(N - 1));
        for i in 0..N {
            path.arc_to(
                point(radius, radius),
                Pixels::ZERO,
                false,
                true,
                corners[i] + offset(i),
            );
            path.line_to(corners[(i + 1) % N] + offset(i));
        }
        path.close();
        path
    })
}

fn circle(path: &mut PathBuilder, center: Point<Pixels>, radius: Pixels) {
    let offset = point(radius, Pixels::ZERO);
    let radii = point(radius, radius);
    path.move_to(center - offset);
    path.arc_to(radii, Pixels::ZERO, false, true, center + offset);
    path.arc_to(radii, Pixels::ZERO, false, true, center - offset);
    path.close();
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;
    use soular_test_support::TestResult;

    use super::*;
    use crate::replay::drawn_paths::drawn;

    #[test]
    fn event_polygons_keep_the_minimap_aspect_ratio_and_center_their_ink() -> TestResult {
        let center = point(px(32.), px(20.));
        let side = px(16.);
        for shape in [StructureShape::Triangle, StructureShape::Pentagon] {
            let bounds = |surface| -> TestResult<_> {
                let [outline, _] = shape.contours(center, side, surface);
                Ok(drawn(outline.build()?).bounds)
            };
            let map = bounds(MarkerSurface::Map)?;
            let event = bounds(MarkerSurface::Transcript)?;
            assert!((event.size.width - side).abs() < px(0.05));
            let expected_height = side * (map.size.height / map.size.width);
            assert!((event.size.height - expected_height).abs() < px(0.05));
            assert!((event.center().x - center.x).abs() < px(0.05));
            assert!((event.center().y - center.y).abs() < px(0.05));
        }
        Ok(())
    }

    #[test]
    fn structure_outlines_use_each_surfaces_stroke_and_keep_their_footprints() -> TestResult {
        let center = point(px(23.75), px(31.25));
        for (surface, side, stroke) in [
            (MarkerSurface::Map, px(8.), px(1.5)),
            (MarkerSurface::Map, px(12.), px(1.5)),
            (MarkerSurface::Map, px(18.), px(1.5)),
            (MarkerSurface::Timeline, px(12.), px(1.5)),
            (MarkerSurface::Transcript, px(16.), px(28. / 12.)),
        ] {
            for shape in [
                StructureShape::Triangle,
                StructureShape::Square,
                StructureShape::Circle,
                StructureShape::Pentagon,
            ] {
                let [outline, interior] = shape.contours(center, side, surface);
                let outer = drawn(outline.build()?);
                let inner = drawn(interior.build()?);
                let expected_inner = outer.bounds.inset(stroke);
                assert!(
                    (inner.bounds.origin - expected_inner.origin).magnitude() < 0.05,
                    "{shape:?} {side:?}"
                );
                assert!(
                    (inner.bounds.bottom_right() - expected_inner.bottom_right()).magnitude()
                        < 0.05
                );
                if matches!(surface, MarkerSurface::Timeline)
                    || matches!(shape, StructureShape::Square | StructureShape::Circle)
                {
                    let expected = centered_square(center, side);
                    assert!((outer.bounds.origin - expected.origin).magnitude() < 0.05);
                    assert!(
                        (outer.bounds.bottom_right() - expected.bottom_right()).magnitude() < 0.05
                    );
                }
                assert!(
                    outer.curves.len() > 5 && inner.curves.len() > 5,
                    "{shape:?} requires rounded inner and outer contours"
                );
            }
        }
        Ok(())
    }
}
