use std::collections::BTreeMap;

use gpui_kit::{App, Bounds, PathBuilder, Pixels, Window};

use soular_analysis::{GameTick, RiftPhase, WorldObjectives, WorldPosition};
use soular_game_data::{ObjectiveIcon, ReplayMapArtwork};

use super::{
    MapLayer, MapLayers, MapPoint, MapStyle, MapTransform,
    sprite::{MarkerFrame, SpriteStyle},
};
use crate::replay::marker_geometry::paint_circle;
use crate::replay::objective_markers::{ObjectiveArtwork, bridge_buff_icon};
use crate::theme::border::MAP_STROKE;

pub(super) struct ObjectiveMarkers {
    camp_icons: BTreeMap<[u32; 3], ObjectiveIcon>,
    icons: BTreeMap<ObjectiveIcon, ObjectiveArtwork>,
    neutral_shops: Vec<Marker>,
    rift_radius_fraction: Option<f32>,
}

impl ObjectiveMarkers {
    pub(super) fn new(artwork: &ReplayMapArtwork, transform: MapTransform) -> Self {
        Self {
            camp_icons: artwork
                .neutral_camps
                .iter()
                .map(|camp| {
                    (
                        position_key(authored_position(camp.position_units)),
                        camp.icon,
                    )
                })
                .collect(),
            icons: ObjectiveIcon::ALL
                .into_iter()
                .filter_map(|icon| Some((icon, ObjectiveArtwork::new(artwork, icon)?)))
                .collect(),
            neutral_shops: artwork
                .shop_positions_units
                .iter()
                .map(|&site| {
                    Marker::new(
                        ObjectiveIcon::Shop,
                        transform.project(authored_position(site)),
                    )
                })
                .collect(),
            rift_radius_fraction: artwork
                .rift_radius_units
                .map(|radius| transform.distance_fraction(radius)),
        }
    }

    pub(super) fn snapshot(
        &self,
        world: Option<&WorldObjectives>,
        tick: GameTick,
        transform: MapTransform,
    ) -> Vec<Marker> {
        let mut markers = self.neutral_shops.clone();
        if let Some(frame) = world.and_then(|world| world.frame_at(tick)) {
            markers.extend(
                frame
                    .lane_shops
                    .into_iter()
                    .map(|shop| Marker::new(ObjectiveIcon::Shop, transform.project(shop.position))),
            );
            markers.extend(frame.live_camps.into_iter().filter_map(|site| {
                let icon = *self.camp_icons.get(&position_key(site))?;
                Some(Marker::new(icon, transform.project(site)))
            }));
            markers.extend(frame.bridge_buffs.into_iter().map(|buff| {
                Marker::new(
                    bridge_buff_icon(buff.kind),
                    transform.project(buff.position),
                )
            }));
            markers.extend(frame.rift.map(|rift| Marker {
                icon: ObjectiveIcon::Rift,
                position: transform.project(rift.position),
                rift_phase: Some(rift.phase),
            }));
        }
        markers
    }

    pub(super) fn paint(
        &self,
        scene: &super::MapPaint,
        bounds: Bounds<Pixels>,
        images: &mut super::MarkerImages,
        window: &mut Window,
        app: &mut App,
    ) {
        let markers = &scene.frame.snapshot.markers;
        let style = scene.style;
        if let Some(radius) = self.rift_radius_fraction
            && let Some(marker) = markers
                .iter()
                .find(|marker| marker.icon == ObjectiveIcon::Rift)
        {
            let area = MarkerFrame {
                center: marker.position.in_bounds(bounds),
                radius: bounds.size.width * radius,
            };
            let color = if marker.is_emerging() {
                style.unclaimed
            } else {
                style.rift_contestable
            };
            paint_circle(
                window,
                area.center,
                area.radius - MAP_STROKE / 2.,
                PathBuilder::stroke(MAP_STROKE),
                color,
            );
            #[cfg(test)]
            super::painted_bounds::record(window, app, "map-rift-area", area.bounds());
        }
        for marker in markers {
            let Some(appearance) =
                marker.appearance(scene.layers, style, bounds.size.width / scene.zoom)
            else {
                continue;
            };
            let Some(art) = self.icons.get(&marker.icon) else {
                continue;
            };
            let frame = MarkerFrame {
                center: marker.position.in_bounds(bounds),
                radius: appearance.0,
            };
            #[cfg(test)]
            super::painted_bounds::record(window, app, appearance.1, frame.bounds());
            match *art {
                ObjectiveArtwork::Image(path) => {
                    images.paint(frame, path, SpriteStyle::Icon, window, app);
                }
                ObjectiveArtwork::Glyph(glyph) => {
                    let color = if marker.is_emerging() {
                        style.unclaimed.opacity(crate::theme::opacity::EMERGING)
                    } else {
                        glyph.color(app)
                    };
                    frame.paint_glyph(glyph, color, window, app);
                }
                ObjectiveArtwork::TintedSvg { path, color } => {
                    frame.paint_svg(path, None, color.into(), window, app);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Marker {
    pub(super) icon: ObjectiveIcon,
    pub(super) position: MapPoint,
    rift_phase: Option<RiftPhase>,
}

impl Marker {
    fn new(icon: ObjectiveIcon, position: MapPoint) -> Self {
        Self {
            icon,
            position,
            rift_phase: None,
        }
    }

    fn is_emerging(self) -> bool {
        self.rift_phase == Some(RiftPhase::Emerging)
    }

    fn appearance(
        self,
        layers: MapLayers,
        style: MapStyle,
        map_side: Pixels,
    ) -> Option<(Pixels, &'static str)> {
        let (layer, radius, selector) = match self.icon {
            ObjectiveIcon::WeakCamp | ObjectiveIcon::MediumCamp | ObjectiveIcon::StrongCamp => (
                MapLayer::Camps,
                crate::theme::replay_icon::camp(map_side) / 2.,
                "map-camp",
            ),
            ObjectiveIcon::SinnersSacrifice => (
                MapLayer::Sacrifices,
                crate::theme::replay_icon::camp(map_side) / 2.,
                "map-sacrifice",
            ),
            ObjectiveIcon::Shop => (
                MapLayer::Shops,
                crate::theme::replay_icon::shop(map_side) / 2.,
                "map-shop",
            ),
            ObjectiveIcon::Rift => {
                return Some((
                    style.rift_icon_radius,
                    if self.is_emerging() {
                        "map-rift-emerging"
                    } else {
                        "map-rift-contestable"
                    },
                ));
            }
            ObjectiveIcon::CastingBuff
            | ObjectiveIcon::GunBuff
            | ObjectiveIcon::MovementBuff
            | ObjectiveIcon::SurvivalBuff => (
                MapLayer::BridgeBuffs,
                style.bridge_buff_radius,
                "map-bridge-buff",
            ),
            ObjectiveIcon::Rejuvenator => return None,
        };
        layers.visible(layer).then_some((radius, selector))
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "replay positions use float32 world units"
)]
pub(in crate::replay) fn authored_position([x, y, z]: [f64; 3]) -> WorldPosition {
    WorldPosition {
        x_units: x as f32,
        y_units: y as f32,
        z_units: z as f32,
    }
}

fn position_key(position: WorldPosition) -> [u32; 3] {
    [position.x_units, position.y_units, position.z_units].map(f32::to_bits)
}
