use gpui_kit::component::{ActiveTheme as _, StyledExt as _, label::Label};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, InteractiveElement as _, ParentElement as _, Pixels, Stateful, Styled, Window, div,
    svg,
};

use soular_game_data::DesktopIcon;

use super::stats::{Category, HeroStats, StatValue};
use crate::artwork::desktop_icon;
use crate::theme::border::HAIRLINE;
use crate::theme::color;
use crate::theme::size::{HERO_PORTRAIT_WIDTH, MIN_HERO_CARD_HEIGHT, MIN_WIDE_HERO_CONTENT_WIDTH};
use crate::theme::space::{ITEM_GAP, PAGE_INSET, SECTION_GAP};
use crate::theme::text::{TextRole, TextStyled as _};

#[derive(Clone, Copy)]
enum StatLayout {
    Columns,
    Stacked,
}

pub(super) fn hero_roster(heroes: &[HeroStats], width: Pixels, window: &Window, cx: &App) -> Div {
    let rem_size = window.rem_size();
    let width = width - PAGE_INSET.to_pixels(rem_size) * 2.;
    let min_panel_width = MIN_WIDE_HERO_CONTENT_WIDTH.to_pixels(rem_size) + HAIRLINE * 2.;
    let columns = crate::theme::card_columns(width, min_panel_width, heroes.len(), rem_size);
    let layout = if width >= min_panel_width {
        StatLayout::Columns
    } else {
        StatLayout::Stacked
    };
    div().px(PAGE_INSET).child(
        div()
            .grid()
            .grid_cols(columns)
            .gap(SECTION_GAP)
            .children(heroes.iter().map(|hero| hero_panel(hero, layout, cx))),
    )
}

fn hero_panel(hero: &HeroStats, layout: StatLayout, cx: &App) -> Stateful<Div> {
    let id = hero.id;
    crate::theme::card(cx)
        .p_0()
        .id(("hero", id.0))
        .debug_selector(move || format!("catalog-card-{}", id.0))
        .flex()
        .min_w_0()
        .overflow_hidden()
        .when(matches!(layout, StatLayout::Stacked), Styled::flex_wrap)
        .child(portrait(hero, layout, cx))
        .child(stat_groups(hero, layout, cx))
}

fn portrait(hero: &HeroStats, layout: StatLayout, cx: &App) -> Div {
    let theme = cx.theme();
    let id = hero.id;
    let frame = crate::hero_portrait::hero_portrait(
        hero.portrait,
        hero.name,
        theme.radius_lg - HAIRLINE,
        crate::artwork::Tone::Original,
        cx,
    )
    .aspect_ratio(hero.portrait.map_or(1., |art| art.aspect_ratio))
    .debug_selector(move || format!("catalog-portrait-{}", id.0))
    .child(
        crate::hero_portrait::name_band()
            .debug_selector(move || format!("catalog-name-{}", id.0))
            .px(ITEM_GAP)
            .py(crate::theme::space::LINE_GAP)
            .child(
                Label::new(hero.name)
                    .w_full()
                    .text_role(TextRole::Figure)
                    .whitespace_normal()
                    .font_semibold()
                    .text_center()
                    .text_color(color::on_artwork()),
            ),
    );
    let column = div()
        .flex()
        .flex_none()
        .border_r_1()
        .border_color(theme.border)
        .bg(theme.group_box);
    match layout {
        StatLayout::Columns => column.child(frame.min_h(MIN_HERO_CARD_HEIGHT)),
        StatLayout::Stacked => column.items_start().child(frame.w(HERO_PORTRAIT_WIDTH)),
    }
}

fn stat_groups(hero: &HeroStats, layout: StatLayout, cx: &App) -> Div {
    let id = hero.id;
    let groups = div().flex();
    let groups = match layout {
        StatLayout::Columns => groups.flex_1().min_w_0(),
        StatLayout::Stacked => groups.flex_col().flex_auto(),
    };
    groups.children(
        Category::ALL
            .into_iter()
            .zip(&hero.groups)
            .map(|(category, stats)| {
                let group = stat_group(category, stats, cx)
                    .debug_selector(move || format!("catalog-{}-{}", id.0, category.label()));
                match (layout, category) {
                    (StatLayout::Columns, Category::Gun) => group.flex_auto(),
                    (StatLayout::Columns, _) => group.flex_auto().border_l_1(),
                    (StatLayout::Stacked, Category::Gun) => group,
                    (StatLayout::Stacked, _) => group.border_t_1(),
                }
            }),
    )
}

fn stat_group(category: Category, stats: &[StatValue], cx: &App) -> Stateful<Div> {
    div()
        .id(category.label())
        .flex()
        .flex_col()
        .p(SECTION_GAP)
        .gap(ITEM_GAP)
        .border_color(cx.theme().border)
        .child(stat_heading(category))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(crate::theme::space::LINE_GAP)
                .children(stats.iter().map(|stat| stat_row(stat, cx))),
        )
}

fn stat_row(stat: &StatValue, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(stat.label)
        .flex()
        .whitespace_nowrap()
        .items_start()
        .justify_between()
        .gap(ITEM_GAP)
        .child(
            Label::new(stat.label)
                .text_role(TextRole::Figure)
                .text_color(theme.muted_foreground)
                .flex_none(),
        )
        .child(
            Label::new(stat.value.clone())
                .text_role(TextRole::Figure)
                .font_semibold()
                .text_color(theme.foreground)
                .flex_none(),
        )
}

fn stat_heading(category: Category) -> Div {
    let (icon, tint) = match category {
        Category::Gun => (DesktopIcon::Gun, color::gun_category()),
        Category::Spirit => (DesktopIcon::Spirit, color::spirit_category()),
        Category::Vitality => (DesktopIcon::Vitality, color::vitality_category()),
    };
    div()
        .flex()
        .items_center()
        .gap(ITEM_GAP)
        .children(desktop_icon(icon).map(|path| {
            svg()
                .path(path)
                .size(TextRole::Body.size())
                .flex_none()
                .text_color(tint)
        }))
        .child(
            Label::new(category.label())
                .id(category.label())
                .text_role(TextRole::Body)
                .font_semibold()
                .text_color(tint),
        )
}
