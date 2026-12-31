use crate::performance::HistoryRange;

#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is an independent user preference"
)]
pub(crate) struct Configuration {
    pub(crate) is_sidebar_collapsed: bool,
    pub(crate) performance_range: HistoryRange,
    pub(crate) updates: UpdatePreferences,
    pub(crate) should_save_match_history: bool,
    pub(crate) should_process_directories: bool,
    pub(crate) should_backfill_matches: bool,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            is_sidebar_collapsed: false,
            performance_range: HistoryRange::DEFAULT,
            updates: UpdatePreferences::default(),
            should_save_match_history: true,
            should_process_directories: true,
            should_backfill_matches: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UpdatePreferences {
    pub(crate) is_dialog_muted: bool,
    pub(crate) skipped_version: Option<String>,
}

#[derive(Debug)]
pub(crate) enum Change {
    SidebarCollapsed(bool),
    PerformanceRange(HistoryRange),
    UpdatePrompts(UpdatePreferences),
    SaveMatchHistory(bool),
    ProcessDirectories(bool),
    BackfillMatches(bool),
}

impl Change {
    pub(crate) fn apply(&self, config: &mut Configuration) -> bool {
        let before = config.clone();
        match *self {
            Self::SidebarCollapsed(value) => config.is_sidebar_collapsed = value,
            Self::PerformanceRange(range) => config.performance_range = range,
            Self::UpdatePrompts(ref prompts) => config.updates.clone_from(prompts),
            Self::SaveMatchHistory(value) => config.should_save_match_history = value,
            Self::ProcessDirectories(value) => config.should_process_directories = value,
            Self::BackfillMatches(value) => config.should_backfill_matches = value,
        }
        *config != before
    }
}
