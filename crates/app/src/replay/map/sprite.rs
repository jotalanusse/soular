use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{
    App, Asset, Bounds, Corners, Hsla, ImageAssetLoader, ImageCacheError, Pixels, Point,
    RenderImage, Resource, TransformationMatrix, Window, point, px, size,
};
use image::{RgbaImage, imageops};

use super::paint;
use crate::artwork::{ReplayGlyph, resize};
use crate::replay::marker_geometry::centered_square;

const TEXELS_PER_PIXEL: u16 = 8;
const MAX_CONTENT_SIDE: u16 = 512;
const GUTTER_DIVISOR: u16 = 8;

#[cfg(feature = "frame-bench")]
static TRIAL_FACTOR: std::sync::LazyLock<u16> = std::sync::LazyLock::new(|| {
    std::env::var("SOULAR_BENCH_TEXELS")
        .ok()
        .and_then(|value| value.parse().ok())
        .filter(|value| matches!(value, 1 | 2 | 4 | 8))
        .unwrap_or(TEXELS_PER_PIXEL)
});

#[derive(Default)]
pub(in crate::replay) struct MarkerImages {
    tiles: HashMap<SpriteKey, Option<Arc<RenderImage>>>,
}

impl MarkerImages {
    pub(super) fn paint(
        &mut self,
        frame: MarkerFrame,
        path: &'static str,
        style: SpriteStyle,
        window: &mut Window,
        app: &mut App,
    ) {
        let bounds = frame.bounds();
        let scale = window.scale_factor();
        let diameter = match style {
            SpriteStyle::Icon => bounds.size.width,
            SpriteStyle::Hero | SpriteStyle::MutedHero => super::players::PORTRAIT_SIDE,
        };
        let Ok(edge) = u16::try_from(size(diameter, diameter).to_device_pixels(scale).width.0)
        else {
            return;
        };
        let edge = edge.clamp(1, MAX_CONTENT_SIDE);
        #[cfg(feature = "frame-bench")]
        let factor = *TRIAL_FACTOR;
        #[cfg(not(feature = "frame-bench"))]
        let factor = TEXELS_PER_PIXEL;
        let side = (edge * factor).min(MAX_CONTENT_SIDE);
        let key = SpriteKey {
            path,
            edge,
            side,
            style,
        };
        let tile = self.tiles.entry(key).or_default();
        if tile.is_none() {
            *tile = window
                .use_asset::<MarkerBitmap>(&key, app)
                .and_then(|result| {
                    result
                        .inspect_err(|_| crate::artwork::failure::MARKER.report())
                        .ok()
                });
        }
        let Some(tile) = tile else { return };
        let down = |p: Pixels| px((f32::from(p) * scale).floor() / scale);
        let up = |p: Pixels| px((f32::from(p) * scale).ceil() / scale);
        let clip = Bounds::from_corners(
            point(down(bounds.left()), down(bounds.top())),
            point(up(bounds.right()), up(bounds.bottom())),
        );
        let margin = bounds.size.width * f32::from(key.gutter()) / f32::from(key.side);
        let texture = Bounds::new(
            bounds.origin - point(margin, margin),
            size(
                bounds.size.width + margin * 2.,
                bounds.size.height + margin * 2.,
            ),
        );
        if window
            .paint_image(
                clip,
                texture,
                Corners::default(),
                tile.clone(),
                0,
                matches!(style, SpriteStyle::MutedHero),
            )
            .is_err()
        {
            crate::artwork::failure::SPRITE.report();
        }
    }

    #[cfg(feature = "frame-bench")]
    pub(in crate::replay) fn bytes(&self) -> usize {
        self.tiles
            .values()
            .flatten()
            .filter_map(|image| image.as_bytes(0))
            .map(<[u8]>::len)
            .sum()
    }

    #[cfg(test)]
    pub(super) fn resident_images(&self) -> Vec<Arc<RenderImage>> {
        self.tiles.values().flatten().cloned().collect()
    }

    pub(in crate::replay) fn release(&mut self, app: &mut App) {
        for (key, tile) in self.tiles.drain() {
            app.remove_asset::<MarkerBitmap>(&key);
            if let Some(tile) = tile {
                app.defer(move |app| app.drop_image(tile, None));
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct MarkerFrame {
    pub(super) center: Point<Pixels>,
    pub(super) radius: Pixels,
}

impl MarkerFrame {
    pub(super) fn bounds(self) -> Bounds<Pixels> {
        centered_square(self.center, self.radius * 2.)
    }

    pub(super) fn paint_glyph(
        self,
        glyph: ReplayGlyph,
        color: Hsla,
        window: &mut Window,
        app: &App,
    ) {
        self.paint_svg(glyph.path(), Some(glyph.bytes()), color, window, app);
    }

    pub(super) fn paint_svg(
        self,
        path: &'static str,
        data: Option<&[u8]>,
        color: Hsla,
        window: &mut Window,
        app: &App,
    ) {
        let side = self.radius * 2.;
        let bounds = window.pixel_snap_bounds(self.bounds());
        if bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO {
            return;
        }
        let device_scale = window.scale_factor();
        let center = self.center.scale(device_scale);
        let origin = bounds.center().scale(device_scale);
        let transform = TransformationMatrix::unit()
            .translate(center)
            .scale(size(side / bounds.size.width, side / bounds.size.height))
            .translate(origin.map(|value| gpui_kit::ScaledPixels(-value.0)));
        if window
            .paint_svg(bounds, path.into(), data, transform, color, app)
            .is_err()
        {
            crate::artwork::failure::VECTOR.report();
        }
    }

    pub(super) fn scaled(self, ratio: f32) -> Self {
        Self {
            radius: self.radius * ratio,
            ..self
        }
    }

    pub(super) fn disc(self, color: Hsla, window: &mut Window) {
        paint::dot(window, self.center, self.radius, color);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SpriteStyle {
    Icon,
    Hero,
    MutedHero,
}

impl SpriteStyle {
    fn alpha(self) -> f32 {
        match self {
            Self::MutedHero => crate::theme::opacity::MUTED,
            Self::Hero | Self::Icon => 1.,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SpriteKey {
    path: &'static str,
    edge: u16,
    side: u16,
    style: SpriteStyle,
}

impl SpriteKey {
    fn gutter(self) -> u16 {
        self.side.div_ceil(GUTTER_DIVISOR)
    }
}

struct MarkerBitmap;

impl Asset for MarkerBitmap {
    type Source = SpriteKey;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(key: SpriteKey, app: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let original = ImageAssetLoader::load(Resource::Embedded(key.path.into()), app);
        async move {
            let original = original.await?;
            let source =
                resize::pixels(&original).ok_or_else(|| ImageCacheError::Asset(key.path.into()))?;
            let side = u32::from(key.side);
            let (width, height) = resize::dimensions(&source, side);
            let (w, h) = resize::dimensions(&source, u32::from(key.edge));
            let mut pixels = resize::premultiplied(source);
            if key.edge < key.side {
                pixels = resize::lanczos(&pixels, w, h);
            }
            let mut artwork = resize::straight_alpha(resize::lanczos(&pixels, width, height));
            let x_offset = (side - artwork.width()) / 2;
            let y_offset = (side - artwork.height()) / 2;
            let center = f64::from(side) / 2.;
            let circular = matches!(key.style, SpriteStyle::Hero | SpriteStyle::MutedHero);
            for (x, y, pixel) in artwork.enumerate_pixels_mut() {
                let coverage = if circular {
                    let dx = f64::from(x + x_offset) + 0.5 - center;
                    let dy = f64::from(y + y_offset) + 0.5 - center;
                    (center + 0.5 - dx.hypot(dy)).clamp(0., 1.)
                } else {
                    1.
                };
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "both factors are unit alpha"
                )]
                {
                    pixel[3] = (f64::from(pixel[3]) * f64::from(key.style.alpha()) * coverage)
                        .round() as u8;
                }
            }
            let gutter = u32::from(key.gutter());
            let side = side + 2 * gutter;
            let mut tile = RgbaImage::new(side, side);
            imageops::replace(
                &mut tile,
                &artwork,
                i64::from(gutter + x_offset),
                i64::from(gutter + y_offset),
            );
            Ok(resize::render_image(tile))
        }
    }
}
