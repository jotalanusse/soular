mod buttons;

use std::collections::HashSet;

use gpui_kit::{Context, Task};

use super::{Library, ReplayRequest};
use crate::database::replays::Recording;
use crate::storage::replays::{self, ReplayAction};

#[derive(Default)]
pub(super) struct ReplayActions {
    present: HashSet<String>,
    notice: Option<&'static str>,
    verification: Option<Task<()>>,
}

impl ReplayActions {
    pub(super) fn reset(&mut self) {
        self.present.clear();
        self.verification = None;
        self.notice = None;
    }

    pub(super) fn refresh(&mut self, present: HashSet<String>) {
        self.present = present;
    }

    pub(super) fn notice(&self) -> Option<&'static str> {
        self.notice
    }
}

impl Library {
    fn contains_recording(&self, file: &Recording) -> bool {
        self.content
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .is_some_and(|page| page.files().contains(file))
    }

    fn request_recording(&mut self, file: Recording, action: ReplayAction, cx: &mut Context<Self>) {
        if self.files.verification.is_some()
            || !self.contains_recording(&file)
            || !self.files.present.contains(&file.id)
        {
            return;
        }
        self.files.notice = match action {
            ReplayAction::Play => Some("Verifying replay…"),
            ReplayAction::Reveal => None,
        };
        self.files.verification = Some(cx.spawn(async move |view, cx| {
            let result = replays::verified(cx, file.clone(), action).await;
            let _ = view.update(cx, |view, cx| {
                view.files.verification = None;
                view.files.notice = None;
                if view.contains_recording(&file) {
                    if let Ok(Some(verified)) = result {
                        cx.emit(ReplayRequest {
                            action,
                            file: verified,
                        });
                    } else {
                        view.files.present.remove(&file.id);
                        view.files.notice = Some(
                            "Could not verify the selected file. Check the file or scan again.",
                        );
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
