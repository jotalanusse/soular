mod charts;
mod dashboard;
mod dictionary;
#[cfg(test)]
mod drawn_paths;
mod event_overlay;
mod formations;
#[cfg(feature = "frame-bench")]
pub(crate) mod frame_bench;
mod lane_comparison;
mod lane_heading;
mod lanes;
pub(crate) mod layout;
mod lineup;
mod load;
mod map;
mod marker_geometry;
mod model;
mod objective_markers;
mod playback;
mod player_portrait;
mod saved;
mod scoreboard;
mod scroll;
mod selection;
mod statistic_controls;
mod team_label;
#[cfg(test)]
mod tests;
mod time_axis;
mod transcript;
mod transport;
mod views;

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, ExternalPaths, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, PathPromptOptions, Render, ScrollHandle,
    Styled as _, Task, Window, div,
};

use soular_ids::GameVersion;

use self::dashboard::Dashboard;
use self::load::{FailureReason, OpenedReplay, PendingLoad, ReplaySource};
use crate::diagnostics::performance::{Frames, PerformanceSampler};
use crate::library::model::ReplayFile;
use crate::shortcuts::{PLAYBACK_CONTEXT, PlaybackCommand};

pub(crate) use self::{
    dictionary::MetricDictionary,
    load::import_record,
    model::{statistics::Statistic, team_name},
    saved::{SavedDashboard, SavedLayout},
    team_label::team_marker,
};

#[derive(Default)]
pub(crate) struct ReplayView {
    scroll: ScrollHandle,
    sampler: Option<gpui_kit::WeakEntity<PerformanceSampler>>,
    opened: Option<OpenedReplay>,
    picker_task: Option<Task<()>>,
    pending: Option<PendingLoad>,
    is_library_open: bool,
    failure: Option<FailedReplay>,
    dashboard: Option<Entity<Dashboard>>,
    playback_focus: Option<FocusHandle>,
    selection_error: Option<SelectionError>,
}

impl ReplayView {
    pub(crate) fn game_version(&self) -> Option<GameVersion> {
        self.opened
            .as_ref()
            .map(|replay| replay.replay.game_version)
    }

    pub(crate) fn failure_variant(&self) -> Option<String> {
        Some(self.failure.as_ref()?.reason.variant())
    }

    pub(crate) fn playback_focus(&self) -> Option<FocusHandle> {
        self.playback_focus.clone()
    }

    pub(crate) fn playback_fps(&self, cx: &App) -> Option<f64> {
        self.dashboard.as_ref()?.read(cx).frame_rate.last_fps()
    }

    pub(crate) fn attach_performance(&mut self, sampler: &Entity<PerformanceSampler>) {
        self.sampler = Some(sampler.downgrade());
    }

    pub(crate) fn index_memory(&self) -> Option<soular_analysis::MapIndexMemory> {
        Some(self.opened.as_ref()?.replay.map.as_ref()?.index_memory)
    }

    pub(crate) fn live_frames(&self, cx: &App) -> Option<Frames> {
        self.dashboard.as_ref()?.read(cx).frame_rate.live()
    }

    fn mark(&self, cx: &mut Context<Self>) {
        if let Some(sampler) = &self.sampler {
            let _ = sampler.update(cx, |sampler, _| sampler.mark());
        }
    }

    pub(crate) fn choose_replay(&mut self, cx: &mut Context<Self>) {
        if self.is_choosing_replay() {
            return;
        }

        tracing::debug!(event = "picker.opened", "opening replay chooser");
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open replay".into()),
        });
        self.selection_error = None;
        self.picker_task = Some(cx.spawn(async move |view, cx| {
            let selection = selection.await;
            let _ = view.update(cx, move |view, cx| {
                view.picker_task = None;
                if let Ok(Ok(paths)) = selection {
                    if let Some(path) = paths.and_then(|paths| paths.into_iter().next()) {
                        tracing::debug!(event = "picker.selected", "replay file selected");
                        view.load_path(path, cx);
                    } else {
                        tracing::debug!(event = "picker.canceled", "replay chooser canceled");
                    }
                } else {
                    tracing::warn!(event = "picker.failed", "could not open replay chooser");
                    view.selection_error = Some(SelectionError::FileChooser);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn pause(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &self.dashboard {
            view.update(cx, Dashboard::pause);
        }
    }

    pub(crate) fn switch_between_library_and_replay(&mut self, cx: &mut Context<Self>) {
        self.pause(cx);
        self.is_library_open = !self.is_library_open;
        tracing::debug!(
            event = "ui.library_changed",
            library_open = self.is_library_open,
            "replay library visibility changed"
        );
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn pin_tick(
        &self,
        tick: soular_analysis::GameTick,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let time = self.opened.as_ref().ok_or("no replay is open")?.replay.time;
        let dashboard = self.dashboard.clone().ok_or("the dashboard is not drawn")?;
        dashboard.update(cx, |view, cx| {
            view.pin_tick(tick.clamp(time.start, time.victory), cx);
        });
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn first_paused_tick(&self) -> Option<soular_analysis::GameTick> {
        let prepared = &self.opened.as_ref()?.replay;
        (prepared.time.start.0..=prepared.time.victory.0)
            .map(soular_analysis::GameTick)
            .find(|&tick| prepared.is_paused_at(tick))
    }

    #[cfg(test)]
    pub(crate) fn first_pawn_disagreement(
        &self,
        from: soular_analysis::GameTick,
    ) -> Option<soular_analysis::GameTick> {
        let prepared = &self.opened.as_ref()?.replay;
        prepared
            .roster
            .iter()
            .filter_map(|named| {
                let changes = prepared
                    .hero_states()
                    .changes(named.player.lobby_player_slot);
                changes.iter().find_map(|&(tick, frame)| {
                    let frame = frame.filter(|_| tick >= from)?;
                    (frame.pawn.map(|pawn| pawn.health) != Some(frame.spectator_health))
                        .then_some(tick)
                })
            })
            .min()
    }

    #[cfg(test)]
    pub(crate) fn load_for_test(&mut self, path: PathBuf, load: TestLoad, cx: &mut Context<Self>) {
        let pending = match load {
            TestLoad::Panic => PendingLoad::start_with(path, cx, |_, _, _, _, _| {
                panic!("the reader met input it cannot handle")
            }),
            TestLoad::WithoutArtwork => PendingLoad::start_with(path, cx, |path, _, _, _, _| {
                let replay = load::replay_plan(None)
                    .open(path)
                    .map_err(FailureReason::Analysis)?;
                Ok(OpenedReplay {
                    path: path.to_path_buf(),
                    record: None,
                    replay: Arc::new(model::PreparedReplay::from_replay(replay, None)),
                })
            }),
        };
        self.begin_load(pending, cx);
    }

    fn is_choosing_replay(&self) -> bool {
        self.picker_task.is_some()
    }

    fn drop_replay(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if self.is_choosing_replay() {
            return;
        }
        if let [path] = paths.paths() {
            tracing::debug!(event = "picker.dropped", "replay file dropped");
            self.load_path(path.clone(), cx);
        } else {
            tracing::debug!(
                event = "picker.drop_rejected",
                file_count = paths.paths().len(),
                "expected one replay file"
            );
            self.selection_error = Some(SelectionError::FileCount);
            cx.notify();
        }
    }

    pub(crate) fn load_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let pending = PendingLoad::start(ReplaySource::Path(path), cx);
        self.begin_load(pending, cx);
    }

    pub(crate) fn load_verified(&mut self, file: ReplayFile, cx: &mut Context<Self>) {
        let pending = PendingLoad::start(ReplaySource::Verified(file), cx);
        self.begin_load(pending, cx);
    }

    fn begin_load(&mut self, pending: PendingLoad, cx: &mut Context<Self>) {
        self.failure = None;
        self.selection_error = None;
        self.pause(cx);
        self.is_library_open = false;
        self.mark(cx);
        if let Some(previous) = &self.pending {
            previous.supersede();
        }
        self.pending = Some(pending);
        cx.notify();
    }

    fn finish_load(
        &mut self,
        result: Result<OpenedReplay, FailureReason>,
        opening: crate::storage::ReplayOpening,
        file: Option<ReplayFile>,
        cx: &mut Context<Self>,
    ) {
        let Some(load) = self.pending.take() else {
            return;
        };
        load.finish(&result);
        match result {
            Ok(mut replay) => {
                opening.accept(cx, file, replay.record.take());
                self.mark(cx);
                self.dashboard = None;
                self.opened = Some(replay);
                self.is_library_open = false;
            }
            Err(error) => {
                self.mark(cx);
                self.is_library_open = true;
                self.failure = Some(FailedReplay {
                    path: load.path.clone(),
                    reason: error,
                });
            }
        }
        cx.notify();
    }

    fn playback_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_choosing_replay() || self.pending.is_some() || self.is_library_open {
            return;
        }
        let Some(dashboard) = &self.dashboard else {
            return;
        };
        let Some(command) = PlaybackCommand::resolve(event, window) else {
            return;
        };
        window.prevent_default();
        cx.stop_propagation();
        if !event.is_held || command.repeats() {
            dashboard.update(cx, |view, cx| view.playback_command(command, window, cx));
        }
    }

    fn ready_dashboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Dashboard>> {
        let replay = self.opened.as_ref()?;
        let dashboard = self.dashboard.get_or_insert_with(|| {
            let prepared = Arc::clone(&replay.replay);
            let started = std::time::Instant::now();
            cx.new(|cx| {
                let mut view = Dashboard::new(prepared, window, cx);
                view.sampler.clone_from(&self.sampler);
                tracing::debug!(
                    event = "ui.dashboard_ready",
                    elapsed_ms = started.elapsed().as_millis(),
                    "replay dashboard initialized"
                );
                view
            })
        });
        Some(dashboard.clone())
    }
}

impl Render for ReplayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("replay-view")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background);
        if self.pending.is_none()
            && !self.is_library_open
            && let Some(dashboard) = self.ready_dashboard(window, cx)
        {
            let focus = self.playback_focus.get_or_insert_with(|| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                focus
            });
            return root
                .track_focus(focus)
                .key_context(PLAYBACK_CONTEXT)
                .capture_key_down(cx.listener(Self::playback_key))
                .child(dashboard);
        }
        self.playback_focus = None;
        root.child(crate::scroll::page(
            "replay-content",
            &self.scroll,
            cx,
            |view, _, _, cx| {
                let body = match &view.pending {
                    Some(load) => views::loading(load, cx),
                    None => views::library(view, cx),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::theme::space::SECTION_GAP)
                    .p(crate::theme::space::PAGE_INSET)
                    .child(body)
            },
        ))
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum TestLoad {
    Panic,
    WithoutArtwork,
}

struct FailedReplay {
    path: PathBuf,
    reason: FailureReason,
}

#[derive(Clone, Copy)]
enum SelectionError {
    FileChooser,
    FileCount,
}

impl SelectionError {
    const fn message(self) -> &'static str {
        match self {
            Self::FileChooser => "Could not open the file chooser. Try opening it again.",
            Self::FileCount => "Drop one replay file at a time.",
        }
    }
}
