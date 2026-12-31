mod offscreen;
mod workspace;

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window,
    WindowBounds, WindowOptions, div, px, size,
};
use soular_analysis::GameTick;

use super::dashboard::Dashboard;
use super::load::OpenedReplay;
use super::map::{MapLayer, MapLayers};

const STARTS: [u32; 3] = [19_200, 50_700, 66_700];
const MODES: [Workload; 6] = [
    Workload::Overview,
    Workload::Map,
    Workload::Empty,
    Workload::Empty,
    Workload::Map,
    Workload::Overview,
];
const WARMUP: usize = 32;
const SAMPLES: usize = 240;
const PLAYBACK_SAMPLE_HZ: f64 = 120.;
const CLIP_FRAME_COUNT: usize = WARMUP + SAMPLES;

#[derive(Clone, Copy, Debug)]
enum Workload {
    Overview,
    Map,
    Empty,
}

thread_local! {
    /// Whether a changed tick redraws the lineup, scoreboard and transcript panels as well.
    static IS_EVERY_PANEL_PER_TICK: Cell<bool> = const { Cell::new(false) };
    static SCENE_TIME: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

struct NativeTrial {
    dashboard: Entity<Dashboard>,
    workload: Workload,
}

impl Render for NativeTrial {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let start = Instant::now();
        let end_of_scene = gpui_kit::canvas(
            |_, _, _| (),
            move |_, (), _, _| SCENE_TIME.set(start.elapsed()),
        )
        .absolute()
        .inset_0()
        .size_full();
        let content = match self.workload {
            Workload::Overview => div().size_full().child(self.dashboard.clone()),
            Workload::Map => div().w(px(546.)).children(
                self.dashboard
                    .update(cx, |view, cx| view.map_panel(px(520.), cx)),
            ),
            Workload::Empty => div().size_full(),
        };
        content.child(end_of_scene)
    }
}

struct FrameSample {
    workload: Workload,
    clip: u32,
    frame: usize,
    interval: Duration,
    scene: Duration,
}

type Samples = Rc<RefCell<Vec<FrameSample>>>;

pub(super) fn is_every_panel_per_tick() -> bool {
    IS_EVERY_PANEL_PER_TICK.get()
}

pub(super) fn map_layers() -> MapLayers {
    use gpui_kit::component::select::SelectItem as _;
    if std::env::var_os("SOULAR_BENCH_ALL_MAP_LAYERS").is_some() {
        return MapLayers::from_selected(&MapLayer::ALL);
    }
    let defaults = MapLayers::default();
    let Ok(name) = std::env::var("SOULAR_BENCH_HIDE_MAP_LAYER") else {
        return defaults;
    };
    let hidden = MapLayer::ALL
        .into_iter()
        .find(|layer| layer.title().eq_ignore_ascii_case(&name) && defaults.visible(*layer))
        .unwrap_or_else(|| panic!("Expected a visible map layer, got {name:?}"));
    let visible = MapLayer::ALL
        .into_iter()
        .filter(|&layer| layer != hidden && defaults.visible(layer))
        .collect::<Vec<_>>();
    MapLayers::from_selected(&visible)
}

pub(crate) fn run_from_arguments() -> Option<Result<(), Box<dyn std::error::Error>>> {
    let mut arguments = std::env::args_os().skip(1);
    let replay = arguments.next()?;
    Some(
        arguments
            .next()
            .ok_or_else(|| "missing output path".into())
            .and_then(|output| run(Path::new(&replay), Path::new(&output))),
    )
}

#[expect(
    clippy::print_stderr,
    reason = "the frame benchmark reports its failures and measurements on the terminal"
)]
fn run(replay: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    IS_EVERY_PANEL_PER_TICK.set(std::env::var_os("SOULAR_BENCH_ALL_PANELS_PER_TICK").is_some());
    let opened = OpenedReplay::open(replay)?;
    if std::env::var_os("SOULAR_BENCH_OFFSCREEN").is_some() {
        return offscreen::run(opened, output);
    }
    if std::env::var_os("SOULAR_BENCH_WORKSPACE").is_some() {
        return workspace::run(opened, output);
    }
    let replay = opened.replay;
    let mut output = BufWriter::new(File::create(output)?);
    let samples = Samples::default();
    let result = Rc::clone(&samples);
    crate::app::application().run(move |app| {
        crate::app::init(app);
        if let Err(error) = crate::theme::install(app) {
            eprintln!("Could not apply the Soular theme: {error}");
        }
        let options = WindowOptions {
            focus: false,
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(1100.), px(1360.)),
                app,
            )),
            ..Default::default()
        };
        if let Err(error) = gpui_kit::open_window(options, app, move |window, app| {
            assert!(!window.is_a11y_enabled());
            let dashboard = app.new(|cx| Dashboard::new(replay, window, cx));
            let trial = app.new(|_| NativeTrial {
                dashboard,
                workload: Workload::Overview,
            });
            next_frame(window, trial.clone(), 0, None, samples);
            trial
        }) {
            eprintln!("Could not open benchmark window: {error}");
            app.quit();
        }
    });
    let samples = result.borrow();
    if samples.len() != SAMPLES * STARTS.len() * MODES.len() {
        return Err("incomplete benchmark".into());
    }
    writeln!(output, "workload,clip,frame,interval_us,scene_us")?;
    for sample in samples.iter() {
        writeln!(
            output,
            "{:?},{},{},{},{}",
            sample.workload,
            sample.clip,
            sample.frame,
            sample.interval.as_micros(),
            sample.scene.as_micros()
        )?;
    }
    output.flush()?;
    Ok(())
}

fn next_frame(
    window: &mut Window,
    trial: Entity<NativeTrial>,
    index: usize,
    previous: Option<Instant>,
    samples: Samples,
) {
    window.on_next_frame(move |window, cx| {
        let now = Instant::now();
        let sample = |index: usize| {
            (
                MODES[index / (CLIP_FRAME_COUNT * STARTS.len())],
                STARTS[index / CLIP_FRAME_COUNT % STARTS.len()],
                index % CLIP_FRAME_COUNT,
            )
        };
        if let Some(previous) = previous {
            let (workload, clip, frame) = sample(index - 1);
            if frame >= WARMUP {
                samples.borrow_mut().push(FrameSample {
                    workload,
                    clip,
                    frame,
                    interval: now - previous,
                    scene: SCENE_TIME.get(),
                });
            }
        }
        if index == MODES.len() * STARTS.len() * CLIP_FRAME_COUNT {
            cx.quit();
            return;
        }
        let (workload, start, frame) = sample(index);
        trial.update(cx, |trial, cx| {
            trial.workload = workload;
            trial.dashboard.update(cx, |view, cx| {
                view.trial_frame(GameTick(start), elapsed(frame, PLAYBACK_SAMPLE_HZ), cx);
            });
            cx.notify();
        });
        next_frame(window, trial, index + 1, Some(now), samples);
    });
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a frame index of a clip is far below 2^52"
)]
fn elapsed(frame: usize, hz: f64) -> Duration {
    Duration::from_secs_f64(frame as f64 / hz)
}
