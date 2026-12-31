use std::io::ErrorKind;

use gpui_kit::component::alert::Alert;
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div,
};

use soular_analysis::AnalysisError;
use soular_demo::DemoError;
use soular_demo::frames::ContainerError;

use crate::replay::ReplayView;
use crate::replay::load::FailureReason;

const PANIC_MESSAGE: &str =
    "Could not read the replay: soular hit an internal error. Choose another replay or try again.";

pub(in crate::replay) fn failure(reason: &FailureReason, cx: &Context<ReplayView>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .gap(crate::theme::space::SECTION_GAP)
        .child(warning("replay-error", message(reason)))
        .child(
            crate::theme::button("retry-load", crate::theme::ButtonRole::Ordinary)
                .debug_selector(|| "retry-load".into())
                .outline()
                .label("Retry")
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(path) = view.failure.as_ref().map(|failed| failed.path.clone()) {
                        tracing::debug!(event = "replay.retry", "retrying replay load");
                        view.load_path(path, cx);
                    }
                })),
        )
}

pub(in crate::replay) fn warning(id: &'static str, message: impl Into<SharedString>) -> Div {
    let message = message.into();
    let drawn = message.clone();
    div()
        .debug_selector(move || format!("{id}-{drawn}"))
        .w_full()
        .text_left()
        .child(Alert::warning(id, message))
}

pub(in crate::replay) fn error_message(error: &DemoError) -> String {
    if let DemoError::UnknownGameVersion { game_version } = error {
        return format!("Game version {game_version} is unsupported. Choose another replay.");
    }
    if let DemoError::DemoUnreadable { path, source } = error
        && soular_replay_file::is_archive(path)
    {
        if matches!(
            source.kind(),
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded
        ) {
            return "Free some temporary disk space to open this compressed replay.".into();
        }
        if matches!(
            source.kind(),
            ErrorKind::InvalidData | ErrorKind::UnexpectedEof | ErrorKind::Other
        ) {
            return "Could not decompress the replay. Choose a complete .dem.zst file.".into();
        }
    }
    if matches!(
        error,
        DemoError::DemoUnreadable { .. }
            | DemoError::Container(ContainerError::InputUnreadable { .. })
    ) {
        return "Could not read the file. Check that it is accessible and try again.".into();
    }
    "Could not read replay metadata. Choose a valid Deadlock replay.".into()
}

fn message(reason: &FailureReason) -> String {
    match reason {
        FailureReason::Open(error) => error_message(error),
        FailureReason::Analysis(error) => analysis_error_message(error).to_owned(),
        FailureReason::Panic(_) => PANIC_MESSAGE.to_owned(),
    }
}

fn analysis_error_message(error: &AnalysisError) -> &'static str {
    if matches!(error, AnalysisError::UnsupportedMode { .. }) {
        "Match analysis supports normal matches. Choose a replay of a normal match."
    } else {
        "Could not analyze the match. Choose a complete Deadlock replay."
    }
}
