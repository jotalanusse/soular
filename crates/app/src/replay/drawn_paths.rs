use gpui::{
    Bounds, ContentMask, Hsla, PaintedPath, Path, PathPaint, Pixels, Point, Scene, point, px, size,
};

pub(super) struct DrawnPath {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) curves: Vec<[Point<Pixels>; 2]>,
}

impl DrawnPath {
    pub(super) fn points(&self) -> impl Iterator<Item = Point<Pixels>> + Clone + '_ {
        self.curves.iter().flatten().copied()
    }
}

pub(super) fn scene_paints(scene: &Scene) -> Vec<PathPaint> {
    let mut paints = Vec::with_capacity(scene.paths.len());
    let (mut curves, mut tiles) = (Vec::new(), Vec::new());
    for path in &scene.paths {
        path.append_to(&mut paints, &mut curves, &mut tiles);
    }
    paints
}

pub(super) fn drawn(path: Path) -> DrawnPath {
    let everything = Bounds::from_corners(
        point(Pixels::MIN, Pixels::MIN),
        point(Pixels::MAX, Pixels::MAX),
    );
    let painted = PaintedPath::new(
        path,
        1.0,
        ContentMask { bounds: everything },
        Hsla::default().into(),
    );
    let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
    painted.append_to(&mut paints, &mut curves, &mut tiles);
    let logical = |x: f32, y: f32| point(px(x), px(y));
    let bounds = paints.first().map_or_else(Bounds::default, |paint| {
        let device = paint.bounds;
        Bounds {
            origin: logical(device.origin.x.0, device.origin.y.0),
            size: size(px(device.size.width.0), px(device.size.height.0)),
        }
    });
    DrawnPath {
        bounds,
        curves: curves
            .iter()
            .map(|curve| {
                [
                    logical(curve.p0.x, curve.p0.y),
                    logical(curve.p1.x, curve.p1.y),
                ]
            })
            .collect(),
    }
}
