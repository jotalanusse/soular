use std::path::Path;

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use soular_test_support::TestResult;

use super::{Status, UpdatePanel};
use crate::about::AboutPage;
use crate::configuration::UpdatePreferences;
use crate::diagnostics::performance::PerformanceSampler;
use crate::replay::ReplayView;
use crate::storage::{self, tests::install_temporary};
use crate::test_support::{bounds, click, open_window, test_context};
use crate::updates::Update;

fn start(
    root: &Path,
    check: fn() -> Result<Option<Update>, String>,
) -> TestResult<(TestAppContext, VisualTestContext, Entity<UpdatePanel>)> {
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    install_temporary(&mut cx, root)?;
    let (window, about) = open_window(&mut cx, |window, app| {
        let replay = app.new(|_| ReplayView::default());
        let sampler = app.new(|cx| PerformanceSampler::new(replay.downgrade(), cx));
        app.new(|cx| {
            let mut page = AboutPage::new(replay, sampler, window, cx);
            page.updates =
                Some(cx.new(|cx| {
                    UpdatePanel::new(check, |_| Err("interrupted".to_owned()), window, cx)
                }));
            page
        })
    })?;
    let panel = cx
        .read(|app| about.read(app).updates.clone())
        .ok_or("missing update panel")?;
    cx.refresh()?;
    let visual = VisualTestContext::from_window(window, &cx);
    Ok((cx, visual, panel))
}

fn press(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    selector: &'static str,
) -> TestResult {
    click(visual, selector)?;
    cx.run_until_parked();
    cx.refresh()?;
    Ok(())
}

#[test]
fn later_keeps_the_update_available_and_a_failed_install_does_not_quit() -> TestResult {
    let root = tempfile::tempdir()?;
    let (mut cx, mut visual, panel) = start(root.path(), || Ok(Some(Update::for_test("1.0.1"))))?;
    press(&mut cx, &mut visual, "update-later")?;
    assert!(visual.debug_bounds("install-update").is_none());
    press(&mut cx, &mut visual, "review-update")?;
    press(&mut cx, &mut visual, "install-update")?;
    bounds(&mut visual, "update-failed")?;
    bounds(&mut visual, "install-update")?;
    assert!(cx.read(|app| matches!(panel.read(app).status, Status::Failed(_))));
    cx.quit();
    Ok(())
}

#[test]
fn skipping_hides_only_one_release_and_muting_keeps_a_review_action_across_restarts() -> TestResult
{
    let root = tempfile::tempdir()?;
    let release = || Ok(Some(Update::for_test("1.0.1")));
    let (mut cx, mut visual, _) = start(root.path(), release)?;
    press(&mut cx, &mut visual, "skip-update")?;
    cx.quit();

    let (mut cx, mut visual, _) = start(root.path(), release)?;
    assert!(visual.debug_bounds("install-update").is_none());
    assert!(visual.debug_bounds("toast-action").is_none());
    press(&mut cx, &mut visual, "review-update")?;
    press(&mut cx, &mut visual, "mute-update-dialog")?;
    press(&mut cx, &mut visual, "update-later")?;
    cx.quit();

    let newer = || Ok(Some(Update::for_test("1.0.2")));
    let (mut cx, mut visual, _) = start(root.path(), newer)?;
    assert!(visual.debug_bounds("install-update").is_none());
    press(&mut cx, &mut visual, "toast-action")?;
    press(&mut cx, &mut visual, "update-later")?;
    press(&mut cx, &mut visual, "restore-prompts")?;
    assert_eq!(
        cx.read(storage::configuration).updates,
        UpdatePreferences::default()
    );
    cx.quit();

    let (cx, mut visual, _) = start(root.path(), newer)?;
    bounds(&mut visual, "install-update")?;
    cx.quit();
    Ok(())
}

#[test]
fn offline_startup_leaves_the_window_usable_and_about_can_retry() -> TestResult {
    let root = tempfile::tempdir()?;
    let (mut cx, mut visual, panel) = start(root.path(), || Err("offline".to_owned()))?;
    assert!(cx.read(|app| matches!(panel.read(app).status, Status::Unavailable)));
    assert!(visual.debug_bounds("install-update").is_none());
    assert!(visual.debug_bounds("toast-action").is_none());
    cx.update(|app| panel.update(app, |panel, _| panel.check = || Ok(None)));
    press(&mut cx, &mut visual, "check-updates")?;
    assert!(cx.read(|app| matches!(panel.read(app).status, Status::Current)));
    cx.quit();
    Ok(())
}
