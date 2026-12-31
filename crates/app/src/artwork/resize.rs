use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{DynamicImage, Frame, Rgba32FImage, RgbaImage, imageops};

pub(crate) fn pixels(original: &RenderImage) -> Option<RgbaImage> {
    let size = original.size(0);
    if size.width.0 <= 0 || size.height.0 <= 0 {
        return None;
    }
    RgbaImage::from_raw(
        u32::try_from(size.width.0).ok()?,
        u32::try_from(size.height.0).ok()?,
        original.as_bytes(0)?.to_vec(),
    )
}

pub(crate) fn dimensions(source: &RgbaImage, edge: u32) -> (u32, u32) {
    let longest = source.width().max(source.height());
    let scaled = |n: u32| ((n * edge + longest / 2) / longest).max(1);
    (scaled(source.width()), scaled(source.height()))
}

pub(crate) fn premultiplied(source: RgbaImage) -> Rgba32FImage {
    let mut pixels = DynamicImage::ImageRgba8(source).into_rgba32f();
    for pixel in pixels.pixels_mut() {
        let alpha = pixel[3];
        for channel in &mut pixel.0[..3] {
            *channel *= alpha;
        }
    }
    pixels
}

pub(crate) fn straight_alpha(mut pixels: Rgba32FImage) -> RgbaImage {
    for pixel in pixels.pixels_mut() {
        let alpha = pixel[3];
        if alpha > 0. {
            for channel in &mut pixel.0[..3] {
                *channel /= alpha;
            }
        } else {
            pixel.0 = [0.; 4];
        }
    }
    DynamicImage::ImageRgba32F(pixels).into_rgba8()
}

pub(crate) fn lanczos(source: &Rgba32FImage, width: u32, height: u32) -> Rgba32FImage {
    imageops::resize(source, width, height, imageops::FilterType::Lanczos3)
}

pub(super) fn prepare(original: &RenderImage, edge: u32) -> Option<Arc<RenderImage>> {
    if edge == 0 {
        return None;
    }
    let source = pixels(original)?;
    let (width, height) = dimensions(&source, edge);
    let resized = lanczos(&premultiplied(source), width, height);
    Some(render_image(straight_alpha(resized)))
}

pub(crate) fn render_image(image: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new([Frame::new(image)]))
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage, imageops};
    use soular_test_support::TestResult;

    use super::{prepare, render_image};

    #[test]
    fn transparent_edges_do_not_tint_the_visible_pixels() -> TestResult {
        let mut source = RgbaImage::from_pixel(2, 2, Rgba([0, 255, 0, 0]));
        source.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        let resized = prepare(&render_image(source), 1).ok_or("missing resized image")?;
        assert_eq!(resized.as_bytes(0), Some([255, 0, 0, 64].as_slice()));
        Ok(())
    }

    #[test]
    fn resizing_preserves_the_portrait_ratio_and_matches_lanczos_on_opaque_pixels() -> TestResult {
        let source = RgbaImage::from_fn(19, 41, |x, y| {
            if x < y {
                Rgba([40, 90, 230, 255])
            } else {
                Rgba([230, 50, 60, 255])
            }
        });
        let expected = imageops::resize(&source, 6, 13, imageops::FilterType::Lanczos3);
        let resized = prepare(&render_image(source), 13).ok_or("missing resized image")?;
        assert_eq!((resized.size(0).width.0, resized.size(0).height.0), (6, 13));
        assert_eq!(resized.as_bytes(0), Some(expected.as_raw().as_slice()));
        Ok(())
    }
}
