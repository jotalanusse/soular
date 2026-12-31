mod diagnostics;
mod source;
#[cfg(test)]
mod tests;

use std::any::Any;
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, Context, Task};

use soular_analysis::{AnalysisError, Metric, PlayerMetric, ReplayPlan, SpatialDetail};
use soular_demo::ids::MatchId;
use soular_demo::{Demo, DemoError, DemoInfo};
use soular_game_data::ReplayMapArtwork;

use crate::library::model::MatchRecord;
use crate::storage::ReplayOpening;

use self::diagnostics::LoadLog;
use super::ReplayView;
use super::map::authored_position;
use super::model::{PreparedMatch, PreparedReplay};

pub(super) use source::ReplaySource;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
pub(super) enum LoadMode {
    ViewOnly,
    RecordHistory,
}

pub(super) struct OpenedReplay {
    #[cfg(test)]
    pub(super) path: PathBuf,
    pub(super) replay: Arc<PreparedReplay>,
    pub(super) record: Option<Arc<MatchRecord>>,
}

impl OpenedReplay {
    #[cfg(any(test, feature = "frame-bench"))]
    pub(super) fn open(path: &Path) -> Result<Self, FailureReason> {
        let log = LoadLog::start();
        let result = Self::read(
            path,
            log.id,
            LoadMode::ViewOnly,
            |_| {},
            || ControlFlow::Continue(()),
        );
        log.finish(&result);
        result
    }

    fn read(
        path: &Path,
        load_id: u64,
        mode: LoadMode,
        mut publish: impl FnMut(LoadStage),
        mut should_continue: impl FnMut() -> ControlFlow<()>,
    ) -> Result<Self, FailureReason> {
        let mut last_update = Instant::now();
        let mut file_bytes = None;
        let demo = Demo::open_with_progress(path, |read_bytes, total_bytes| {
            should_continue()?;
            if file_bytes.is_none() || last_update.elapsed() >= PROGRESS_INTERVAL {
                file_bytes = Some(total_bytes);
                publish(LoadStage::Decompressing {
                    read_bytes,
                    file_bytes,
                });
                last_update = Instant::now();
            }
            ControlFlow::Continue(())
        });
        if should_continue().is_break() {
            return Err(FailureReason::Analysis(AnalysisError::Canceled));
        }
        let demo = demo.map_err(FailureReason::Open)?;
        let file_bytes = file_bytes.or_else(|| soular_replay_file::decoded_size(path).ok());
        publish(LoadStage::Scanning {
            read_bytes: 0,
            file_bytes,
            match_id: None,
        });
        let artwork = map_artwork(demo.info());
        diagnostics::scan_started(load_id, demo.info().game_version, file_bytes, artwork);
        let scan = Instant::now();
        last_update = scan;
        let mut match_id = None;
        let capture = matches!(mode, LoadMode::RecordHistory).then(|| demo.info().clone());
        let mut plan = replay_plan(artwork);
        if capture.is_some() {
            plan = recording_plan(plan);
        }
        let replay = plan
            .analyze_demo(demo, |status| {
                should_continue()?;
                if status.match_id != match_id || last_update.elapsed() >= PROGRESS_INTERVAL {
                    match_id = status.match_id;
                    publish(LoadStage::Scanning {
                        read_bytes: status.input_offset_bytes,
                        file_bytes,
                        match_id,
                    });
                    last_update = Instant::now();
                }
                ControlFlow::Continue(())
            })
            .map_err(FailureReason::Analysis)?;
        if should_continue().is_break() {
            return Err(FailureReason::Analysis(AnalysisError::Canceled));
        }
        diagnostics::scanned(load_id, scan);
        publish(LoadStage::Preparing {
            match_id: replay.match_id(),
        });
        let started = Instant::now();
        let (prepared, record) = PreparedReplay::prepare(replay, artwork, capture);
        if should_continue().is_break() {
            return Err(FailureReason::Analysis(AnalysisError::Canceled));
        }
        diagnostics::prepared(load_id, started);
        Ok(Self {
            #[cfg(test)]
            path: path.to_path_buf(),
            replay: Arc::new(prepared),
            record: record.map(Arc::new),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LoadStage {
    Decompressing {
        read_bytes: u64,
        file_bytes: Option<u64>,
    },
    Scanning {
        read_bytes: u64,
        file_bytes: Option<u64>,
        match_id: Option<MatchId>,
    },
    Preparing {
        match_id: Option<MatchId>,
    },
}

impl LoadStage {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Decompressing { .. } => "Decompressing replay",
            Self::Scanning { .. } => "Scanning match",
            Self::Preparing { .. } => "Preparing replay views",
        }
    }

    pub(super) const fn match_id(self) -> Option<MatchId> {
        match self {
            Self::Decompressing { .. } => None,
            Self::Scanning { match_id, .. } | Self::Preparing { match_id } => match_id,
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "rendering uses a bounded percentage of input bytes"
    )]
    pub(super) fn progress(self) -> Option<f32> {
        match self {
            Self::Decompressing {
                read_bytes,
                file_bytes: Some(file_bytes),
            }
            | Self::Scanning {
                read_bytes,
                file_bytes: Some(file_bytes),
                ..
            } if file_bytes != 0 => {
                Some(100.0 * read_bytes.min(file_bytes) as f32 / file_bytes as f32)
            }
            Self::Scanning { .. } => Some(0.),
            Self::Decompressing { .. } | Self::Preparing { .. } => None,
        }
    }
    fn initial(path: &Path) -> Self {
        if soular_replay_file::is_archive(path) {
            LoadStage::Decompressing {
                read_bytes: 0,
                file_bytes: None,
            }
        } else {
            LoadStage::Scanning {
                read_bytes: 0,
                file_bytes: None,
                match_id: None,
            }
        }
    }
}

pub(super) struct PendingLoad {
    pub(super) path: PathBuf,
    pub(super) stage: LoadStage,
    log: LoadLog,
    progress: Arc<LoadProgress>,
    _task: Task<()>,
}

impl PendingLoad {
    pub(super) fn start(source: ReplaySource, cx: &Context<ReplayView>) -> Self {
        Self::start_with(
            source,
            cx,
            |path, load_id, mode, publish, should_continue| {
                OpenedReplay::read(path, load_id, mode, publish, should_continue)
            },
        )
    }

    pub(super) fn start_with(
        source: impl Into<ReplaySource>,
        cx: &Context<ReplayView>,
        read: impl FnOnce(
            &Path,
            u64,
            LoadMode,
            &mut dyn FnMut(LoadStage),
            &mut dyn FnMut() -> ControlFlow<()>,
        ) -> Result<OpenedReplay, FailureReason>
        + Send
        + 'static,
    ) -> Self {
        let input = source.into();
        let path = input.path().to_owned();
        let log = LoadLog::start();
        let opening = ReplayOpening::begin(cx);
        let mode = if opening.should_record() {
            LoadMode::RecordHistory
        } else {
            LoadMode::ViewOnly
        };
        let stage = LoadStage::initial(&path);
        let progress = Arc::new(LoadProgress {
            stage: Mutex::new(stage),
            canceled: AtomicBool::new(false),
        });
        let (signal, updates) = async_channel::bounded(1);
        let worker_progress = Arc::clone(&progress);
        let worker = cx.background_spawn(async move {
            let mut report = |stage| {
                if let Ok(mut current) = worker_progress.stage.lock() {
                    *current = stage;
                }
                let _ = signal.try_send(());
            };
            let mut should_continue = || check_cancellation(&worker_progress.canceled);
            if should_continue().is_break() {
                return (Err(FailureReason::Analysis(AnalysisError::Canceled)), None);
            }
            match catch_unwind(AssertUnwindSafe(|| {
                input.read(mode, &worker_progress.canceled, |path| {
                    read(path, log.id, mode, &mut report, &mut should_continue)
                })
            })) {
                Ok(Ok((replay, file))) => (Ok(replay), file),
                Ok(Err(error)) => (Err(error), None),
                Err(payload) => (
                    Err(FailureReason::Panic(panic_message(payload.as_ref()))),
                    None,
                ),
            }
        });
        let visible_progress = Arc::clone(&progress);
        let task = cx.spawn(async move |view, cx| {
            while updates.recv().await.is_ok() {
                let stage = visible_progress.stage.lock().map(|stage| *stage).ok();
                if let Some(stage) = stage
                    && view
                        .update(cx, |view, cx| {
                            if let Some(pending) = view.pending.as_mut()
                                && Arc::ptr_eq(&pending.progress, &visible_progress)
                                && pending.stage != stage
                            {
                                pending.stage = stage;
                                cx.notify();
                            }
                        })
                        .is_err()
                {
                    return;
                }
            }
            let (result, file) = worker.await;
            let _ = view.update(cx, |view, cx| {
                if view
                    .pending
                    .as_ref()
                    .is_some_and(|load| Arc::ptr_eq(&load.progress, &visible_progress))
                {
                    view.finish_load(result, opening, file, cx);
                }
            });
        });
        Self {
            path,
            stage,
            log,
            progress,
            _task: task,
        }
    }

    pub(super) fn finish(&self, result: &Result<OpenedReplay, FailureReason>) {
        self.log.finish(result);
    }

    pub(super) fn cancel(self) {
        self.log.cancel("user");
    }

    pub(super) fn supersede(&self) {
        self.log.cancel("replaced");
    }
}

impl Drop for PendingLoad {
    fn drop(&mut self) {
        self.progress.canceled.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug)]
pub(super) enum FailureReason {
    Open(DemoError),
    Analysis(AnalysisError),
    Panic(String),
}

impl std::fmt::Display for FailureReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open(error) => error.fmt(formatter),
            Self::Analysis(error) => error.fmt(formatter),
            Self::Panic(message) => write!(formatter, "the replay reader panicked: {message}"),
        }
    }
}
impl std::error::Error for FailureReason {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Open(error) => error.source(),
            Self::Analysis(error) => error.source(),
            Self::Panic(_) => None,
        }
    }
}

struct LoadProgress {
    stage: Mutex<LoadStage>,
    canceled: AtomicBool,
}

pub(crate) fn import_record(path: &Path, canceled: &AtomicBool) -> Option<MatchRecord> {
    let should_continue = || check_cancellation(canceled);
    should_continue().continue_value()?;
    let demo = Demo::open_with_progress(path, |_, _| should_continue()).ok()?;
    let info = demo.info().clone();
    info.playback.as_ref()?;
    let plan = recording_plan(statistics_plan(map_artwork(&info)))
        .with_hero_states()
        .with_spatial(SpatialDetail::Core);
    let replay = plan.analyze_demo(demo, |_| should_continue()).ok()?;
    should_continue().continue_value()?;
    replay.match_id()?;
    let record = PreparedMatch::new(&mut replay.into_parts(), Some(info)).record;
    should_continue().continue_value()?;
    record
}

pub(super) fn replay_plan(artwork: Option<&'static ReplayMapArtwork>) -> ReplayPlan {
    let plan = statistics_plan(artwork)
        .with_ability_cooldowns()
        .with_inventories();
    if artwork.is_some() {
        plan.with_spatial(SpatialDetail::WithTroopers)
    } else {
        plan.with_spatial(SpatialDetail::Core)
    }
}

pub(super) fn map_artwork(info: &DemoInfo) -> Option<&'static ReplayMapArtwork> {
    info.map_name
        .as_deref()
        .and_then(|name| crate::artwork::replay_map_artwork(info.game_version, name))
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn check_cancellation(canceled: &AtomicBool) -> ControlFlow<()> {
    if canceled.load(Ordering::Relaxed) {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

fn recording_plan(plan: ReplayPlan) -> ReplayPlan {
    plan.with_player_identities().with_match_start_time()
}

fn statistics_plan(artwork: Option<&'static ReplayMapArtwork>) -> ReplayPlan {
    ReplayPlan::new([
        Metric::TeamNetWorth,
        Metric::PlayerNetWorth,
        Metric::Roster,
        PlayerMetric::Kills.into(),
        PlayerMetric::Deaths.into(),
        PlayerMetric::Assists.into(),
        PlayerMetric::GoldenStatueBuffs.into(),
        PlayerMetric::LightMeleeHits.into(),
        PlayerMetric::HeavyMeleeHits.into(),
        PlayerMetric::MeleeParries.into(),
        PlayerMetric::TimesParried.into(),
        PlayerMetric::IncomingMeleeAttacks.into(),
    ])
    .with_match_clock()
    .with_player_counters()
    .with_transcript()
    .with_world_objectives(
        artwork
            .into_iter()
            .flat_map(|map| map.bridge_buff_positions_units.iter().copied())
            .map(authored_position),
    )
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".to_owned())
}
