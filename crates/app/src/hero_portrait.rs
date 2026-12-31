use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Corners, Div, InteractiveElement as _, ObjectFit, ParentElement as _, Pixels, Styled as _,
    StyledImage as _, div,
};

use crate::artwork::{PortraitArtwork, Tone};
use crate::theme::text::{TextRole, TextStyled as _};

pub(crate) fn hero_portrait(
    art: Option<&PortraitArtwork>,
    hero_name: &str,
    radius: Pixels,
    tone: Tone,
    cx: &App,
) -> Div {
    div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .overflow_hidden()
        .rounded_tl(radius)
        .rounded_bl(radius)
        .bg(cx.theme().group_box)
        .children(art.map(|art| {
            let path = art.path;
            crate::artwork::portrait_image(
                path,
                Corners {
                    top_left: radius,
                    bottom_left: radius,
                    ..Default::default()
                },
                tone,
            )
            .debug_selector(move || format!("hero-card-image-{path}"))
            .absolute()
            .inset_0()
        }))
        .children(art.is_none().then(|| {
            div()
                .text_color(cx.theme().muted_foreground)
                .text_role(TextRole::Body)
                .child(hero_name.chars().next().unwrap_or('·').to_string())
        }))
}

pub(crate) fn name_band() -> Div {
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .bg(crate::theme::color::artwork_band())
}

pub(crate) fn hero_icon(
    art: Option<&PortraitArtwork>,
    scope: &'static str,
    name: &str,
    side: Pixels,
    tone: Tone,
) -> Div {
    let frame = div()
        .size(side)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::theme::border::SMALL_RADIUS)
        .overflow_hidden();
    match art {
        Some(icon) => {
            let path = icon.path;
            frame.child(
                crate::artwork::icon(path, side, tone)
                    .object_fit(ObjectFit::Cover)
                    .debug_selector(move || format!("{scope}-portrait-image-{path}")),
            )
        }
        None => frame
            .text_role(TextRole::Figure)
            .child(name.chars().next().unwrap_or('·').to_string()),
    }
}
