pub(crate) mod border;
pub(crate) mod color;
pub(crate) mod opacity;
pub(crate) mod replay_icon;
pub(crate) mod size;
pub(crate) mod space;
#[cfg(test)]
mod tests;
pub(crate) mod text;

use std::borrow::Cow;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{Link, Tab, Tabs};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable, Size as ControlSize,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::{Input, InputState},
    label::Label,
    menu::PopupMenuItem,
    scroll::ScrollbarMode,
    theme::{Theme, ThemeConfig, ThemeMode},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Div, ElementId, Entity, Pixels, Rems, Styled, div, rems};
use gpui_kit::{InteractiveElement as _, ParentElement as _, transparent_black};

use self::text::TextStyled as _;

const BASE_SIZE: f32 = 15.0;

#[derive(Clone, Copy)]
pub(crate) enum ButtonRole {
    Primary,
    Ordinary,
    Compact,
}

pub(crate) fn install(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    const FACES: [&[u8]; 4] = [
        include_bytes!("../assets/fonts/SourceSans3-Regular.ttf"),
        include_bytes!("../assets/fonts/SourceSans3-Medium.ttf"),
        include_bytes!("../assets/fonts/SourceSans3-Semibold.ttf"),
        include_bytes!("../assets/fonts/SourceSans3-Bold.ttf"),
    ];
    let fonts = app
        .text_system()
        .add_fonts(FACES.into_iter().map(Cow::Borrowed).collect());
    let theme = serde_json::from_str::<ThemeConfig>(include_str!("theme.json")).map(|config| {
        let config = Rc::new(config);
        Theme::update(app, |theme| {
            theme.light_theme = Rc::clone(&config);
            theme.apply_config(&config);
            theme.success = color::healthy();
            theme.warning = color::low_health();
            theme.danger = color::critical();
            theme.info = color::team(soular_analysis::MatchTeam::Sapphire).accent;
        });
    });
    if theme.is_err() {
        Theme::change(ThemeMode::Dark, None, app);
    }
    Theme::set_scrollbar_mode(ScrollbarMode::Always, app);
    fonts?;
    Ok(theme?)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a count on screen stays below 2^24, which f32 holds exactly"
)]
pub(crate) const fn layout_count(items: usize) -> f32 {
    items as f32
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a grid on screen holds fewer than 65,536 items"
)]
pub(crate) fn grid_columns(items: usize) -> u16 {
    debug_assert!(u16::try_from(items).is_ok());
    items as u16
}

pub(crate) fn card_columns(width: Pixels, minimum: Pixels, items: usize, rem_size: Pixels) -> u16 {
    let gap = space::SECTION_GAP.to_pixels(rem_size);
    let fitting_columns = (width + gap) / (minimum + gap);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "count only whole cards and keep at least one column"
    )]
    let columns = (fitting_columns.max(1.0) as u16).min(grid_columns(items.max(1)));
    columns
}

pub(crate) fn button(id: impl Into<ElementId>, role: ButtonRole) -> Button {
    let (kit_size, height) = match role {
        ButtonRole::Primary => (size::PRIMARY_BUTTON.into(), size::PRIMARY_CONTROL),
        ButtonRole::Ordinary => (size::BUTTON.into(), size::CONTROL),
        ButtonRole::Compact => (ControlSize::Small, size::COMPACT_CONTROL),
    };
    Button::new(id)
        .tab_stop(false)
        .cursor_pointer()
        .with_size(kit_size)
        .min_h(height)
        .min_w(height)
        .text_role(text::TextRole::Body)
}

pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    role: ButtonRole,
    cx: &App,
) -> Button {
    let style = ButtonCustomVariant::new(cx)
        .hover(cx.theme().button_active)
        .active(cx.theme().selection);
    button(id, role).custom(style).icon(icon)
}

pub(crate) fn disabled_button(button: Button) -> Button {
    button.disabled(true).cursor_default()
}

pub(crate) fn card(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .p(space::CARD_INSET)
        .border_1()
        .rounded(theme.radius_lg)
        .border_color(theme.border)
        .bg(theme.group_box)
}

pub(crate) fn link(id: &'static str, url: &'static str, label: &'static str, cx: &App) -> Link {
    let theme = cx.theme();
    Link::new(id)
        .debug_selector(move || id.into())
        .href(url)
        .open_with(|url, _, _, cx| cx.open_url(url))
        .text_color(theme.link)
        .cursor_pointer()
        .rounded(theme.radius)
        .tab_stop(false)
        .child(label)
}

pub(crate) fn meter(cx: &App) -> Div {
    div()
        .flex()
        .h(size::METER_HEIGHT)
        .rounded_full()
        .overflow_hidden()
        .bg(cx.theme().border)
}

pub(crate) fn picker_trigger<T: Styled>(control: T, cx: &App) -> T {
    field(control, cx).cursor_pointer()
}

pub(crate) fn picker_option<T: Styled>(option: T, cx: &App) -> T {
    option
        .h(size::PICKER_ROW_HEIGHT)
        .px(space::SECTION_GAP)
        .rounded(cx.theme().radius)
        .text_role(text::TextRole::Body)
        .text_color(cx.theme().foreground)
        .cursor_pointer()
}

pub(crate) fn dropdown_action(icon: IconName, label: &'static str) -> PopupMenuItem {
    PopupMenuItem::element(move |_, cx| {
        picker_option(div(), cx)
            .debug_selector(|| "dropdown-action".into())
            .mx(-space::KIT_MENU_ITEM_INSET)
            .flex()
            .flex_1()
            .items_center()
            .gap(space::SECTION_GAP)
            .child(
                div()
                    .debug_selector(|| "dropdown-action-icon".into())
                    .flex_none()
                    .size(size::INLINE_ICON)
                    .child(Icon::new(icon).size_full()),
            )
            .child(
                Label::new(label)
                    .text_role(text::TextRole::Body)
                    .whitespace_nowrap(),
            )
    })
}

pub(crate) fn search_field(state: &Entity<InputState>, label: &'static str, cx: &App) -> Div {
    div().w(size::SEARCH_WIDTH).child(
        field(
            Input::new(state)
                .large()
                .aria_label(label)
                .prefix(
                    Icon::new(IconName::Search)
                        .size(size::INLINE_ICON)
                        .text_color(cx.theme().foreground),
                )
                .cleanable(true),
            cx,
        )
        .min_h(size::CONTROL)
        .max_h(size::CONTROL),
    )
}

pub(crate) fn empty_search_icon(cx: &App) -> Icon {
    Icon::new(IconName::Inbox)
        .size(size::EMPTY_STATE_ICON)
        .text_color(cx.theme().muted_foreground.opacity(opacity::QUIET_ICON))
}

pub(crate) fn empty_search(message: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_grow(1.)
        .items_center()
        .justify_center()
        .child(
            div()
                .debug_selector(|| "empty-search-message".into())
                .flex()
                .flex_col()
                .items_center()
                .gap(space::SECTION_GAP)
                .text_role(text::TextRole::Body)
                .text_color(cx.theme().muted_foreground)
                .child(empty_search_icon(cx))
                .child(Label::new(message)),
        )
}

pub(crate) fn page_controls() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_end()
        .gap(space::SECTION_GAP)
}

pub(crate) fn page_tabs(id: &'static str, cx: &App) -> Tabs {
    let theme = cx.theme();
    Tabs::new(id)
        .flex()
        .flex_wrap()
        .gap(space::ITEM_GAP)
        .p(space::ITEM_GAP)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
        .bg(theme.tab_bar)
}

pub(crate) fn page_tab<P: Copy + PartialEq>(
    index: usize,
    label: &'static str,
    page: P,
    active: P,
    cx: &App,
) -> Tab {
    let theme = cx.theme();
    let selected = page == active;
    Tab::new(("page-tab", index))
        .selected(selected)
        .min_h(size::CONTROL)
        .px(space::SECTION_GAP)
        .rounded(theme.radius)
        .border_1()
        .border_color(transparent_black())
        .text_role(text::TextRole::Body)
        .text_color(theme.tab_foreground)
        .cursor_pointer()
        .when(selected, |tab| {
            tab.bg(theme.tab_active)
                .text_color(theme.tab_active_foreground)
        })
        .when(!selected, |tab| tab.hover(|tab| tab.bg(theme.accent)))
        .child(label)
}

fn field<T: Styled>(control: T, cx: &App) -> T {
    control
        .bg(cx.theme().popover)
        .w_full()
        .h(size::CONTROL)
        .px(space::SECTION_GAP)
        .py_0()
}

const fn rem(pixels: f32) -> Rems {
    rems(pixels / BASE_SIZE)
}
