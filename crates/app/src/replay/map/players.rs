use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use gpui_kit::{
    App, Bounds, Hsla, PathBuilder, Pixels, Point, Size, TextAlign, Window, point, px, size,
};

use soular_analysis::{EntityInstance, GameTick, Health};

use super::super::model::{PreparedReplay, ReplayPosition};
use super::super::selection::Emphasis;
use super::frame::DisplayFrame;
use super::placement::{self, Bubble, PlacementMode, SpringStep};
use super::sprite::MarkerFrame;
use super::{HeroMarker, MapSnapshot, MapStyle, MatchMap, paint};
use crate::replay::marker_geometry::{marker_fill, paint_circle};

const PORTRAIT_RADIUS: f32 = 12.0;
const PORTRAIT_PADDING: f32 = 2.0;
pub(super) const PORTRAIT_SIDE: Pixels = px((PORTRAIT_RADIUS - PORTRAIT_PADDING) * 2.);
const TEAM_RIM: f32 = 1.5;
const HEALTH_STROKE: f32 = 2.5;
const BUBBLE_RADIUS: Pixels = px(PORTRAIT_RADIUS + TEAM_RIM + HEALTH_STROKE);

#[derive(Default)]
pub(in crate::replay) struct PlayerLayout {
    viewport: Option<BubbleViewport>,
    visible_start: Option<GameTick>,
    simulated: Option<SimulatedLayout>,
    displayed: Option<(ReplayPosition, PlacementMode, Rc<PlayerPositions>)>,
}

impl PlayerLayout {
    pub(in crate::replay) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(in crate::replay) fn reset_at(&mut self, tick: GameTick) {
        self.reset();
        self.visible_start = Some(tick);
    }

    pub(super) fn resolve(
        &mut self,
        frame: &DisplayFrame,
        size: Size<Pixels>,
        zoom: f32,
        prepared: &PreparedReplay,
    ) -> Option<Rc<PlayerPositions>> {
        let viewport = BubbleViewport { size, zoom };
        if self.viewport.is_some_and(|prior| prior != viewport) {
            self.reset_at(frame.position.tick);
        }
        self.viewport = Some(viewport);
        if let Some((position, placement, pose)) = &self.displayed
            && *position == frame.position
            && *placement == frame.placement
        {
            return Some(Rc::clone(pose));
        }

        let pose = match frame.placement {
            PlacementMode::Fixed => PlayerPositions::place(
                &frame.snapshot.players,
                viewport,
                |hero| {
                    frame.hero_position(
                        hero,
                        viewport.terrain_bounds(),
                        viewport.continuity_distance(),
                    )
                },
                None,
            )?,
            PlacementMode::Playback { start } => {
                let current_tick = frame.position.tick;
                self.visible_start.take_if(|tick| *tick > current_tick);
                let start = start.max(self.visible_start.unwrap_or(start));
                let committed = self.simulate(start, &frame.snapshot, viewport, prepared)?;
                if let Some(following) = &frame.following {
                    if committed.following.is_none() {
                        committed.following = PlayerPositions::place(
                            &following.players,
                            viewport,
                            |hero| hero.position.in_bounds(viewport.terrain_bounds()),
                            Some((&committed.pose, prepared.time.tick_seconds())),
                        );
                    }
                    committed
                        .pose
                        .interpolate(committed.following.as_deref()?, frame, viewport)
                } else {
                    Rc::clone(&committed.pose)
                }
            }
        };
        self.displayed = Some((frame.position, frame.placement, Rc::clone(&pose)));
        Some(pose)
    }

    fn simulate(
        &mut self,
        start: GameTick,
        current: &MapSnapshot,
        viewport: BubbleViewport,
        prepared: &PreparedReplay,
    ) -> Option<&mut SimulatedLayout> {
        let map = prepared.map.as_ref()?;
        if self
            .simulated
            .as_ref()
            .is_none_or(|simulated| simulated.start != start || simulated.tick > current.tick)
        {
            self.simulated = Some(SimulatedLayout {
                start,
                tick: start,
                pose: Self::place_at(start, current, viewport, map, None)?,
                following: None,
            });
        }
        let simulated = self.simulated.as_mut()?;
        while simulated.tick < current.tick {
            let tick = GameTick(simulated.tick.0 + 1);
            let seconds = if prepared.is_paused_at(tick) {
                0.0
            } else {
                prepared.time.tick_seconds()
            };
            simulated.pose = if let Some(following) = simulated.following.take() {
                following
            } else {
                Self::place_at(
                    tick,
                    current,
                    viewport,
                    map,
                    Some((&simulated.pose, seconds)),
                )?
            };
            simulated.tick = tick;
        }
        Some(simulated)
    }

    fn place_at(
        tick: GameTick,
        current: &MapSnapshot,
        viewport: BubbleViewport,
        map: &MatchMap,
        previous: Option<(&Rc<PlayerPositions>, f64)>,
    ) -> Option<Rc<PlayerPositions>> {
        let queried;
        let players = if tick == current.tick {
            &current.players
        } else {
            queried = map.players_at(tick)?;
            &queried
        };
        PlayerPositions::place(
            players,
            viewport,
            |hero| hero.position.in_bounds(viewport.terrain_bounds()),
            previous,
        )
    }
}

pub(super) struct PlayerPositions {
    poses: Vec<(EntityInstance, u8)>,
    pub(super) anchors: Vec<Point<Pixels>>,
    pub(super) bubbles: Vec<Bubble>,
    full_scale: f32,
}

impl PlayerPositions {
    fn place(
        players: &[HeroMarker],
        viewport: BubbleViewport,
        project: impl Fn(HeroMarker) -> Point<Pixels>,
        previous: Option<(&Rc<Self>, f64)>,
    ) -> Option<Rc<Self>> {
        let (poses, anchors): (Vec<_>, Vec<_>) = players
            .iter()
            .map(|&hero| (hero.pose_key(), project(hero)))
            .unzip();
        if let Some((previous, 0.0)) = previous
            && previous.poses == poses
            && previous.anchors == anchors
        {
            return Some(Rc::clone(previous));
        }
        let prior = previous
            .filter(|(_, seconds)| *seconds > 0.0)
            .map(|(previous, seconds)| {
                (
                    previous.spring_offsets(&poses, &anchors, viewport.continuity_distance()),
                    seconds,
                )
            });
        let (bubbles, full_scale) = placement::place(
            &anchors,
            viewport.terrain_bounds(),
            BUBBLE_RADIUS,
            prior.as_ref().map(|(offsets, seconds)| SpringStep {
                offsets,
                elapsed: std::time::Duration::from_secs_f64(*seconds),
            }),
        )?;
        Some(Rc::new(Self {
            poses,
            anchors,
            bubbles,
            full_scale,
        }))
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "the unit interval is projected into GPUI coordinates"
    )]
    fn interpolate(&self, next: &Self, frame: &DisplayFrame, viewport: BubbleViewport) -> Rc<Self> {
        let fraction = frame.position.subtick as f32;
        let continuity_distance = viewport.continuity_distance();
        let anchors = frame
            .snapshot
            .players
            .iter()
            .map(|&hero| frame.hero_position(hero, viewport.terrain_bounds(), continuity_distance))
            .collect();
        let mut bubbles = self.bubbles.clone();
        for (index, bubble) in bubbles.iter_mut().enumerate() {
            if let Some(following) = next
                .poses
                .iter()
                .position(|entity| *entity == self.poses[index])
                && (next.anchors[following] - self.anchors[index]).magnitude()
                    <= f64::from(continuity_distance)
            {
                bubble.center += (next.bubbles[following].center - bubble.center) * fraction;
            }
        }
        placement::resize(&mut bubbles, self.full_scale, BUBBLE_RADIUS);
        Rc::new(Self {
            poses: self.poses.clone(),
            anchors,
            bubbles,
            full_scale: self.full_scale,
        })
    }

    fn spring_offsets(
        &self,
        poses: &[(EntityInstance, u8)],
        anchors: &[Point<Pixels>],
        continuity_distance: Pixels,
    ) -> Vec<Option<Point<Pixels>>> {
        poses
            .iter()
            .zip(anchors)
            .map(|(entity, &anchor)| {
                let index = self.poses.iter().position(|previous| previous == entity)?;
                let travel = (anchor - self.anchors[index]).magnitude();
                (travel <= f64::from(continuity_distance))
                    .then(|| self.bubbles[index].center - self.anchors[index])
            })
            .collect()
    }

    pub(super) fn paint(
        &self,
        scene: &super::MapPaint,
        origin: Point<Pixels>,
        images: &mut super::MarkerImages,
        window: &mut Window,
        app: &mut App,
    ) {
        let bubbles = &scene.bubbles;
        let style = scene.style;
        debug_assert!(
            bubbles
                .iter()
                .map(|bubble| bubble.marker.pose_key())
                .eq(self.poses.iter().copied())
        );
        draw_tethers(window, origin, self, bubbles, style.unclaimed);
        for (bubble, pose) in bubbles.iter().zip(&self.bubbles) {
            let frame = MarkerFrame {
                center: origin + pose.center,
                radius: BUBBLE_RADIUS * pose.scale,
            };
            bubble.paint(frame, style, images, window, app);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct HeroBubble {
    pub(super) marker: HeroMarker,
    pub(super) emphasis: Emphasis,
    pub(super) portrait: Option<&'static str>,
    pub(super) initial: Option<char>,
    pub(super) health: Option<(Health, Hsla)>,
}

impl HeroBubble {
    pub(super) fn paint(
        &self,
        frame: MarkerFrame,
        style: MapStyle,
        images: &mut super::MarkerImages,
        window: &mut Window,
        app: &mut App,
    ) {
        const FULL_RADIUS: f32 = PORTRAIT_RADIUS + TEAM_RIM + HEALTH_STROKE;
        let team = frame.scaled((PORTRAIT_RADIUS + TEAM_RIM) / FULL_RADIUS);
        let portrait = frame.scaled(PORTRAIT_RADIUS / FULL_RADIUS);
        let image = frame.scaled((PORTRAIT_RADIUS - PORTRAIT_PADDING) / FULL_RADIUS);
        let color = style.team(self.marker.team);
        if let Some((health, tint)) = self.health
            && let Some(maximum) = health.maximum
        {
            let stroke = frame.radius - team.radius;
            let color = self.emphasis.color(tint);
            paint_circle(
                window,
                frame.center,
                frame.radius - stroke / 2.,
                PathBuilder::stroke(stroke),
                if health.current >= maximum.get() {
                    color
                } else {
                    style.track
                }
                .opacity(self.emphasis.opacity()),
            );
            if health.current > 0 && health.current < maximum.get() {
                let ratio = f64::from(health.current) / f64::from(maximum.get());
                arc(
                    window,
                    frame.center,
                    frame.radius - stroke / 2.,
                    stroke,
                    ratio,
                    color.opacity(self.emphasis.opacity()),
                );
            }
        }
        team.disc(
            self.emphasis.color(color).opacity(self.emphasis.opacity()),
            window,
        );
        portrait.disc(
            self.emphasis
                .color(marker_fill(color, style.surface))
                .opacity(self.emphasis.opacity()),
            window,
        );
        #[cfg(test)]
        super::painted_bounds::record(window, app, "map-player", portrait.bounds());
        if let Some(path) = self.portrait {
            #[cfg(test)]
            super::painted_bounds::record(window, app, "map-player-image", image.bounds());
            let style = if matches!(self.emphasis, Emphasis::Muted) {
                super::sprite::SpriteStyle::MutedHero
            } else {
                super::sprite::SpriteStyle::Hero
            };
            images.paint(image, path, style, window, app);
        } else if let Some(initial) = self.initial {
            let text = initial.to_string();
            let mut run = window.text_style().to_run(text.len());
            run.color = self
                .emphasis
                .color(run.color)
                .opacity(self.emphasis.opacity());
            let font_size = crate::theme::text::TextRole::Figure
                .size()
                .to_pixels(window.rem_size())
                * (frame.radius / BUBBLE_RADIUS);
            let line = window
                .text_system()
                .shape_line(text.into(), font_size, &[run], None);
            if line
                .paint(
                    frame.center - point(line.width / 2., font_size / 2.),
                    font_size,
                    TextAlign::Left,
                    None,
                    window,
                    app,
                )
                .is_err()
            {
                crate::artwork::failure::INITIAL.report();
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct BubbleViewport {
    size: Size<Pixels>,
    zoom: f32,
}

impl BubbleViewport {
    fn terrain_bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(0.0), px(0.0)),
            size(self.size.width * self.zoom, self.size.height * self.zoom),
        )
    }

    fn continuity_distance(self) -> Pixels {
        BUBBLE_RADIUS * 2.0 * self.zoom
    }
}

struct SimulatedLayout {
    start: GameTick,
    tick: GameTick,
    pose: Rc<PlayerPositions>,
    following: Option<Rc<PlayerPositions>>,
}

fn draw_tethers(
    window: &mut Window,
    origin: Point<Pixels>,
    poses: &PlayerPositions,
    bubbles: &[HeroBubble],
    color: Hsla,
) {
    for emphasis in [Emphasis::Muted, Emphasis::Full] {
        let mut path = PathBuilder::stroke(px(1.0));
        for ((bubble, pose), anchor) in bubbles.iter().zip(&poses.bubbles).zip(&poses.anchors) {
            if bubble.emphasis == emphasis && *anchor != pose.center {
                path.move_to(origin + *anchor);
                path.line_to(origin + pose.center);
            }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, emphasis.color(color).opacity(emphasis.opacity()));
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the bounded arc angle is painted in f32"
)]
fn arc(
    window: &mut Window,
    center: Point<Pixels>,
    radius: Pixels,
    stroke: Pixels,
    fraction: f64,
    color: Hsla,
) {
    let angle = TAU * fraction as f32;
    let middle = paint::circle_point(center, radius, angle / 2.0 - FRAC_PI_2);
    let end = paint::circle_point(center, radius, angle - FRAC_PI_2);
    let radii = point(radius, radius);
    let mut path = PathBuilder::stroke(stroke);
    path.move_to(paint::circle_point(center, radius, -FRAC_PI_2));
    path.arc_to(radii, px(0.), false, true, middle);
    path.arc_to(radii, px(0.), false, true, end);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
