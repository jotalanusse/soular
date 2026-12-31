use gpui_kit::{Bounds, Pixels, Point, point, size};

use crate::theme::text::TextRole;
use crate::theme::{size, space};

pub(super) const VERTICES: usize = 6;

pub(super) struct Hexagon {
    pub(super) width: Pixels,
    pub(super) height: Pixels,
    pub(super) icon_size: Pixels,
    pub(super) vertices: [Vertex; VERTICES],
}

impl Hexagon {
    pub(super) fn new(available: Pixels, rem: Pixels) -> Self {
        let gap = space::ITEM_GAP.to_pixels(rem);
        let icon_size = size::PORTRAIT + gap * 2.;
        let label_width = size::FORMATION_NAME_WIDTH
            .to_pixels(rem)
            .min(available / 2.);
        let label_height = TextRole::Figure.line_height().to_pixels(rem) + gap;
        let horizontal =
            (available / 4.).min(size::FORMATION_MAX_RADIUS.to_pixels(rem) * 3_f32.sqrt() / 2.);
        let radius = horizontal * 2. / 3_f32.sqrt();
        let width = available.min(horizontal * 2. + icon_size + (label_width + gap) * 2.);
        let height = radius * 2. + icon_size + label_height * 2.;
        let middle = point(width / 2., height / 2.);
        let end = size(label_width, icon_size + label_height);
        let side = size(width / 2. - horizontal + icon_size / 2., icon_size);
        let vertices = [
            (LabelSide::Above, point(Pixels::ZERO, -radius)),
            (LabelSide::Right, point(horizontal, -radius / 2.)),
            (LabelSide::Right, point(horizontal, radius / 2.)),
            (LabelSide::Below, point(Pixels::ZERO, radius)),
            (LabelSide::Left, point(-horizontal, radius / 2.)),
            (LabelSide::Left, point(-horizontal, -radius / 2.)),
        ]
        .map(|(label, offset)| {
            let center = middle + offset;
            let top = center.y - icon_size / 2.;
            let left = center.x - label_width / 2.;
            let bounds = match label {
                LabelSide::Above => Bounds::new(point(left, top - label_height), end),
                LabelSide::Right => Bounds::new(point(width - side.width, top), side),
                LabelSide::Below => Bounds::new(point(left, top), end),
                LabelSide::Left => Bounds::new(point(Pixels::ZERO, top), side),
            };
            Vertex {
                center,
                bounds,
                label,
            }
        });
        Self {
            width,
            height,
            icon_size,
            vertices,
        }
    }
}

pub(super) struct Vertex {
    pub(super) center: Point<Pixels>,
    pub(super) bounds: Bounds<Pixels>,
    pub(super) label: LabelSide,
}

#[derive(Clone, Copy)]
pub(super) enum LabelSide {
    Above,
    Right,
    Below,
    Left,
}
