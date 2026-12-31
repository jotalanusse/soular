use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext as _, Context, IntoElement, Modifiers, Render, VisualTestContext, Window, div,
};
use gpui_kit::component::ActiveTheme as _;
use soular_test_support::TestResult;

use super::{Kind, show, success, with_undo};
use crate::test_support::{assert_cursor, bounds, click, open_window, pixels, test_context};
use crate::theme::{size, space};

struct Host;

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[test]
fn three_messages_stack_from_the_bottom_right_and_the_fourth_retires_the_oldest() -> TestResult {
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_window(&mut cx, |_, app| app.new(|_| Host))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    visual.update(|window, app| {
        show(Kind::Info, "Started", window, app);
        success("Copied", window, app);
        show(Kind::Warning, "File changed", window, app);
        show(Kind::Error, "Delete failed", window, app);
    });
    for dimensions in [size::MIN_WINDOW, size::DEFAULT_WINDOW] {
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
        let (right, bottom) = visual.update(|_, app| {
            let margins = &app.theme().notification.margins;
            (margins.right, margins.bottom)
        });
        assert!(visual.debug_bounds("toast-info").is_none());
        let gap = pixels(&mut visual, space::SECTION_GAP);
        let mut edge = dimensions.height - bottom;
        for key in ["toast-error", "toast-warning", "toast-success"] {
            let row = bounds(&mut visual, key)?;
            assert_eq!(row.right(), dimensions.width - right);
            assert_eq!(row.bottom(), edge);
            edge = row.top() - gap;
        }
    }
    click(&mut visual, "toast-warning")?;
    cx.refresh()?;
    assert!(visual.debug_bounds("toast-warning").is_none());
    assert!(visual.debug_bounds("toast-info").is_none());
    bounds(&mut visual, "toast-error")?;
    let close = bounds(&mut visual, "dismiss-toast-success")?;
    let control = pixels(&mut visual, size::CONTROL);
    assert!(close.size.width >= control && close.size.height >= control);
    assert!(close.is_contained_within(&bounds(&mut visual, "toast-success")?));
    assert_cursor(
        &mut visual,
        &mut cx,
        "dismiss-toast-success",
        gpui::CursorStyle::PointingHand,
    )?;
    assert!(visual.update(|window, app| {
        let button = window.pixel_snap_bounds(close).scale(window.scale_factor());
        window.painted_quads().iter().any(|quad| {
            quad.bounds == button && quad.background.as_solid() == Some(app.theme().button_active)
        })
    }));
    click(&mut visual, "dismiss-toast-success")?;
    cx.refresh()?;
    assert!(visual.debug_bounds("toast-success").is_none());
    bounds(&mut visual, "toast-error")?;
    cx.quit();
    Ok(())
}

#[test]
fn hovering_pauses_expiry_and_new_messages_keep_their_full_lifetime() -> TestResult {
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_window(&mut cx, |_, app| app.new(|_| Host))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    visual.update(|window, app| success("Copied", window, app));
    cx.refresh()?;
    cx.executor().advance_clock(Duration::from_secs(3));
    let center = bounds(&mut visual, "toast-success")?.center();
    visual.simulate_mouse_move(center, None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    visual.update(|window, app| show(Kind::Warning, "Changed", window, app));
    cx.refresh()?;
    bounds(&mut visual, "toast-success")?;
    visual.simulate_mouse_move(gpui::Point::default(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    cx.refresh()?;
    assert!(visual.debug_bounds("toast-success").is_none());
    bounds(&mut visual, "toast-warning")?;
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    cx.refresh()?;
    assert!(visual.debug_bounds("toast-warning").is_none());
    cx.quit();
    Ok(())
}

#[test]
fn clicking_the_message_discards_undo_without_running_it() -> TestResult {
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_window(&mut cx, |_, app| app.new(|_| Host))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    visual.update(|window, app| {
        with_undo("test", "Changed", window, app, |_, _| {
            panic!("dismissal ran undo")
        });
    });
    cx.refresh()?;
    click(&mut visual, "toast-info")?;
    cx.refresh()?;
    assert!(visual.debug_bounds("toast-info").is_none());
    cx.quit();
    Ok(())
}

#[test]
fn undo_runs_only_the_latest_action_once_and_dismisses_the_toast() -> TestResult {
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_window(&mut cx, |_, app| app.new(|_| Host))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let calls = Rc::new(Cell::new(0));
    let observed = Rc::clone(&calls);
    visual.update(|window, app| {
        with_undo("setting", "On", window, app, |_, _| {
            panic!("stale undo ran")
        });
        with_undo("setting", "Off", window, app, move |_, _| {
            observed.set(observed.get() + 1);
        });
    });
    cx.refresh()?;
    let messages = visual.update(|window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|label| label.visible() && matches!(label.text(), "On" | "Off"))
            .map(|label| label.text().to_owned())
            .collect::<Vec<_>>()
    });
    assert_eq!(messages, ["Off"]);
    assert_cursor(
        &mut visual,
        &mut cx,
        "toast-action",
        gpui::CursorStyle::PointingHand,
    )?;
    let undo = bounds(&mut visual, "toast-action")?.center();
    visual.simulate_click(undo, Modifiers::default());
    visual.simulate_click(undo, Modifiers::default());
    assert_eq!(calls.get(), 1);
    cx.refresh()?;
    assert!(visual.debug_bounds("toast-action").is_none());
    cx.quit();
    Ok(())
}
