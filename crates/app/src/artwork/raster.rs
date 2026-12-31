use std::sync::Arc;

use gpui_kit::{
    App, Bounds, Corners, Div, Img, ObjectFit, ParentElement as _, Pixels, RenderImage,
    Styled as _, StyledImage as _, Window, canvas, div, img, size,
};

use super::cache;

const TERRAIN_RESOLUTION_STEP: u32 = 128;

#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Original,
    Grayscale,
}

pub(crate) fn icon(path: &'static str, side: Pixels, tone: Tone) -> Img {
    let frame = std::cell::OnceCell::new();
    img(move |window: &mut Window, cx: &mut App| {
        frame
            .get_or_init(|| {
                let edge = u32::from(
                    size(side, side)
                        .to_device_pixels(window.scale_factor())
                        .width,
                )
                .max(1);
                cache::icon(path, edge, window, cx)
            })
            .clone()
            .map(Ok)
    })
    .size_full()
    .object_fit(ObjectFit::Contain)
    .grayscale(matches!(tone, Tone::Grayscale))
}

pub(crate) fn portrait_image(path: &'static str, corners: Corners<Pixels>, tone: Tone) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                let Some(original) = cache::original(path, window, cx) else {
                    return;
                };
                let content = ObjectFit::Contain.get_bounds(bounds, original.size(0));
                let size = content.size.to_device_pixels(window.scale_factor());
                let edge = u32::from(size.width.max(size.height));
                if edge == 0 {
                    return;
                }
                let image = cache::prepared(path, edge, window, cx).unwrap_or(original);
                if window
                    .paint_image(
                        bounds,
                        content,
                        corners,
                        image,
                        0,
                        matches!(tone, Tone::Grayscale),
                    )
                    .is_err()
                {
                    crate::artwork::failure::PORTRAIT.report();
                }
            },
        )
        .size_full(),
    )
}

pub(crate) fn terrain(
    path: &'static str,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let original = cache::original(path, window, cx)?;
    let size = original.size(0);
    let longest = u32::from(size.width.max(size.height));
    let displayed = bounds.size.to_device_pixels(window.scale_factor());
    let edge =
        u32::from(displayed.width.max(displayed.height)).next_multiple_of(TERRAIN_RESOLUTION_STEP);
    if edge == 0 || edge >= longest {
        return Some(original);
    }
    Some(cache::prepared(path, edge, window, cx).unwrap_or(original))
}
