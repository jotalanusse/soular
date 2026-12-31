use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, BorderStyle, Bounds, Context, DispatchPhase, Div, InteractiveElement as _, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, ScrollEvent, Stateful, Styled as _,
    Window, canvas, div, outline,
};

use soular_analysis::GameTick;
#[cfg(test)]
use soular_analysis::MatchTeam;
use soular_game_data::{Gameplay, ReplayMapArtwork};

use crate::artwork::ReplayGlyph;
use crate::format::Percent;
use crate::theme::border::MAP_STROKE;
use crate::theme::text::{TextRole, TextStyled as _};

use super::super::dashboard::Dashboard;
use super::super::layout::{note_text, panel};
use super::super::marker_geometry::marker_fill;
use super::super::model::PreparedReplay;
use super::super::model::health::HealthLevel;
use super::super::objective_markers::PATRON_GLYPH_RATIO;
use super::super::scroll::ScrollRegion;
use super::super::selection::{Emphasis, Selection};
use super::camera::MAX_ZOOM;
use super::frame::DisplayFrame;
#[cfg(test)]
use super::painted_bounds;
use super::{
    HeroMarker, MapCamera, MapLayer, MapLayers, MapStyle, MarkerImages, MatchMap, PlayerLayout,
    PresenceView, TrailPaths, layers, paint, players, sprite,
};

const BUTTON_STEP: f32 = 0.25;
const WHEEL_ZOOM_PIXELS: f32 = 240.0;

pub(in crate::replay) struct MapPresentation<'a> {
    pub(in crate::replay) min_height: Pixels,
    pub(in crate::replay) scroll: ScrollRegion,
    pub(in crate::replay) layer_picker: &'a gpui_kit::Entity<crate::picker::Picker<MapLayer>>,
    pub(in crate::replay) camera: MapCamera,
    pub(in crate::replay) layers: MapLayers,
    pub(in crate::replay) selection: &'a Selection,
    pub(in crate::replay) player_layout: Rc<RefCell<PlayerLayout>>,
    pub(in crate::replay) marker_images: Rc<RefCell<MarkerImages>>,
    pub(in crate::replay) trail_paths: Rc<RefCell<TrailPaths>>,
    pub(in crate::replay) presence_view: &'a mut PresenceView,
}

pub(super) struct MapPaint {
    pub(super) bubbles: Vec<players::HeroBubble>,
    pub(super) zoom: f32,
    pub(super) frame: DisplayFrame,
    pub(super) artwork: &'static ReplayMapArtwork,
    pub(super) style: MapStyle,
    pub(super) layers: MapLayers,
}

impl MatchMap {
    pub(in crate::replay) fn render(
        &self,
        frame: &DisplayFrame,
        prepared: &Arc<PreparedReplay>,
        presentation: MapPresentation<'_>,
        cx: &mut Context<Dashboard>,
    ) -> Stateful<Div> {
        let style = MapStyle::new(cx);
        let camera = presentation.camera;
        let time = prepared.clock().game_time_at(frame.snapshot.tick);
        let presence = if presentation.layers.visible(MapLayer::Presence) {
            presentation
                .presence_view
                .image(&self.presence, time, presentation.selection, cx)
        } else {
            presentation.presence_view.release(cx);
            None
        };
        let bubbles = presentation.layers.visible(MapLayer::Players).then(|| {
            frame
                .snapshot
                .players
                .iter()
                .map(|&hero| {
                    self.hero_bubble(
                        hero,
                        frame.position.tick,
                        prepared,
                        style,
                        presentation.selection.emphasis(hero.slot),
                    )
                })
                .collect::<Vec<_>>()
        });
        if presentation.layers.visible(MapLayer::Trails) {
            presentation
                .trail_paths
                .borrow_mut()
                .select(presentation.selection);
        }
        let scene = MapPaint {
            bubbles: bubbles.unwrap_or_default(),
            frame: frame.clone(),
            artwork: self.artwork,
            style,
            layers: presentation.layers,
            zoom: camera.zoom,
        };
        let prepared = Arc::clone(prepared);
        let picker = layers::control(presentation.layer_picker);
        let frame = viewport(
            move |terrain, window, app| {
                let Some(map) = &prepared.map else { return };
                let mut images = presentation.marker_images.borrow_mut();
                let terrain = window.pixel_snap_bounds(terrain);
                let snapshot = &scene.frame.snapshot;
                #[cfg(test)]
                painted_bounds::record(window, app, "map-terrain", terrain);
                if let Some(surface) = crate::artwork::terrain(map.surface, terrain, window, app) {
                    paint::surface(window, terrain, surface);
                }
                if let Some(presence) = presence {
                    #[cfg(test)]
                    painted_bounds::record(window, app, "map-presence", terrain);
                    paint::surface(window, terrain, presence);
                }
                let mut cache = presentation.trail_paths.borrow_mut();
                let paths = if scene.layers.visible(MapLayer::Trails) {
                    cache.paths(&map.movement, snapshot.tick, time, terrain)
                } else {
                    &[]
                };
                paint::draw(window, terrain, &scene, paths);
                map.paint_world(terrain, &scene, &mut images, window, app);
                if !scene.bubbles.is_empty()
                    && let Some(positions) = presentation.player_layout.borrow_mut().resolve(
                        &scene.frame,
                        terrain.size.map(|side| side / camera.zoom),
                        camera.zoom,
                        &prepared,
                    )
                {
                    positions.paint(&scene, terrain.origin, &mut images, window, app);
                }
                if scene.layers.visible(MapLayer::TeamStructures) {
                    paint::draw_structures(window, terrain, snapshot, style);
                }
            },
            camera,
            presentation.scroll,
            cx,
        );
        panel("replay-map", "Midtown", Some(picker), cx).child(frame.min_h(presentation.min_height))
    }

    pub(super) fn hero_bubble(
        &self,
        hero: HeroMarker,
        tick: GameTick,
        prepared: &PreparedReplay,
        style: MapStyle,
        emphasis: Emphasis,
    ) -> players::HeroBubble {
        let state = prepared.hero_at(hero.slot, tick);
        let entry = prepared.named_player(hero.slot).filter(|entry| {
            entry
                .hero
                .is_some_and(|definition| definition.id() == hero.hero)
        });
        let rule = entry
            .and_then(|entry| entry.portraits.low_health)
            .or_else(|| {
                Gameplay::from_game_version(prepared.game_version)
                    .and_then(|game| game.low_health_rule(hero.hero))
            });
        let health = state.map(|frame| {
            let health = frame.spectator_health;
            (health, style.health.tint(HealthLevel::new(health, rule)))
        });
        let path = self.portraits.get(&hero.hero).copied();
        players::HeroBubble {
            marker: hero,
            emphasis,
            portrait: path,
            initial: path
                .is_none()
                .then(|| prepared.player_name(hero.slot).chars().next())
                .flatten(),
            health,
        }
    }

    fn paint_world(
        &self,
        bounds: Bounds<Pixels>,
        scene: &MapPaint,
        images: &mut MarkerImages,
        window: &mut Window,
        app: &mut App,
    ) {
        let snapshot = &scene.frame.snapshot;
        let style = scene.style;
        self.markers.paint(scene, bounds, images, window, app);
        if scene.layers.visible(MapLayer::Patrons) {
            for &(position, team) in &snapshot.patrons {
                let (position, radius) =
                    self.patron_pits
                        .map_or((position, style.patron_fallback_radius), |pits| {
                            let (center, radius) = pits[team.index()];
                            (center, bounds.size.width * radius)
                        });
                let frame = sprite::MarkerFrame {
                    center: position.in_bounds(bounds),
                    radius,
                };
                let color = style.team(team);
                frame.disc(color, window);
                let interior = sprite::MarkerFrame {
                    radius: (radius - MAP_STROKE).max(Pixels::ZERO),
                    ..frame
                };
                interior.disc(marker_fill(color, style.surface), window);
                let image = interior.scaled(PATRON_GLYPH_RATIO);
                #[cfg(test)]
                {
                    let (body, art) = match team {
                        MatchTeam::Amber => ("map-amber-patron", "map-amber-patron-image"),
                        MatchTeam::Sapphire => ("map-sapphire-patron", "map-sapphire-patron-image"),
                    };
                    painted_bounds::record(window, app, body, frame.bounds());
                    painted_bounds::record(window, app, art, image.bounds());
                }
                image.paint_glyph(ReplayGlyph::patron(team), color, window, app);
            }
        }
        if snapshot.has_live_mid_boss && scene.layers.visible(MapLayer::MidBoss) {
            let frame = sprite::MarkerFrame {
                center: bounds.center(),
                radius: style.mid_boss_radius,
            };
            #[cfg(test)]
            painted_bounds::record(window, app, "map-mid-boss", frame.bounds());
            frame.paint_glyph(
                ReplayGlyph::MidBoss,
                ReplayGlyph::MidBoss.color(app),
                window,
                app,
            );
        }
    }
}

pub(in crate::replay) fn unavailable(cx: &App) -> Stateful<Div> {
    panel("replay-map-unavailable", "Map unavailable", None, cx)
        .debug_selector(|| "replay-map-unavailable".to_owned())
        .child(note_text(
            "This replay needs a supported map and its artwork bundle.",
            cx,
        ))
}

pub(in crate::replay) fn zoom_text(camera: MapCamera) -> String {
    Percent {
        percent: f64::from(camera.zoom) * 100.,
        decimals: 0,
    }
    .to_string()
}

fn viewport(
    paint: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static,
    camera: MapCamera,
    scroll: ScrollRegion,
    cx: &Context<Dashboard>,
) -> Div {
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let measured = Rc::clone(&bounds);
    let radius = cx.theme().radius;
    let panel_color = cx.theme().group_box;
    let scene = canvas(
        move |viewport, _, _| {
            measured.set(viewport);
            camera.terrain(viewport)
        },
        move |viewport, terrain, window, app| {
            #[cfg(test)]
            painted_bounds::begin(window, app);
            if !window.content_mask().bounds.intersects(&viewport) {
                return;
            }
            paint(terrain, window, app);
            window.paint_quad(
                outline(viewport.dilate(radius), panel_color, BorderStyle::Solid)
                    .border_widths(radius)
                    .corner_radii(radius * 2.),
            );
        },
    )
    .absolute()
    .inset_0()
    .size_full();

    div()
        .relative()
        .w_full()
        .flex_grow(1.)
        .rounded(radius)
        .child(
            interactive(Rc::clone(&bounds), scroll, cx)
                .absolute()
                .inset_0()
                .overflow_hidden()
                .rounded(radius)
                .bg(cx.theme().group_box)
                .child(scene),
        )
        .child(controls(camera, &bounds, cx))
}

fn interactive(
    viewport: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollRegion,
    cx: &Context<Dashboard>,
) -> Stateful<Div> {
    let dashboard = cx.weak_entity();
    div()
        .id("tactical-map")
        .debug_selector(|| "tactical-map".to_owned())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|view, event: &MouseDownEvent, _, _| {
                view.map_camera.drag_from = Some(event.position);
            }),
        )
        .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
            if event.pressed_button == Some(MouseButton::Left) {
                if let Some(previous) = view
                    .map_camera
                    .drag_from
                    .as_mut()
                    .map(|last| std::mem::replace(last, event.position))
                    && view
                        .map_camera
                        .pan_by(event.position - previous, viewport.get())
                {
                    cx.notify();
                }
            } else {
                view.map_camera.drag_from = None;
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|view, _, _, _| view.map_camera.drag_from = None),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|view, _, _, _| view.map_camera.drag_from = None),
        )
        .child(
            canvas(
                move |bounds, window, _| scroll.register(bounds, window),
                move |bounds, hitbox, window, _| {
                    window.on_mouse_event(move |event: &ScrollEvent, phase, window, app| {
                        if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                            return;
                        }
                        app.stop_propagation();
                        let delta = f32::from(
                            event
                                .delta
                                .pixel_delta(crate::theme::size::WHEEL_LINE_HEIGHT)
                                .y,
                        );
                        if delta != 0.0 {
                            let _ = dashboard.update(app, |view, cx| {
                                let camera = &mut view.map_camera;
                                let zoom = camera.zoom * 2.0_f32.powf(delta / WHEEL_ZOOM_PIXELS);
                                if camera.zoom_at(zoom, event.position, bounds) {
                                    cx.notify();
                                }
                            });
                        }
                    });
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
}

fn controls(
    camera: MapCamera,
    viewport: &Rc<Cell<Bounds<Pixels>>>,
    cx: &Context<Dashboard>,
) -> Div {
    let [zoom_out, zoom_in] = [
        (
            "map-zoom-out",
            IconName::Minus,
            -BUTTON_STEP,
            camera.zoom <= 1.0,
        ),
        (
            "map-zoom-in",
            IconName::Plus,
            BUTTON_STEP,
            camera.zoom >= MAX_ZOOM,
        ),
    ]
    .map(|(id, icon, step, disabled)| {
        let viewport = Rc::clone(viewport);
        crate::theme::icon_button(id, icon, crate::theme::ButtonRole::Compact, cx)
            .debug_selector(move || id.to_owned())
            .when(disabled, crate::theme::disabled_button)
            .on_click(cx.listener(move |view, _, _, cx| {
                let bounds = viewport.get();
                view.map_camera
                    .zoom_at(view.map_camera.zoom + step, bounds.center(), bounds);
                cx.notify();
            }))
    });
    let percentage = zoom_text(camera);
    div()
        .debug_selector(|| "map-zoom-controls".to_owned())
        .absolute()
        .bottom(crate::theme::space::SECTION_GAP)
        .right(crate::theme::space::SECTION_GAP)
        .flex()
        .items_center()
        .gap(crate::theme::space::LINE_GAP)
        .p(crate::theme::space::LINE_GAP)
        .bg(cx.theme().group_box)
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .child(zoom_out)
        .child(
            crate::theme::button("map-reset-zoom", crate::theme::ButtonRole::Compact)
                .ghost()
                .debug_selector(|| "map-zoom-percentage".to_owned())
                .w(crate::theme::size::ZOOM_RESET_WIDTH)
                .px(crate::theme::space::LINE_GAP)
                .tooltip("Reset map view")
                .child(div().text_role(TextRole::Note).child(percentage))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.map_camera = MapCamera::default();
                    cx.notify();
                })),
        )
        .child(zoom_in)
}
