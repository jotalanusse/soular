use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, Bounds, Entity, Modifiers, Pixels, Rems, Render, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowOptions,
};
use gpui_wgpu::CosmicTextSystem;
use soular_test_support::TestResult;

pub(crate) fn test_context() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(CosmicTextSystem::new("IBM Plex Sans")),
    )
}

pub(crate) fn headless_test_context(headless: &gpui::HeadlessAppContext) -> TestAppContext {
    let dispatcher = headless
        .background_executor
        .dispatcher()
        .as_test()
        .expect("GPUI headless windows use the test dispatcher");
    let mut cx = TestAppContext::build(dispatcher.clone(), None);
    cx.app = std::rc::Rc::clone(&headless.app);
    cx.background_executor = headless.background_executor.clone();
    cx.foreground_executor = headless.foreground_executor.clone();
    cx
}

pub(crate) fn init(app: &mut App) {
    crate::app::init(app);
    crate::app::bind_keys(app);
    crate::theme::install(app).expect("the Soular theme applies");
}

pub(crate) fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> TestResult<(AnyWindowHandle, Entity<V>)> {
    let window = cx.update(|app| {
        init(app);
        gpui_kit::open_window(WindowOptions::default(), app, build)
    })?;
    cx.refresh()?;
    cx.run_until_parked();
    Ok(window)
}

pub(crate) fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

pub(crate) fn pixels(visual: &mut VisualTestContext, length: Rems) -> Pixels {
    visual.update(|window, _| length.to_pixels(window.rem_size()))
}

pub(crate) fn card_content_inset(visual: &mut VisualTestContext) -> Pixels {
    pixels(visual, crate::theme::space::CARD_INSET) + crate::theme::border::HAIRLINE
}

pub(crate) fn bounds(
    visual: &mut VisualTestContext,
    selector: &'static str,
) -> TestResult<Bounds<Pixels>> {
    Ok(visual.debug_bounds(selector).ok_or(selector)?)
}

pub(crate) fn assert_empty_search(
    visual: &mut VisualTestContext,
    container: &'static str,
    expected: &str,
) -> TestResult {
    let area = bounds(visual, container)?;
    let message = bounds(visual, "empty-search-message")?;
    assert!(message.is_contained_within(&area));
    assert!((message.center().x - area.center().x).abs() <= gpui::px(1.));
    assert!((message.center().y - area.center().y).abs() <= gpui::px(1.));
    let labels = visual.update(|window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|label| label.visible() && message.contains(&label.bounds().center()))
            .map(|label| label.text().to_owned())
            .collect::<Vec<_>>()
    });
    assert_eq!(labels, [expected]);
    Ok(())
}

pub(crate) fn assert_cursor(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    selector: &'static str,
    expected: gpui::CursorStyle,
) -> TestResult {
    let center = bounds(visual, selector)?.center();
    visual.simulate_mouse_move(center, None, Modifiers::default());
    cx.refresh()?;
    let id = visual.update(|window, _| window.window_handle().window_id().as_u64());
    let state = cx.read(App::debug_state);
    let window = state["windows"]
        .as_array()
        .and_then(|windows| windows.iter().find(|window| window["id"] == id))
        .ok_or("missing test window")?;
    assert_eq!(
        window["cursor_style"],
        serde_json::to_value(expected)?,
        "{selector}"
    );
    Ok(())
}

pub(crate) fn click(visual: &mut VisualTestContext, selector: &'static str) -> TestResult {
    let center = bounds(visual, selector)?.center();
    visual.simulate_click(center, Modifiers::default());
    Ok(())
}
