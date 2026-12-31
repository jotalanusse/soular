use std::cell::RefCell;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::profiler::{FrameEvent, FrameTimingCollector};
use gpui_kit::{App, AppContext as _, Entity, Window, WindowBounds, WindowOptions, px, size};
use soular_analysis::GameTick;

use super::{Dashboard, OpenedReplay, STARTS};
use crate::app::{SidebarPreference, Workspace};

const WIDTHS: [f32; 2] = [1920., 2080.];
const HEIGHT: f32 = 1190.;
const WARMUP: usize = 15;
const SAMPLES: usize = 385;

struct Sample {
    viewport: gpui::Size<gpui::Pixels>,
    tick: GameTick,
    interval: Duration,
    draw: Duration,
    present: Duration,
    builds: [usize; 7],
}

struct Trial {
    dashboard: Entity<Dashboard>,
    samples: Rc<RefCell<Vec<Sample>>>,
    profiler: FrameTimingCollector,
    previous: Instant,
    builds: [usize; 7],
}

impl Trial {
    fn start(self, window: &mut Window, cx: &mut App) {
        self.dashboard.update(cx, |view, cx| {
            view.pin_tick(GameTick(STARTS[1]), cx);
            view.toggle_playback(cx);
        });
        self.next(window, 0);
    }

    fn next(mut self, window: &mut Window, frame: usize) {
        window.on_next_frame(move |window, cx| {
            let now = Instant::now();
            let dashboard = self.dashboard.read(cx);
            let builds = dashboard.panel_draws(cx);
            let mut sample = Sample {
                viewport: window.viewport_size(),
                tick: dashboard.trial_tick(),
                interval: now.duration_since(self.previous),
                draw: Duration::ZERO,
                present: Duration::ZERO,
                builds: std::array::from_fn(|i| builds[i] - self.builds[i]),
            };
            self.previous = now;
            self.builds = builds;
            for event in self.profiler.collect_unseen() {
                match event {
                    FrameEvent::Draw(timing) => sample.draw += timing.draw_duration(),
                    FrameEvent::Present(timing) => sample.present += timing.present_duration(),
                }
            }
            if frame >= WARMUP {
                self.samples.borrow_mut().push(sample);
            }
            if frame + 1 < WARMUP + SAMPLES {
                self.next(window, frame + 1);
                return;
            }
            self.dashboard.update(cx, Dashboard::toggle_playback);
            let next = self.samples.borrow().len() / SAMPLES;
            if let Some(&width) = WIDTHS.get(next) {
                window.resize(size(px(width), px(HEIGHT)));
                window.on_next_frame(move |window, cx| self.start(window, cx));
            } else {
                cx.quit();
            }
        });
    }
}

pub(super) fn open(
    opened: OpenedReplay,
    window: &mut Window,
    cx: &mut App,
) -> (Entity<Workspace>, Entity<Dashboard>) {
    let workspace = cx.new(|cx| Workspace::new(window, cx));
    let page = workspace.read(cx).replay.clone();
    let dashboard = page.update(cx, |page, cx| {
        let view = cx.new(|cx| {
            let mut dashboard = Dashboard::new(opened.replay.clone(), window, cx);
            dashboard.sampler.clone_from(&page.sampler);
            dashboard
        });
        page.opened = Some(opened);
        page.dashboard = Some(view.clone());
        view
    });
    (workspace, dashboard)
}

pub(super) fn run(opened: OpenedReplay, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut output = BufWriter::new(File::create(path)?);
    let samples = Rc::new(RefCell::new(Vec::with_capacity(WIDTHS.len() * SAMPLES)));
    let result = Rc::clone(&samples);
    crate::app::application().run(move |app| {
        crate::app::init(app);
        crate::app::bind_keys(app);
        app.set_global(SidebarPreference::default());
        if crate::theme::install(app).is_err() {
            tracing::error!(
                event = "benchmark.theme_failed",
                "could not apply the benchmark theme"
            );
            app.quit();
            return;
        }
        gpui::profiler::set_trace_enabled(true);
        let options = WindowOptions {
            focus: false,
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(WIDTHS[0]), px(HEIGHT)),
                app,
            )),
            ..Default::default()
        };
        if gpui_kit::open_window(options, app, move |window, cx| {
            assert!(!window.is_a11y_enabled());
            let (workspace, dashboard) = open(opened, window, cx);
            let trial = Trial {
                dashboard,
                samples,
                profiler: FrameTimingCollector::new(),
                previous: Instant::now(),
                builds: [0; 7],
            };
            window.on_next_frame(move |window, cx| trial.start(window, cx));
            workspace
        })
        .is_err()
        {
            tracing::error!(
                event = "benchmark.window_failed",
                "could not open the benchmark window"
            );
            app.quit();
        }
    });
    let samples = result.borrow();
    if samples.len() != WIDTHS.len() * SAMPLES {
        return Err("incomplete workspace benchmark".into());
    }
    writeln!(
        output,
        "width,height,tick,interval_us,draw_us,present_us,map_draws,playback_draws,hero_card_draws,trend_draws,difference_draws,score_draws,event_draws"
    )?;
    for trial in samples.as_chunks::<SAMPLES>().0 {
        if trial[0].tick >= trial[SAMPLES - 1].tick {
            return Err("workspace playback did not advance".into());
        }
        for sample in trial {
            let [map, playback, cards, trend, difference, score, events] = sample.builds;
            writeln!(
                output,
                "{},{},{},{},{},{},{map},{playback},{cards},{trend},{difference},{score},{events}",
                f32::from(sample.viewport.width),
                f32::from(sample.viewport.height),
                sample.tick.0,
                sample.interval.as_micros(),
                sample.draw.as_micros(),
                sample.present.as_micros()
            )?;
        }
    }
    output.flush()?;
    Ok(())
}
