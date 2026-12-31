use gpui::{AppContext as _, CursorStyle, VisualTestContext, block_on, px, size};
use soular_test_support::{TemporaryDirectory, TestResult};

use super::SettingsPage;
use crate::database::preferences;
use crate::storage::{
    self,
    tests::{flush, install_temporary},
};
use crate::test_support::{assert_cursor, click, open_window, test_context};

#[test]
fn processing_switches_persist_independently_while_saving_is_paused() -> TestResult {
    let root = TemporaryDirectory::new("processing-switches")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    cx.simulate_window_resize(window, size(px(1280.), px(1000.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert_cursor(&mut visual, &mut cx, "scan-now", CursorStyle::PointingHand)?;
    for (switch, should_save, should_import, should_backfill) in [
        ("save-matches", false, true, true),
        ("process-directories", false, false, true),
        ("automatic-backfill", false, false, false),
        ("save-matches", true, false, false),
        ("process-directories", true, true, false),
    ] {
        click(&mut visual, switch)?;
        flush(&mut cx)?;
        cx.refresh()?;
        let config = cx.read(storage::configuration);
        assert_eq!(config.should_save_match_history, should_save);
        assert_eq!(config.should_process_directories, should_import);
        assert_eq!(config.should_backfill_matches, should_backfill);
        let read = cx.read(|app| {
            storage::request(app, "test", |db, _| preferences::load(&mut db.connection))
        });
        assert_eq!(block_on(read)?.1, config);
    }
    cx.quit();
    Ok(())
}
