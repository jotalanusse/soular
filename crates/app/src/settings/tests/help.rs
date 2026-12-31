use std::cell::Cell;
use std::rc::Rc;

use gpui::{AppContext as _, Modifiers, VisualTestContext};
use gpui_kit::base::{TooltipDefaults, test_support::texts};
use gpui_kit::component::tooltip::Tooltip;
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::settings::SettingsPage;
use crate::storage::tests::install_temporary;
use crate::test_support::{bounds, open_window, test_context};
use crate::theme::size::DEFAULT_WINDOW;

#[test]
fn hovering_each_setting_label_shows_help_without_moving_its_switch() -> TestResult {
    let root = TemporaryDirectory::new("settings-help")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    cx.simulate_window_resize(window, DEFAULT_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let shown = Rc::new(Cell::new(0));
    let observed = shown.clone();
    let _observation = cx
        .update(|app| app.observe_new::<Tooltip>(move |_, _, _| observed.set(observed.get() + 1)));
    let delay = cx.update(|app| TooltipDefaults::global(app).show_delay());
    for (title, id) in [
        ("Save matches automatically", "save-matches"),
        ("Automatic backfill", "automatic-backfill"),
        ("Find Deadlock replays automatically", "find-replays"),
        ("Process directories", "process-directories"),
    ] {
        let label = visual
            .update(|window, _| {
                texts(window)
                    .into_iter()
                    .find(|text| text.visible() && text.text() == title)
                    .map(|text| text.bounds())
            })
            .ok_or(title)?;
        let switch = bounds(&mut visual, id)?;
        assert!(label.right() < switch.left(), "{title}");
        assert!(label.center().y >= switch.top() && label.center().y <= switch.bottom());
        let before = shown.get();
        visual.simulate_mouse_move(label.center(), None, Modifiers::default());
        cx.run_until_parked();
        cx.executor().advance_clock(delay);
        cx.run_until_parked();
        assert_eq!(shown.get(), before + 1, "{title}");
        assert_eq!(bounds(&mut visual, id)?, switch);
    }
    cx.quit();
    Ok(())
}
