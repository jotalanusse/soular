use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    progress::Progress,
    spinner::Spinner,
};
use gpui_kit::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, Stateful, Styled as _,
    div,
};

use crate::replay::ReplayView;
use crate::replay::layout::note_text;
use crate::replay::load::{LoadStage, PendingLoad, file_name};
use crate::theme::size;
use crate::theme::text::{TextRole, TextStyled as _};

use super::game_logo;

pub(in crate::replay) fn loading(load: &PendingLoad, cx: &Context<ReplayView>) -> Div {
    let stage = load.stage;
    let path = load.path.clone();
    let title = super::replay_title(stage.match_id(), &path);
    div()
        .w_full()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .min_h(size::LOADING_MIN_HEIGHT)
        .child(
            crate::theme::card(cx)
                .id("replay-loading")
                .debug_selector(move || format!("loading-file-{}", file_name(&path)))
                .flex()
                .flex_col()
                .items_center()
                .text_center()
                .gap(crate::theme::space::WIDE_GAP)
                .w_full()
                .max_w(size::LOADING_MAX_WIDTH)
                .child(game_logo(size::LOADING_MARK, cx))
                .child(Label::new(title).text_role(TextRole::Screen))
                .child(
                    note_text(file_name(&load.path), cx)
                        .id("loading-file")
                        .max_w_full()
                        .truncate(),
                )
                .child(
                    div()
                        .id("loading-stage")
                        .debug_selector(move || format!("loading-stage-{}", stage.label()))
                        .child(Label::new(stage.label()).text_role(TextRole::Body)),
                )
                .child(progress(stage))
                .child(cancel_button(cx)),
        )
}

fn progress(stage: LoadStage) -> Stateful<Div> {
    let control = match stage.progress() {
        Some(value) => Progress::new("read-progress")
            .value(value)
            .w_full()
            .into_any_element(),
        None => Spinner::new().small().into_any_element(),
    };
    div()
        .id("progress")
        .flex()
        .w_full()
        .items_center()
        .justify_center()
        .min_h(size::LOADING_STATUS_HEIGHT)
        .child(control)
}

fn cancel_button(cx: &Context<ReplayView>) -> Button {
    crate::theme::button("cancel-load", crate::theme::ButtonRole::Ordinary)
        .debug_selector(|| "cancel-load".into())
        .ghost()
        .label("Cancel")
        .on_click(cx.listener(|view, _, _, cx| {
            if let Some(load) = view.pending.take() {
                load.cancel();
            }
            cx.notify();
        }))
}
