use std::cmp::Reverse;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Div, InteractiveElement as _, ParentElement as _, SharedString, Stateful, Styled as _,
    div, relative,
};

use super::reading::reading;
use crate::artwork::CacheStats;
use crate::diagnostics::graphics::GraphicsInfo;
use crate::diagnostics::performance::PerformanceSampler;
use crate::format::{Count, MISSING, OrMissing, memory_size, usage_percent};
use crate::replay::layout::panel;
use crate::theme::text::{TextRole, TextStyled as _};
use crate::theme::{self, space};

pub(super) fn memory(sampler: &PerformanceSampler, cx: &App) -> Stateful<Div> {
    let card = panel("performance-map", "Replay map index", None, cx).min_w_0();
    let Some(index) = sampler.memory(cx) else {
        return card.child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_role(TextRole::Body)
                .text_color(cx.theme().muted_foreground)
                .child("Open a replay to see map allocations."),
        );
    };
    let mut rows = [
        ("players", "Players", index.players),
        ("objectives", "Structures and objectives", index.objectives),
        ("troopers", "Troopers", index.troopers),
        ("ziplines", "Ziplines", index.ziplines),
    ];
    rows.sort_by_key(|&(_, _, bytes)| Reverse(bytes));
    let total = index.total_bytes();
    let label = |bytes: usize| memory_size(bytes as u64).to_string();
    let allocations = rows.map(|(id, name, bytes)| {
        #[expect(
            clippy::cast_precision_loss,
            reason = "bar lengths are relative display values"
        )]
        let fraction = bytes as f32 / total.max(1) as f32;
        div()
            .id(id)
            .flex()
            .flex_col()
            .gap(space::ITEM_GAP)
            .child(row(name, label(bytes), cx))
            .child(
                theme::meter(cx)
                    .debug_selector(move || format!("allocation-bar-{id}"))
                    .w_full()
                    .child(div().h_full().w(relative(fraction)).bg(cx.theme().primary)),
            )
    });
    card.child(reading(label(total))).child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .justify_between()
            .gap(space::SECTION_GAP)
            .children(allocations),
    )
}

pub(super) fn artwork(cache: &CacheStats, cx: &App) -> Stateful<Div> {
    let pixels = memory_size(cache.bytes as u64);
    let counts = [
        ("prepared", "Prepared images", cache.images as u64),
        ("pending", "Pending", cache.pending as u64),
        ("hits", "Cache hits", cache.hits),
        ("requests", "Resize requests", cache.requests),
    ];
    panel("performance-artwork", "Image cache", None, cx)
        .min_w_0()
        .child(reading(pixels.to_string()))
        .children(counts.map(|(id, label, value)| field(id, label, Count(value).to_string(), cx)))
}

pub(super) fn graphics(
    sampler: &PerformanceSampler,
    graphics: &GraphicsInfo,
    cx: &App,
) -> Stateful<Div> {
    let adapter = graphics
        .adapter
        .as_ref()
        .map(|gpu| gpu.device_name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(MISSING);
    let renderer = if graphics.renderer.is_empty() {
        MISSING
    } else {
        graphics.renderer
    };
    let reporting = sampler.adapters.iter().filter_map(|a| a.percent);
    let measured = reporting.clone().count();
    let active = reporting.filter(|p| *p > 0.).count();
    let summary = if measured == 0 {
        "No readings".into()
    } else {
        format!(
            "{} active · {} reporting",
            Count(active as u64),
            Count(measured as u64)
        )
    };
    panel("performance-graphics", "Graphics", None, cx)
        .min_w_0()
        .child(field("renderer", "Renderer", renderer.to_owned(), cx))
        .child(field(
            "adapter",
            "Rendering adapter",
            adapter.to_owned(),
            cx,
        ))
        .child(
            footer(cx)
                .debug_selector(|| "performance-activity".into())
                .child(row("GPU activity", summary, cx))
                .children(sampler.adapters.iter().map(|gpu| {
                    row(
                        gpu.name.clone(),
                        OrMissing(gpu.percent.map(usage_percent)).to_string(),
                        cx,
                    )
                })),
        )
}

pub(super) fn field(id: &'static str, label: &'static str, value: String, cx: &App) -> Div {
    row(label, value, cx).debug_selector(move || format!("performance-{id}"))
}

fn footer(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .mt_auto()
        .gap(space::ITEM_GAP)
        .pt(space::SECTION_GAP)
        .border_t_1()
        .border_color(cx.theme().border)
}

fn row(label: impl Into<SharedString>, value: String, cx: &App) -> Div {
    div()
        .flex()
        .justify_between()
        .items_center()
        .gap(space::SECTION_GAP)
        .text_role(TextRole::Body)
        .child(
            div()
                .min_w_0()
                .text_color(cx.theme().muted_foreground)
                .child(label.into()),
        )
        .child(div().min_w_0().text_right().child(value))
}
