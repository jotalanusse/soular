use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use gpui_kit::{App, RenderImage};
use image::{Frame, RgbaImage};
use soular_analysis::LobbyPlayerSlot;
use soular_game_data::METERS_PER_WORLD_UNIT;

use super::super::selection::Selection;
use super::{MapPoint, MapTransform, movement::Movement};

const GRID_SIDE: usize = 192;
const SATURATED_PRESENCE_SECONDS: f32 = 600.0;
const PRESENCE_LOG_INTERVAL_SECONDS: f32 = 30.0;
const PRESENCE_RADIUS_METERS: f64 = 10.0;
pub(super) const THERMAL_STOPS: [(f64, [u8; 3]); 8] = [
    (0.00, [0x00, 0x00, 0x00]),
    (0.14, [0x26, 0x30, 0x5a]),
    (0.29, [0x65, 0x40, 0x7a]),
    (0.44, [0xab, 0x4c, 0x54]),
    (0.56, [0xd5, 0x66, 0x47]),
    (0.68, [0xeb, 0x99, 0x4c]),
    (0.82, [0xf4, 0xcb, 0x67]),
    (1.00, [0xff, 0xff, 0xff]),
];
static THERMAL_COLORS: LazyLock<[[u8; 3]; 256]> = LazyLock::new(thermal_colors);

pub(super) struct Presence {
    cells: BTreeMap<(LobbyPlayerSlot, usize), Vec<Visit>>,
    kernel: Vec<(i32, i32, f32)>,
}

impl Presence {
    pub(super) fn new(movement: &Movement, victory_time: f32, transform: MapTransform) -> Self {
        let mut presence = Self {
            cells: BTreeMap::new(),
            kernel: presence_kernel(transform),
        };
        for (slot, point, start, end) in movement.dwell(victory_time) {
            presence.record(slot, point, start, end);
        }
        presence
    }

    fn record(&mut self, slot: LobbyPlayerSlot, point: MapPoint, start: f32, end: f32) {
        let Some(index) = cell(point) else { return };
        let visits = self.cells.entry((slot, index)).or_default();
        let prior = if let Some(previous) = visits.last_mut() {
            if start.to_bits() == previous.end.to_bits() {
                previous.end = end;
                return;
            }
            previous.prior + (previous.end - previous.start)
        } else {
            0.0
        };
        visits.push(Visit { start, end, prior });
    }

    fn centers(&self, time: f32, selection: &Selection) -> Vec<f32> {
        let mut centers = vec![0.0; GRID_SIDE * GRID_SIDE];
        for (&(slot, index), visits) in &self.cells {
            if selection.includes(slot) {
                let end = visits.partition_point(|visit| visit.start <= time);
                if let Some(visit) = visits[..end].last() {
                    centers[index] += visit.prior + (time.min(visit.end) - visit.start);
                }
            }
        }
        centers
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss,
        reason = "occupancy cells and kernel offsets are bounded by the grid"
    )]
    fn density(&self, time: f32, selection: &Selection) -> Vec<f32> {
        const SIDE: i32 = GRID_SIDE as i32;
        let mut density = vec![0.0; GRID_SIDE * GRID_SIDE];
        for (index, seconds) in self
            .centers(time, selection)
            .into_iter()
            .enumerate()
            .filter(|(_, seconds)| *seconds > 0.0)
        {
            let column = (index % GRID_SIDE) as i32;
            let row = (index / GRID_SIDE) as i32;
            for &(horizontal, vertical, weight) in &self.kernel {
                let x = column + horizontal;
                let y = row + vertical;
                if (0..SIDE).contains(&x) && (0..SIDE).contains(&y) {
                    density[(y * SIDE + x) as usize] += seconds * weight;
                }
            }
        }
        density
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the color level and alpha are bounded texture bytes"
    )]
    fn raster(&self, time: f32, selection: &Selection) -> Option<Arc<RenderImage>> {
        let density = self.density(time, selection);
        let logarithmic_span = (SATURATED_PRESENCE_SECONDS / PRESENCE_LOG_INTERVAL_SECONDS).ln_1p();
        let colors = &*THERMAL_COLORS;
        let bgra = density
            .into_iter()
            .flat_map(|seconds| {
                if seconds <= 0.0 {
                    return [0; 4];
                }
                let intensity =
                    ((seconds / PRESENCE_LOG_INTERVAL_SECONDS).ln_1p() / logarithmic_span).min(1.0);
                let level = (intensity * f32::from(u8::MAX)).round() as usize;
                let [red, green, blue] = colors[level];
                [
                    blue,
                    green,
                    red,
                    (intensity * crate::theme::opacity::PRESENCE_MAX * f32::from(u8::MAX)).round()
                        as u8,
                ]
            })
            .collect();
        let side = u32::try_from(GRID_SIDE).ok()?;
        let pixels = RgbaImage::from_raw(side, side, bgra)?;
        Some(Arc::new(RenderImage::new([Frame::new(pixels)])))
    }
}

#[derive(Default)]
pub(in crate::replay) struct PresenceView {
    raster: Option<CachedRaster>,
}

impl PresenceView {
    pub(super) fn image(
        &mut self,
        presence: &Presence,
        time: f32,
        selection: &Selection,
        app: &mut App,
    ) -> Option<Arc<RenderImage>> {
        let instant = time.to_bits();
        if self
            .raster
            .as_ref()
            .is_none_or(|cache| cache.instant != instant || &cache.selection != selection)
        {
            self.release(app);
            self.raster = presence.raster(time, selection).map(|image| CachedRaster {
                instant,
                selection: selection.clone(),
                image,
            });
        }
        self.raster.as_ref().map(|cache| Arc::clone(&cache.image))
    }

    pub(in crate::replay) fn release(&mut self, app: &mut App) {
        if let Some(raster) = self.raster.take() {
            app.defer(move |app| app.drop_image(raster.image, None));
        }
    }
}

struct Visit {
    start: f32,
    end: f32,
    prior: f32,
}

struct CachedRaster {
    instant: u32,
    selection: Selection,
    image: Arc<RenderImage>,
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "the fixed map radius is projected onto the bounded grid"
)]
fn presence_kernel(transform: MapTransform) -> Vec<(i32, i32, f32)> {
    let radius = (transform.distance_fraction(PRESENCE_RADIUS_METERS / METERS_PER_WORLD_UNIT)
        * GRID_SIDE as f32)
        .clamp(1.0, GRID_SIDE as f32);
    let extent = radius.ceil() as i32;
    (-extent..=extent)
        .flat_map(|vertical| {
            (-extent..=extent).filter_map(move |horizontal| {
                let distance = (horizontal as f32).hypot(vertical as f32);
                (distance < radius).then_some((horizontal, vertical, 1.0 - distance / radius))
            })
        })
        .collect()
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "normalized positions are binned into the bounded grid"
)]
fn cell(point: MapPoint) -> Option<usize> {
    let axis = |fraction: f32| {
        (0.0..=1.0)
            .contains(&fraction)
            .then(|| ((fraction * GRID_SIDE as f32) as usize).min(GRID_SIDE - 1))
    };
    Some(axis(point.vertical)? * GRID_SIDE + axis(point.horizontal)?)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "interpolated RGB channels are quantized into texture bytes"
)]
fn thermal_colors() -> [[u8; 3]; 256] {
    let mut colors = [[0; 3]; 256];
    let channel_max = f64::from(u8::MAX);
    for level in 0..=u8::MAX {
        let position = f64::from(level);
        let end = THERMAL_STOPS
            .partition_point(|&(stop, _)| stop * channel_max < position)
            .max(1);
        let (start_stop, start_color) = THERMAL_STOPS[end - 1];
        let (end_stop, end_color) = THERMAL_STOPS[end];
        let start = start_stop * channel_max;
        let end = end_stop * channel_max;
        let fraction = (position - start) / (end - start);
        colors[usize::from(level)] = std::array::from_fn(|channel| {
            let start = f64::from(start_color[channel]) / channel_max;
            let end = f64::from(end_color[channel]) / channel_max;
            ((start + (end - start) * fraction) * channel_max) as u8
        });
    }
    colors
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn presence_counts_selected_dwell_with_a_ten_meter_radius() -> TestResult {
        let map_side_units = f64::from(u32::try_from(GRID_SIDE)?) / METERS_PER_WORLD_UNIT;
        let transform =
            MapTransform::new([[0.0, 0.0], [map_side_units; 2]]).ok_or("invalid map bounds")?;
        let mut presence = Presence {
            cells: BTreeMap::new(),
            kernel: presence_kernel(transform),
        };
        let position = MapPoint {
            horizontal: 0.5,
            vertical: 0.5,
        };
        let index = cell(position).ok_or("missing cell")?;
        presence.record(LobbyPlayerSlot(1), position, 10.0, 15.0);
        presence.record(LobbyPlayerSlot(1), position, 18.0, 23.0);
        presence.record(LobbyPlayerSlot(2), position, 13.0, 19.0);
        let mut selection = Selection::default();
        assert_eq!(
            presence.centers(19.0, &selection)[index].to_bits(),
            12.0_f32.to_bits()
        );
        selection.toggle(LobbyPlayerSlot(1));
        assert_eq!(
            presence.centers(19.0, &selection)[index].to_bits(),
            6.0_f32.to_bits()
        );
        assert_eq!(
            presence.centers(13.0, &selection)[index].to_bits(),
            3.0_f32.to_bits()
        );

        let raster = presence.raster(19.0, &selection).ok_or("missing raster")?;
        let pixels = raster.as_bytes(0).ok_or("missing pixels")?;
        let alpha = |offset| pixels[(index + offset) * 4 + 3];
        assert!(alpha(0) > alpha(9));
        assert!(alpha(9) > 0);
        assert_eq!(alpha(11), 0);
        let center = index * 4;
        let mut previous_alpha = pixels[center + 3];

        presence.record(LobbyPlayerSlot(1), position, 23.0, 623.0);
        for time in [73.0, 313.0] {
            let raster = presence.raster(time, &selection).ok_or("missing raster")?;
            let pixels = raster.as_bytes(0).ok_or("missing pixels")?;
            assert!(pixels[center + 3] > previous_alpha, "{time}");
            previous_alpha = pixels[center + 3];
        }

        let raster = presence.raster(623.0, &selection).ok_or("missing raster")?;
        let pixels = raster.as_bytes(0).ok_or("missing pixels")?;
        let (_, [red, green, blue]) = THERMAL_STOPS[THERMAL_STOPS.len() - 1];
        assert_eq!(&pixels[center..center + 3], &[blue, green, red]);
        assert_eq!(
            f32::from(pixels[center + 3]),
            (crate::theme::opacity::PRESENCE_MAX * f32::from(u8::MAX)).round()
        );
        assert!(pixels[center + 3] > previous_alpha);
        assert_eq!(&pixels[..4], &[0, 0, 0, 0]);
        Ok(())
    }
}
