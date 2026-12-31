mod saved;

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, tooltip::Tooltip};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Context, Div, Entity, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point, px, size,
};

use soular_analysis::{GameTick, MatchTeam};

use crate::chart::dotted_columns;
use crate::format::Clock;

use super::charts::PlotHost;
use super::marker_geometry::MarkerSurface;
use super::model::events::{EventRole, ReplayEvent};
use super::model::{MatchTime, PreparedReplay};
use super::objective_markers::EventIcon;
use super::transport::SeekSurface;
use crate::theme::replay_icon::TIMELINE as ICON_SIZE;

pub(super) const EDGE_INSET: Pixels = px(12.);
const MIN_ICON_GAP: Pixels = px(4.);
const MARKER_ROW_HEIGHT: f32 = 22.;
const MARKER_HEIGHT: Pixels = px(MARKER_ROW_HEIGHT);
const MAX_HIT_WIDTH: Pixels = px(24.);
const MAX_STACK_ROWS: usize = 3;
const OVERFLOW_TEXT_SIZE: Pixels = px(11.);
const STACK_INSET: f32 = 4.;
const GUIDE_GAP: f32 = 2.;
const DOT_DIAMETER: f32 = 2.;
const DOT_PITCH: f32 = 3.;
const GUIDE_DOTS: u8 = 3;
const PLAYBACK_GUIDE_HEIGHT: f32 = (GUIDE_DOTS as f32 - 1.) * DOT_PITCH + DOT_DIAMETER;
pub(super) const PLAYBACK_ANNOTATION_HEIGHT: Pixels =
    px(STACK_INSET + MARKER_ROW_HEIGHT + GUIDE_GAP + PLAYBACK_GUIDE_HEIGHT);
pub(super) struct EventTrack {
    markers: Vec<Marker>,
    stacks: RefCell<[Option<StackLayout>; 3]>,
}

impl EventTrack {
    pub(super) fn new(prepared: &PreparedReplay, focused_team: Option<MatchTeam>) -> Rc<Self> {
        Rc::new(Self {
            markers: prepared
                .events
                .iter()
                .filter(|event| event.matches(focused_team))
                .map(|event| Marker::new(event, prepared.elapsed_seconds(event.tick)))
                .collect(),
            stacks: RefCell::default(),
        })
    }

    fn stacks(&self, surface: SeekSurface, time: MatchTime, width: Pixels) -> Rc<[EventStack]> {
        let mut layouts = self.stacks.borrow_mut();
        let cached = &mut layouts[surface.index()];
        if let Some(layout) = cached.as_ref()
            && layout.width == width
        {
            return Rc::clone(&layout.stacks);
        }
        let stacks = self.layout(surface, time, width);
        *cached = Some(StackLayout {
            width,
            stacks: Rc::clone(&stacks),
        });
        stacks
    }

    fn layout(&self, surface: SeekSurface, time: MatchTime, width: Pixels) -> Rc<[EventStack]> {
        let bounds = time_bounds(Bounds::new(point(px(0.), px(0.)), size(width, px(0.))));
        groups(&self.markers, time, bounds)
            .into_iter()
            .map(|group| {
                if surface == SeekSurface::Timeline {
                    return EventStack {
                        x: group.x,
                        hit_width: group.hit_width,
                        indices: vec![group.start],
                        description: None,
                    };
                }
                let indices = group.chart_indices(&self.markers);
                let description = (indices.len() > MAX_STACK_ROWS).then(|| {
                    indices[MAX_STACK_ROWS..]
                        .iter()
                        .map(|&index| self.markers[index].description.as_ref())
                        .collect::<Vec<_>>()
                        .join("\n")
                        .into()
                });
                EventStack {
                    x: group.x,
                    hit_width: group.hit_width,
                    indices,
                    description,
                }
            })
            .collect()
    }
}

struct StackLayout {
    width: Pixels,
    stacks: Rc<[EventStack]>,
}

struct EventStack {
    x: Pixels,
    hit_width: Pixels,
    indices: Vec<usize>,
    description: Option<SharedString>,
}

struct Marker {
    tick: GameTick,
    role: EventRole,
    icon: Option<EventIcon>,
    team: Option<MatchTeam>,
    description: SharedString,
}

impl Marker {
    fn new(event: &ReplayEvent, elapsed_seconds: u64) -> Self {
        let time = Clock(elapsed_seconds);
        let role = event.role.label();
        let description = match event.lane {
            Some(lane) => format!("{time} · {lane} {role}"),
            None => format!("{time} · {role}"),
        };
        Self {
            tick: event.tick,
            role: event.role,
            icon: event.role.icon(event.owner),
            team: event.owner,
            description: description.into(),
        }
    }
}

struct Group {
    start: usize,
    end: usize,
    x: Pixels,
    hit_width: Pixels,
}

impl Group {
    fn chart_indices(&self, markers: &[Marker]) -> Vec<usize> {
        let mut indices: Vec<_> = (self.start..self.end).collect();
        let first = |role| (self.start..self.end).find(|&index| markers[index].role == role);
        let pair = first(EventRole::MidBoss).zip(first(EventRole::Rejuvenator));
        indices.sort_by_key(|&index| {
            let row = match pair {
                Some((boss, _)) if index == boss => 0,
                Some((_, drop)) if index == drop => 1,
                _ => 2,
            };
            (row, markers[index].role)
        });
        indices
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkerTone {
    Rejuvenator,
    Team(MatchTeam),
    MidBoss,
    Rift,
    Neutral,
}

impl MarkerTone {
    fn of(marker: &Marker) -> Self {
        match marker.team {
            Some(team) => Self::Team(team),
            None if marker.role == EventRole::MidBoss => Self::MidBoss,
            None if marker.role == EventRole::Rejuvenator => Self::Rejuvenator,
            None if marker.role == EventRole::Rift => Self::Rift,
            None => Self::Neutral,
        }
    }

    fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Team(team) => crate::theme::color::team(team).accent,
            Self::MidBoss => crate::theme::color::mid_boss(),
            Self::Rift => crate::theme::color::rift(),
            Self::Rejuvenator => crate::theme::color::rejuvenator(),
            Self::Neutral => cx.theme().muted_foreground,
        }
    }
}

struct Guide {
    start: gpui_kit::Point<Pixels>,
    tone: MarkerTone,
}

impl Guide {
    fn new(start: gpui_kit::Point<Pixels>, indices: &[usize], markers: &[Marker]) -> Self {
        let tone = match indices {
            [index] => MarkerTone::of(&markers[*index]),
            _ => MarkerTone::Neutral,
        };
        Self { start, tone }
    }
}

struct SeekTarget<T: PlotHost> {
    view: Entity<T>,
    surface: SeekSurface,
}

pub(super) fn event_markers<T: PlotHost>(
    track: Rc<EventTrack>,
    time: MatchTime,
    surface: SeekSurface,
    cx: &Context<T>,
) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    canvas(
        move |bounds, window, cx| {
            let Some(view) = weak.upgrade() else {
                return (Vec::new(), Vec::new());
            };
            let layouts = track.stacks(surface, time, bounds.size.width);
            let mut guides = Vec::with_capacity(layouts.len());
            let mut markers = Vec::with_capacity(track.markers.len());
            let target = Rc::new(SeekTarget { view, surface });
            for layout in layouts.iter() {
                let indices = &layout.indices;
                let visible = &indices[..indices.len().min(MAX_STACK_ROWS)];
                let x = bounds.left() + layout.x;
                let left = window.pixel_snap(x - layout.hit_width / 2.);
                let width = window.pixel_snap(x + layout.hit_width / 2.) - left;
                let mut y = bounds.top() + px(STACK_INSET);
                for &index in visible {
                    let event = &track.markers[index];
                    let marker = event_marker(event, index, width, &target, cx);
                    let mut marker = marker.into_any_element();
                    marker.prepaint_as_root(point(left, y), AvailableSpace::min_size(), window, cx);
                    markers.push(marker);
                    y += MARKER_HEIGHT;
                }
                if let Some(description) = &layout.description {
                    let mut more =
                        overflow_marker(&indices[visible.len()..], width, description, surface, cx);
                    more.prepaint_as_root(point(left, y), AvailableSpace::min_size(), window, cx);
                    markers.push(more);
                    y += MARKER_HEIGHT;
                }
                guides.push(Guide::new(
                    point(x, y + px(GUIDE_GAP)),
                    indices,
                    &track.markers,
                ));
            }
            (guides, markers)
        },
        move |bounds, (guides, markers), window, cx| {
            match surface {
                SeekSurface::Timeline => paint_playback_guides(&guides, window, cx),
                SeekSurface::Trend | SeekSurface::Difference => {
                    paint_chart_guides(&guides, bounds.bottom(), window, cx);
                }
            }
            for mut marker in markers {
                marker.paint(window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

pub(super) fn time_bounds(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let inset = EDGE_INSET.min(bounds.size.width / 2.);
    Bounds::new(
        point(bounds.left() + inset, bounds.top()),
        size(bounds.size.width - inset * 2., bounds.size.height),
    )
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "logical pixel coordinates use float32"
)]
pub(super) fn tick_x(tick: GameTick, time: MatchTime, bounds: Bounds<Pixels>) -> Pixels {
    bounds.left() + bounds.size.width * time.fraction(tick) as f32
}

fn groups(markers: &[Marker], time: MatchTime, bounds: Bounds<Pixels>) -> Vec<Group> {
    if bounds.size.width <= px(0.) {
        return Vec::new();
    }
    let mut groups: Vec<Group> = Vec::new();
    for (index, marker) in markers.iter().enumerate() {
        let x = tick_x(marker.tick, time, bounds);
        let mut hit_width = MAX_HIT_WIDTH;
        if let Some(last) = groups.last_mut() {
            let separation = x - last.x;
            if separation < ICON_SIZE + MIN_ICON_GAP {
                last.end = index + 1;
                continue;
            }
            hit_width = hit_width.min(separation);
            last.hit_width = last.hit_width.min(hit_width);
        }
        groups.push(Group {
            start: index,
            end: index + 1,
            x,
            hit_width,
        });
    }
    groups
}

const fn marker_ids(surface: SeekSurface) -> (&'static str, &'static str) {
    match surface {
        SeekSurface::Trend => ("trend-event", "trend-overflow"),
        SeekSurface::Difference => ("difference-event", "difference-overflow"),
        SeekSurface::Timeline => ("timeline-event", "timeline-overflow"),
    }
}

fn overflow_marker(
    indices: &[usize],
    hit_width: Pixels,
    description: &SharedString,
    surface: SeekSurface,
    cx: &App,
) -> AnyElement {
    let hidden_events = indices.len();
    let (_, id) = marker_ids(surface);
    let identity = (id, indices[0]);
    let description = description.clone();
    div()
        .id(identity)
        .debug_selector(move || id.to_owned())
        .w(hit_width)
        .h(MARKER_HEIGHT)
        .flex()
        .items_center()
        .justify_center()
        .text_size(OVERFLOW_TEXT_SIZE)
        .text_color(cx.theme().muted_foreground)
        .child(format!("+{hidden_events}"))
        .tooltip(move |window, cx| Tooltip::new(description.clone()).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .into_any_element()
}

fn event_marker<T: PlotHost>(
    event: &Marker,
    index: usize,
    hit_width: Pixels,
    target: &Rc<SeekTarget<T>>,
    cx: &App,
) -> Stateful<Div> {
    let tick = event.tick;
    let description = event.description.clone();
    let target = Rc::clone(target);
    let (id, _) = marker_ids(target.surface);
    div()
        .id((id, index))
        .debug_selector(move || format!("{id}-{tick}"))
        .h(MARKER_HEIGHT)
        .w(hit_width)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .children(event.icon.map(|icon| {
            icon.render(
                icon.timeline_size(),
                MarkerTone::of(event).color(cx),
                MarkerSurface::Timeline,
            )
        }))
        .tooltip(move |window, cx| Tooltip::new(description.clone()).build(window, cx))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            target.view.update(cx, |view, cx| {
                view.scrub_tick(target.surface, tick, cx);
            });
            cx.stop_propagation();
        })
}

fn paint_playback_guides(guides: &[Guide], window: &mut Window, cx: &App) {
    for guide in guides {
        let color = guide.tone.color(cx);
        let diameter = window.pixel_snap(px(DOT_DIAMETER));
        for row in 0..GUIDE_DOTS {
            let origin =
                guide.start + point(-px(DOT_DIAMETER / 2.), px(f32::from(row) * DOT_PITCH));
            window.paint_quad(gpui_kit::quad(
                Bounds::new(window.pixel_snap_point(origin), size(diameter, diameter)),
                diameter / 2.,
                color,
                px(0.),
                color,
                gpui_kit::BorderStyle::Solid,
            ));
        }
    }
}

fn paint_chart_guides(guides: &[Guide], bottom: Pixels, window: &mut Window, cx: &App) {
    for tone in [
        MarkerTone::Neutral,
        MarkerTone::MidBoss,
        MarkerTone::Rejuvenator,
        MarkerTone::Rift,
        MarkerTone::Team(MatchTeam::Amber),
        MarkerTone::Team(MatchTeam::Sapphire),
    ] {
        let columns = guides
            .iter()
            .filter(|guide| guide.tone == tone)
            .map(|guide| guide.start);
        if let Some(path) = dotted_columns(columns, bottom, window) {
            window.paint_path(path, tone.color(cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::drawn_paths::drawn;
    use crate::theme::border::{CHART_DASH_GAP, CHART_DASH_HEIGHT};

    fn event_track(events: &[(u32, EventRole)]) -> EventTrack {
        EventTrack {
            markers: events
                .iter()
                .map(|&(tick, role)| Marker {
                    tick: GameTick(tick),
                    role,
                    icon: None,
                    team: None,
                    description: role.label().into(),
                })
                .collect(),
            stacks: RefCell::default(),
        }
    }

    #[test]
    fn mid_boss_and_rejuvenator_lead_a_shared_chart_stack_at_the_earliest_tick() {
        let time = MatchTime::test_span(GameTick(1_000));
        let track = event_track(&[
            (20, EventRole::Rift),
            (20, EventRole::Rejuvenator),
            (21, EventRole::MidBoss),
            (22, EventRole::Shrine),
            (23, EventRole::Guardian),
            (24, EventRole::Walker),
            (25, EventRole::BaseGuardian),
            (26, EventRole::Patron),
        ]);
        let width = px(300.);
        let playback = track.stacks(SeekSurface::Timeline, time, width);
        assert_eq!(playback.len(), 1);
        assert_eq!(playback[0].indices, [0]);
        assert!(playback[0].description.is_none());
        let bounds = time_bounds(Bounds::new(point(px(0.), px(0.)), size(width, px(0.))));
        for surface in [SeekSurface::Trend, SeekSurface::Difference] {
            let stacks = track.stacks(surface, time, width);
            assert_eq!(stacks.len(), 1);
            assert_eq!(stacks[0].indices, [2, 1, 7, 6, 5, 4, 3, 0]);
            assert_eq!(
                stacks[0].description.as_deref(),
                Some("Base Guardian\nWalker\nGuardian\nShrine\nRift")
            );
            assert_eq!(stacks[0].x, tick_x(GameTick(20), time, bounds));
        }
    }

    #[test]
    fn separating_the_pair_on_resize_restores_each_groups_objective_priority() {
        let time = MatchTime::test_span(GameTick(1_000));
        let track = event_track(&[
            (100, EventRole::MidBoss),
            (101, EventRole::Guardian),
            (150, EventRole::Rejuvenator),
            (151, EventRole::Walker),
        ]);
        let narrow = track.stacks(SeekSurface::Trend, time, px(300.));
        assert_eq!(narrow.len(), 1);
        assert_eq!(narrow[0].indices, [0, 2, 3, 1]);
        let wide = track.stacks(SeekSurface::Trend, time, px(1_000.));
        assert_eq!(wide.len(), 2);
        assert_eq!(wide[0].indices, [1, 0]);
        assert_eq!(wide[1].indices, [3, 2]);
    }

    #[test]
    fn dotted_chart_paths_reach_the_plot_bottom_from_each_stack() {
        let bottom = px(302.);
        let starts = [point(px(24.2), px(24.)), point(px(78.8), px(79.25))];
        let mut cx = gpui::TestAppContext::single();
        let visual = cx.add_empty_window();
        let scale = visual.update(|window, _| window.scale_factor());
        let path = drawn(
            visual
                .update(|window, _| dotted_columns(starts, bottom, window))
                .expect("two chart guides"),
        );
        for start in starts {
            let points: Vec<_> = path
                .points()
                .filter(|p| (p.x - start.x).abs() <= crate::theme::border::HAIRLINE)
                .collect();
            assert!(
                points.iter().all(|p| (p.x * scale - (p.x * scale).round()).abs() <= px(f32::EPSILON * 128.)),
                "dash edges must land on device pixels at scale {scale}, got {points:?}"
            );
            let ys = points.iter().map(|point| point.y);
            let mut last_dash = ys
                .clone()
                .filter(|&y| y >= bottom - CHART_DASH_HEIGHT)
                .collect::<Vec<_>>();
            last_dash.sort_unstable();
            last_dash.dedup();
            assert_eq!(last_dash, [bottom - CHART_DASH_HEIGHT, bottom]);
            let top = ys.clone().min().expect("first dash");
            let end = ys.max().expect("last dash");
            let snapped_start = visual.update(|window, _| window.pixel_snap(start.y));
            let empty_dash = px(0.)..=CHART_DASH_GAP;
            assert!(
                empty_dash.contains(&(top - snapped_start)),
                "first dash at {top:?}"
            );
            assert!(empty_dash.contains(&(bottom - end)), "last dash at {end:?}");
        }
    }

    #[test]
    fn side_by_side_icons_keep_a_four_pixel_gap_and_independent_hit_areas() {
        let markers = [0, 21, 22, 45, 99].map(|tick| Marker {
            tick: GameTick(tick),
            role: EventRole::Guardian,
            icon: None,
            team: None,
            description: "Guardian".into(),
        });
        let time = MatchTime::test_span(GameTick(256));
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(256.), MARKER_HEIGHT));
        let groups = groups(&markers, time, bounds);
        assert_eq!(groups[1].x - groups[0].x - ICON_SIZE, px(4.));
        let actual: Vec<_> = groups
            .iter()
            .map(|g| (g.start..g.end, g.hit_width))
            .collect();
        assert_eq!(
            actual,
            [
                (0..2, px(22.)),
                (2..3, px(22.)),
                (3..4, px(23.)),
                (4..5, px(24.)),
            ]
        );
    }

    #[test]
    fn event_groups_keep_every_tick_and_fit_the_measured_track() {
        let time = MatchTime::test_span(GameTick(1_000));
        let markers = [0, 0, 50, 950, 999, 1_000].map(|tick| Marker {
            tick: GameTick(tick),
            role: EventRole::MidBoss,
            icon: None,
            team: None,
            description: "Mid Boss".into(),
        });
        let bounds = Bounds::new(point(px(10.), px(10.)), size(px(300.), px(40.)));
        let axis = time_bounds(bounds);
        let groups = groups(&markers, time, axis);
        assert_eq!(
            groups
                .iter()
                .flat_map(|group| group.start..group.end)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 5]
        );
        assert!(
            groups
                .iter()
                .all(|group| group.x - group.hit_width / 2. >= bounds.left()
                    && group.x + group.hit_width / 2. <= bounds.right())
        );
        assert!(
            groups.windows(2).all(
                |pair| pair[0].x + pair[0].hit_width / 2. <= pair[1].x - pair[1].hit_width / 2.
            )
        );
        assert!(
            groups
                .iter()
                .all(|group| group.x == tick_x(markers[group.start].tick, time, axis))
        );
        assert_eq!(
            tick_x(GameTick(1_000), time, axis),
            bounds.right() - EDGE_INSET
        );
        assert_eq!(
            Guide::new(point(groups[0].x, px(45.)), &[0, 1], &markers).tone,
            MarkerTone::Neutral
        );
        assert_eq!(
            Guide::new(point(groups[0].x, px(45.)), &[0], &markers).tone,
            MarkerTone::MidBoss
        );
    }
}
