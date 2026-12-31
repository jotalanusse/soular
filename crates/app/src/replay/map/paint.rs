use gpui_kit::{
    Bounds, Corners, Hsla, LineCap, Path, PathBuilder, PathStyle, Pixels, Point, StrokeOptions,
    Window, point, px,
};

use soular_analysis::{GameTick, MatchTeam, ObjectiveKind};

use super::super::lanes::map_color;
use super::super::marker_geometry::{MarkerSurface, StructureShape, marker_fill, paint_circle};
use super::super::selection::Selection;
use super::geometry::{MapRoutes, TrackStroke};
use super::movement::{Movement, MovementSample, Trail};
use super::{MapPaint, MapStyle};
use crate::theme::border::MAP_STROKE;
use crate::theme::replay_icon;

const CORNER_FRACTION: f32 = 0.2;

#[derive(Default)]
pub(in crate::replay) struct TrailPaths {
    bounds: Bounds<Pixels>,
    tick: Option<GameTick>,
    selection: Selection,
    paths: Vec<(MatchTeam, Path)>,
    #[cfg(test)]
    pub(super) builds: usize,
}

impl TrailPaths {
    pub(super) fn select(&mut self, selection: &Selection) {
        if &self.selection != selection {
            self.selection.clone_from(selection);
            self.tick = None;
        }
    }

    pub(super) fn paths(
        &mut self,
        movement: &Movement,
        tick: GameTick,
        time: f32,
        bounds: Bounds<Pixels>,
    ) -> &[(MatchTeam, Path)] {
        if self.bounds != bounds || self.tick != Some(tick) {
            self.bounds = bounds;
            self.tick = Some(tick);
            self.paths.clear();
            for trail in movement.trails(tick, time, &self.selection) {
                self.paths
                    .extend(trail_paths(&trail, bounds).map(|path| (trail.team, path)));
            }
            #[cfg(test)]
            {
                self.builds += 1;
            }
        }
        &self.paths
    }
}

pub(super) fn surface(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    image: std::sync::Arc<gpui_kit::RenderImage>,
) {
    if window
        .paint_image(bounds, bounds, Corners::default(), image, 0, false)
        .is_err()
    {
        crate::artwork::failure::SURFACE.report();
    }
}

pub(super) fn draw(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    scene: &MapPaint,
    trails: &[(MatchTeam, Path)],
) {
    for (team, path) in trails {
        let color = scene
            .style
            .team(*team)
            .opacity(crate::theme::opacity::TRAIL);
        window.paint_path(path.clone(), color);
    }
    if scene.layers.visible(super::MapLayer::Ziplines) {
        draw_routes(window, bounds, scene);
    }
    let style = &scene.style;
    if scene.layers.visible(super::MapLayer::Troopers) {
        let diameter = style.trooper_radius * 2.0;
        for &trooper in &scene.frame.snapshot.troopers {
            let center = scene
                .frame
                .trooper_position(trooper, bounds, diameter * scene.zoom);
            dot(
                window,
                center,
                style.trooper_radius,
                style.team(trooper.team),
            );
        }
    }
}

pub(super) fn dot(window: &mut Window, center: Point<Pixels>, radius: Pixels, color: Hsla) {
    paint_circle(window, center, radius, PathBuilder::fill(), color);
}

pub(super) fn circle_point(center: Point<Pixels>, radius: Pixels, angle: f32) -> Point<Pixels> {
    point(
        center.x + radius * angle.cos(),
        center.y + radius * angle.sin(),
    )
}

pub(super) fn draw_structures(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    snapshot: &super::MapSnapshot,
    style: MapStyle,
) {
    for &(position, kind, team) in &snapshot.structures {
        let color = team.map_or(style.unclaimed, |team| style.team(team));
        let (shape, side) = match kind {
            ObjectiveKind::Guardian => (StructureShape::Triangle, replay_icon::GUARDIAN),
            ObjectiveKind::Walker => (StructureShape::Square, replay_icon::WALKER),
            ObjectiveKind::BaseGuardian => (StructureShape::Circle, replay_icon::BASE_GUARDIAN),
            ObjectiveKind::DestroyableBuilding => (StructureShape::Pentagon, replay_icon::SHRINE),
            ObjectiveKind::Patron | ObjectiveKind::MidBoss | ObjectiveKind::BaseSentry => continue,
        };
        shape.paint(
            window,
            position.in_bounds(bounds),
            side,
            (color, marker_fill(color, style.surface)),
            MarkerSurface::Map,
        );
    }
}

pub(super) fn trail_paths<'a>(
    trail: &'a Trail<'_>,
    bounds: Bounds<Pixels>,
) -> impl Iterator<Item = Path> + 'a {
    trail
        .samples
        .chunk_by(|from, to| from.point.is_some() && to.point.is_some() && !to.is_segment_start)
        .filter_map(move |segment| trail_path(segment, trail.start, bounds))
}

fn draw_routes(window: &mut Window, bounds: Bounds<Pixels>, scene: &MapPaint) {
    let style = &scene.style;
    for (stroke, paths) in &scene.frame.snapshot.routes.tracks {
        let mut path = PathBuilder::stroke(MAP_STROKE);
        let color = match stroke {
            TrackStroke::Unclaimed => {
                path = path.dash_array(&style.unclaimed_dashes);
                style.unclaimed
            }
            TrackStroke::Lane(lane) => {
                let Some(&color) = scene.artwork.lane_colors.get(lane) else {
                    continue;
                };
                map_color(color)
            }
        };
        for points in paths {
            if let Some((first, rest)) = points.split_first() {
                path.move_to(first.in_bounds(bounds));
                for point in rest {
                    path.line_to(point.in_bounds(bounds));
                }
            }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
    for &position in &scene.frame.snapshot.routes.unclaimed_nodes {
        dot(
            window,
            position.in_bounds(bounds),
            MAP_STROKE / 2.,
            style.unclaimed,
        );
    }
    draw_fronts(window, bounds, &scene.frame.snapshot.routes, style);
}

fn draw_fronts(window: &mut Window, bounds: Bounds<Pixels>, routes: &MapRoutes, style: &MapStyle) {
    for front in &routes.fronts {
        let [start, end] = front.bar(bounds, style.front_bar_length);
        for (width, color) in [
            (style.front_bar_width + px(0.8), style.surface),
            (style.front_bar_width, style.team(front.team)),
        ] {
            let mut path = PathBuilder::stroke(width);
            path.move_to(start);
            path.line_to(end);
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
    }
}

fn trail_path(segment: &[MovementSample], start: f32, bounds: Bounds<Pixels>) -> Option<Path> {
    let [from, to, rest @ ..] = segment else {
        return None;
    };
    let mut previous = from.point?.in_bounds(bounds);
    let mut middle = to.point?.in_bounds(bounds);
    let mut remaining = rest
        .iter()
        .filter_map(|sample| sample.point.map(|point| point.in_bounds(bounds)));
    if from.time < start {
        if to.time > start {
            previous += (middle - previous) * ((start - from.time) / (to.time - from.time));
        } else {
            previous = middle;
            middle = remaining.next()?;
        }
    }

    let options = StrokeOptions {
        line_width: MAP_STROKE.into(),
        line_cap: LineCap::Round,
        ..StrokeOptions::default()
    };
    let mut path = PathBuilder::default().with_style(PathStyle::Stroke(options));
    path.move_to(previous);
    for next in remaining {
        path.line_to(middle + (previous - middle) * CORNER_FRACTION);
        path.curve_to(middle + (next - middle) * CORNER_FRACTION, middle);
        previous = middle;
        middle = next;
    }
    path.line_to(middle);
    path.build().ok()
}
