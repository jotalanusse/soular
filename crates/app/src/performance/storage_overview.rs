use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::{
    Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Task, Window,
};

use super::details;
use crate::database::Result;
use crate::format::memory_size;
use crate::replay::layout::panel;
use crate::storage::{self, DiskUsage, PreferencesSaved, Status, watched::Imported};
use crate::theme::text::{TextRole, TextStyled as _};

pub(super) struct StorageOverview {
    usage: Option<Result<DiskUsage>>,
    pending: Option<Task<()>>,
    should_refresh: bool,
    _subscriptions: [Subscription; 3],
}

impl StorageOverview {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let imports = cx.observe_global::<Imported>(Self::refresh);
        let preferences = cx.observe_global::<PreferencesSaved>(Self::refresh);
        let activity = cx.observe_global::<Status>(|view, cx| {
            if matches!(
                storage::status(cx),
                Status::Ready | Status::Recorded | Status::BackupSaved
            ) {
                view.refresh(cx);
            }
        });
        let mut overview = Self {
            usage: None,
            pending: None,
            should_refresh: false,
            _subscriptions: [imports, preferences, activity],
        };
        overview.refresh(cx);
        overview
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            self.should_refresh = true;
            return;
        }
        if !storage::is_available(cx) {
            self.usage = Some(Err(crate::database::DatabaseError::Disconnected));
            return;
        }
        let usage = storage::disk_usage(cx);
        self.pending = Some(cx.spawn(async move |view, cx| {
            let usage = usage.await;
            let _ = view.update(cx, |view, cx| {
                view.usage = Some(usage);
                view.pending = None;
                if std::mem::take(&mut view.should_refresh) {
                    view.refresh(cx);
                }
                cx.notify();
            });
        }));
    }
}

impl Render for StorageOverview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = panel("performance-storage", "Storage", None, cx).min_w_0();
        let message = match &self.usage {
            Some(Ok(usage)) => {
                let sizes = [
                    ("storage-replays", "Replay files", usage.replay_bytes),
                    ("storage-database", "Database", usage.database_bytes),
                    ("storage-backup", "Upgrade backup", usage.backup_bytes),
                ];
                return card.children(sizes.map(|(key, label, bytes)| {
                    details::field(key, label, memory_size(bytes).to_string(), cx)
                }));
            }
            Some(Err(_)) => "Could not read local storage.",
            None => "Checking local storage…",
        };
        card.child(
            Label::new(message)
                .text_role(TextRole::Figure)
                .text_color(cx.theme().muted_foreground),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, VisualTestContext, px, size};
    use soular_test_support::TestResult;

    use super::{Imported, StorageOverview};
    use crate::configuration::Change;
    use crate::storage;
    use crate::storage::tests::{flush, install_temporary};
    use crate::test_support::{bounds, card_content_inset, open_window, pixels, test_context};

    #[test]
    fn storage_updates_on_import_and_preference_writes_without_a_performance_sample() -> TestResult
    {
        let root = tempfile::tempdir()?;
        let mut cx = test_context();
        install_temporary(&mut cx, root.path())?;
        let (window, view) = open_window(&mut cx, |_, app| app.new(StorageOverview::new))?;
        flush(&mut cx)?;
        let mut visual = VisualTestContext::from_window(window, &cx);
        let readings = |cx: &gpui::TestAppContext| {
            cx.read(|app| {
                view.read(app)
                    .usage
                    .as_ref()?
                    .as_ref()
                    .ok()
                    .map(|usage| (usage.database_bytes, usage.backup_bytes))
            })
        };
        let (database, backup) = readings(&cx).ok_or("missing storage readings")?;
        assert!(database > 0);
        assert_eq!(backup, 0);
        for width in [320., 640.] {
            cx.simulate_window_resize(window, size(px(width), px(540.)));
            cx.refresh()?;
            check_breakdown(&mut visual)?;
        }
        let snapshot = root.path().join("soular.pre-upgrade.sqlite3");
        std::fs::write(&snapshot, b"local snapshot")?;
        cx.update(|app| app.set_global(Imported));
        flush(&mut cx)?;
        assert_eq!(
            readings(&cx).map(|(_, backup)| backup),
            Some(snapshot.metadata()?.len())
        );
        std::fs::remove_file(snapshot)?;
        cx.update(|app| storage::update(app, &Change::SidebarCollapsed(true)));
        flush(&mut cx)?;
        flush(&mut cx)?;
        assert_eq!(readings(&cx).map(|(_, backup)| backup), Some(0));
        cx.quit();
        Ok(())
    }

    fn check_breakdown(visual: &mut VisualTestContext) -> TestResult {
        let card = bounds(visual, "performance-storage-card")?;
        let inset = card_content_inset(visual);
        let gap = pixels(visual, crate::theme::space::SECTION_GAP);
        let mut previous = bounds(visual, "performance-storage-heading")?;
        for id in [
            "performance-storage-replays",
            "performance-storage-database",
            "performance-storage-backup",
        ] {
            let row = bounds(visual, id)?;
            assert!(row.is_contained_within(&card));
            assert_eq!(row.left(), card.left() + inset);
            assert_eq!(row.right(), card.right() - inset);
            assert_eq!(row.top(), previous.bottom() + gap);
            previous = row;
        }
        assert_eq!(previous.bottom(), card.bottom() - inset);
        assert!(visual.debug_bounds("refresh-storage").is_none());
        Ok(())
    }

    #[test]
    fn storage_recovers_if_the_library_finishes_opening_after_the_card() -> TestResult {
        let root = tempfile::tempdir()?;
        let mut cx = test_context();
        let (window, view) = open_window(&mut cx, |_, app| app.new(StorageOverview::new))?;
        let mut visual = VisualTestContext::from_window(window, &cx);
        assert!(cx.read(|app| matches!(view.read(app).usage, Some(Err(_)))));
        assert!(
            visual
                .debug_bounds("performance-storage-database")
                .is_none()
        );
        install_temporary(&mut cx, root.path())?;
        flush(&mut cx)?;
        cx.refresh()?;
        bounds(&mut visual, "performance-storage-database")?;
        cx.quit();
        Ok(())
    }
}
