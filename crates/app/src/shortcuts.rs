use gpui_kit::component::{ActiveTheme as _, kbd::Kbd};
use gpui_kit::{
    App, Div, InteractiveElement as _, KeyBinding, KeyContext, KeyDownEvent, Keystroke, NoAction,
    ParentElement as _, SharedString, Styled as _, Window, div,
};

use crate::replay::layout::panel;
use crate::theme::text::{TextRole, TextStyled as _};
use crate::theme::{size, space};

pub(crate) const PLAYBACK_CONTEXT: &str = "SoularPlayback";
pub(crate) const SKIP_SECONDS: u32 = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaybackCommand {
    Toggle,
    Rewind,
    Forward,
    Faster,
    Slower,
}

impl PlaybackCommand {
    const ALL: [Self; 5] = [
        Self::Toggle,
        Self::Rewind,
        Self::Forward,
        Self::Faster,
        Self::Slower,
    ];

    pub(crate) fn resolve(event: &KeyDownEvent, window: &Window) -> Option<Self> {
        if event.keystroke.modifiers.modified() || event.prefer_character_input {
            return None;
        }
        let command = Self::ALL
            .into_iter()
            .find(|command| command.key() == event.keystroke.key)?;
        let contexts = window.context_stack();
        (playback_active(&contexts) && !editing(&contexts)).then_some(command)
    }

    pub(crate) const fn repeats(self) -> bool {
        matches!(self, Self::Rewind | Self::Forward)
    }

    pub(crate) fn label(self) -> SharedString {
        match self {
            Self::Toggle => "Play or pause".into(),
            Self::Rewind => format!("Go back {SKIP_SECONDS} seconds").into(),
            Self::Forward => format!("Skip forward {SKIP_SECONDS} seconds").into(),
            Self::Faster => "Increase playback speed".into(),
            Self::Slower => "Decrease playback speed".into(),
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Toggle => "space",
            Self::Rewind => "left",
            Self::Forward => "right",
            Self::Faster => "up",
            Self::Slower => "down",
        }
    }
}

pub(crate) fn disable_navigation_bindings(app: &mut App) {
    app.bind_keys(["tab", "shift-tab"].map(|key| KeyBinding::new(key, NoAction, Some("Root"))));
    let secondary_confirm = if app.platform_info().is_mac() {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    app.bind_keys([KeyBinding::new(secondary_confirm, NoAction, Some("Select"))]);
    app.bind_keys(
        ["space", "enter", "up", "down"]
            .map(|key| KeyBinding::new(key, NoAction, Some("Select || Popover"))),
    );
}

pub(crate) fn suppress_navigation(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    let key = event.keystroke.key.as_str();
    if event.keystroke.modifiers.modified()
        || event.prefer_character_input
        || !matches!(
            key,
            "space" | "enter" | "home" | "end" | "left" | "right" | "up" | "down"
        )
    {
        return;
    }
    let contexts = window.context_stack();
    if editing(&contexts)
        || (playback_active(&contexts) && PlaybackCommand::ALL.iter().any(|cmd| cmd.key() == key))
    {
        return;
    }
    window.prevent_default();
    cx.stop_propagation();
}

pub(crate) fn reference(cx: &App) -> Div {
    let keys = PlaybackCommand::ALL.into_iter().filter_map(|command| {
        let key = command.key();
        let stroke = Keystroke::parse(key).ok()?;
        Some(
            div()
                .debug_selector(move || format!("shortcut-{key}"))
                .flex()
                .items_center()
                .gap(space::WIDE_GAP)
                .min_h(size::CONTROL)
                .child(
                    div()
                        .debug_selector(move || format!("shortcut-keys-{key}"))
                        .flex()
                        .flex_none()
                        .w(size::CONTROL * 2.)
                        .child(keycap(stroke, cx)),
                )
                .child(
                    div()
                        .debug_selector(move || format!("shortcut-action-{key}"))
                        .text_role(TextRole::Body)
                        .child(command.label()),
                ),
        )
    });
    div().flex().items_start().child(
        panel("playback-shortcuts", "Replay controls", None, cx)
            .flex_none()
            .max_w_full()
            .child(
                div()
                    .text_role(TextRole::Figure)
                    .text_color(cx.theme().muted_foreground)
                    .child("In Overview and Comparison only"),
            )
            .children(keys),
    )
}

fn editing(contexts: &[KeyContext]) -> bool {
    contexts.iter().any(|context| {
        context.contains("Input") || context.contains("List") || context.contains("Picker")
    })
}

fn playback_active(contexts: &[KeyContext]) -> bool {
    contexts
        .iter()
        .any(|context| context.contains(PLAYBACK_CONTEXT))
}

fn keycap(stroke: Keystroke, cx: &App) -> Kbd {
    Kbd::new(stroke)
        .outline()
        .text_role(TextRole::Figure)
        .text_color(cx.theme().foreground)
        .px(space::SECTION_GAP)
        .py(space::ITEM_GAP)
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::test_support::{TextSnapshot, texts};
    use gpui_kit::{AppContext as _, Context, IntoElement, Render, Window};
    use soular_test_support::TestResult;

    use crate::test_support::{bounds, open_window, selector, test_context};

    struct ShortcutPage;

    impl Render for ShortcutPage {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            super::reference(cx)
        }
    }

    #[test]
    fn replay_keys_and_actions_share_left_edges_in_separate_columns() -> TestResult {
        let mut cx = test_context();
        let (window, _) = open_window(&mut cx, |_, app| app.new(|_| ShortcutPage))?;
        cx.simulate_window_resize(window, crate::theme::size::MIN_WINDOW);
        cx.refresh()?;
        let mut visual = gpui::VisualTestContext::from_window(window, &cx);
        let panel = bounds(&mut visual, "playback-shortcuts-card")?;
        let heading = bounds(&mut visual, "playback-shortcuts-title")?;
        let action_left = bounds(&mut visual, "shortcut-action-space")?.left();
        let mut previous_bottom = heading.bottom();
        for key in ["space", "left", "right", "up", "down"] {
            let row = bounds(&mut visual, selector(format!("shortcut-{key}")))?;
            let keycap = bounds(&mut visual, selector(format!("shortcut-keys-{key}")))?;
            let action = bounds(&mut visual, selector(format!("shortcut-action-{key}")))?;
            let labels = key_labels(&mut visual, keycap);
            assert_eq!(labels.len(), 1);
            let stroke = gpui::Keystroke::parse(key)?;
            assert_eq!(labels[0].text(), super::Kbd::format(&stroke));
            assert_eq!(keycap.left(), heading.left());
            assert_eq!(action.left(), action_left);
            assert!(keycap.right() < action.left());
            assert!(row.contains(&keycap.center()));
            assert!(row.contains(&action.center()));
            assert!(row.top() >= previous_bottom);
            assert!(row.bottom() <= panel.bottom());
            previous_bottom = row.bottom();
        }
        cx.quit();
        Ok(())
    }

    fn key_labels(
        visual: &mut gpui::VisualTestContext,
        area: gpui::Bounds<gpui::Pixels>,
    ) -> Vec<TextSnapshot> {
        visual.update(|window, _| {
            texts(window)
                .into_iter()
                .filter(|label| label.visible() && area.contains(&label.bounds().center()))
                .collect()
        })
    }
}
