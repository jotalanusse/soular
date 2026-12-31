use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyWindowHandle, AppContext as _, DevicePixels, Entity, HeadlessAppContext, PlatformAtlas,
    PlatformHeadlessRenderer, Scene, Size,
};
use gpui_kit::{px, size};
use gpui_wgpu::{CosmicTextSystem, WgpuHeadlessRenderer};
use image::RgbaImage;
use soular_analysis::GameTick;

use super::super::dashboard::Dashboard;
use super::super::load::OpenedReplay;
use super::super::model::PreparedReplay;
use super::super::transcript::EventType;
use super::{CLIP_FRAME_COUNT, PLAYBACK_SAMPLE_HZ, SAMPLES, STARTS, WARMUP, elapsed};

type BenchResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Trial {
    app: HeadlessAppContext,
    window: AnyWindowHandle,
    dashboard: Entity<Dashboard>,
    gpu: OffscreenGpu,
    hz: f64,
    is_batch: bool,
    output: PathBuf,
    frames_csv: BufWriter<File>,
    clips_csv: BufWriter<File>,
    prepared_scenes_csv: Option<BufWriter<File>>,
    draw_totals: [usize; 7],
}

impl Trial {
    fn open(opened: OpenedReplay, output: &Path, hz: f64) -> BenchResult<Self> {
        let is_full_workspace = std::env::var_os("SOULAR_BENCH_WORKSPACE").is_some();
        let window_size = if is_full_workspace {
            size(px(1920.), px(1440.))
        } else {
            size(px(1100.), px(1306.))
        };
        let gpu = OffscreenGpu::new(window_size.to_device_pixels(1.))?;
        let window_gpu = gpu.clone();
        let mut app = HeadlessAppContext::with_platform(
            Arc::new(CosmicTextSystem::new("IBM Plex Sans")),
            Arc::new(crate::artwork::AppAssets),
            move || {
                Ok(Some(
                    Box::new(window_gpu.clone()) as Box<dyn PlatformHeadlessRenderer>
                ))
            },
        );
        app.update(|cx| {
            crate::app::init(cx);
            crate::app::bind_keys(cx);
            if is_full_workspace {
                cx.set_global(crate::app::SidebarPreference::default());
            }
            crate::theme::install(cx)
        })?;
        let mut dashboard = None;
        let window = app.open_window(window_size, |window, cx| {
            window.set_scale_factor(1.);
            if is_full_workspace {
                let (shell, view) = super::workspace::open(opened, window, cx);
                dashboard = Some(view);
                cx.new(|cx| gpui_kit::base::Root::new(shell, window, cx))
            } else {
                let view = cx.new(|cx| Dashboard::new(opened.replay, window, cx));
                dashboard = Some(view.clone());
                cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
            }
        })?;
        app.run_until_parked();
        let csv = |name: &str, header: &str| -> BenchResult<_> {
            let mut writer = BufWriter::new(File::create(output.join(name))?);
            writeln!(writer, "{header}")?;
            Ok(writer)
        };
        Ok(Self {
            app,
            window: window.into(),
            dashboard: dashboard.ok_or("dashboard unavailable")?,
            gpu,
            hz,
            is_batch: std::env::var_os("SOULAR_BENCH_BATCH").is_some(),
            output: output.to_path_buf(),
            frames_csv: csv(
                "frames.csv",
                "block,clip,frame,scene_us,backend_us,quads,paths,sprites,tick,map_draws,playback_draws,hero_card_draws,trend_draws,difference_draws,score_draws,event_draws",
            )?,
            clips_csv: csv("clips.csv", "block,clip,frames,elapsed_us")?,
            prepared_scenes_csv: std::env::var_os("SOULAR_BENCH_BACKEND_ONLY")
                .map(|_| csv("prepared-scenes.csv", "block,clip,frames,elapsed_us"))
                .transpose()?,
            draw_totals: [0; 7],
        })
    }

    fn clip(&mut self, block: usize, start: u32) -> BenchResult {
        let mut batch_start = Instant::now();
        let mut checkpoints = Vec::new();
        for frame in 0..CLIP_FRAME_COUNT {
            let before = self.panel_draws();
            if frame == WARMUP {
                if self.is_batch {
                    drop(self.app.capture_screenshot(self.window)?);
                }
                batch_start = Instant::now();
            }
            let begin = Instant::now();
            let dashboard = &self.dashboard;
            let elapsed = elapsed(frame, self.hz);
            let (quads, paths, sprites, tick) =
                self.app.update_window(self.window, |_, window, cx| {
                    dashboard.update(cx, |view, cx| {
                        view.trial_frame(GameTick(start), elapsed, cx);
                    });
                    window.draw(cx).clear(cx);
                    let scene = window.rendered_scene();
                    (
                        scene.quads.len(),
                        scene.paths.len(),
                        scene.polychrome_sprites.len(),
                        dashboard.read(cx).trial_tick().0,
                    )
                })?;
            let scene = begin.elapsed();
            let image = if self.is_batch {
                let gpu = &self.gpu;
                self.app.update_window(self.window, |_, window, _| {
                    gpu.submit(window.rendered_scene())
                })??;
                None
            } else {
                Some(self.app.capture_screenshot(self.window)?)
            };
            let backend = begin.elapsed().saturating_sub(scene);
            if frame < WARMUP {
                self.app.run_until_parked();
                continue;
            }
            let after = self.panel_draws();
            let draws: [usize; 7] = std::array::from_fn(|panel| after[panel] - before[panel]);
            for (total, panel_draws) in self.draw_totals.iter_mut().zip(draws) {
                *total += panel_draws;
            }
            let [map, playback, lineup, trend, difference, score, events] = draws;
            writeln!(
                self.frames_csv,
                "{block},{start},{frame},{},{},{quads},{paths},{sprites},{tick},{map},{playback},{lineup},{trend},{difference},{score},{events}",
                scene.as_micros(),
                backend.as_micros()
            )?;
            if (frame == WARMUP || frame + 1 == CLIP_FRAME_COUNT)
                && let Some(image) = image
            {
                checkpoints.push((frame, image));
            }
        }
        if self.is_batch {
            checkpoints.push((
                CLIP_FRAME_COUNT - 1,
                self.app.capture_screenshot(self.window)?,
            ));
        }
        writeln!(
            self.clips_csv,
            "{block},{start},{},{}",
            CLIP_FRAME_COUNT - WARMUP,
            batch_start.elapsed().as_micros()
        )?;
        for (frame, image) in checkpoints {
            assert_eq!(image.width(), u32::try_from(self.gpu.size.width.0)?);
            assert_eq!(image.height(), u32::try_from(self.gpu.size.height.0)?);
            image.save(self.output.join(format!("{block}-{start}-{frame}.png")))?;
        }
        self.frames_csv.flush()?;
        self.clips_csv.flush()?;
        if let Some(writer) = &mut self.prepared_scenes_csv {
            let gpu = &self.gpu;
            let elapsed =
                self.app
                    .update_window(self.window, |_, window, _| -> BenchResult<_> {
                        let begin = Instant::now();
                        for _ in 1..SAMPLES {
                            gpu.submit(window.rendered_scene())?;
                        }
                        drop(window.render_to_image()?);
                        Ok(begin.elapsed())
                    })??;
            writeln!(writer, "{block},{start},{SAMPLES},{}", elapsed.as_micros())?;
            writer.flush()?;
        }
        Ok(())
    }

    fn panel_draws(&mut self) -> [usize; 7] {
        let dashboard = &self.dashboard;
        self.app.update(|cx| dashboard.read(cx).panel_draws(cx))
    }
}

#[derive(Clone)]
struct OffscreenGpu {
    renderer: Rc<RefCell<WgpuHeadlessRenderer>>,
    size: Size<DevicePixels>,
}

impl OffscreenGpu {
    fn new(size: Size<DevicePixels>) -> BenchResult<Self> {
        Ok(Self {
            renderer: Rc::new(RefCell::new(WgpuHeadlessRenderer::new()?)),
            size,
        })
    }

    fn submit(&self, scene: &Scene) -> gpui::Result<()> {
        self.renderer.borrow_mut().render_scene(scene, self.size)
    }
}

impl PlatformHeadlessRenderer for OffscreenGpu {
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.renderer.borrow().sprite_atlas()
    }

    fn render_scene(&mut self, scene: &Scene, _: Size<DevicePixels>) -> gpui::Result<()> {
        self.submit(scene)
    }

    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        _: Size<DevicePixels>,
    ) -> gpui::Result<RgbaImage> {
        self.renderer
            .borrow_mut()
            .render_scene_to_image(scene, self.size)
    }
}

#[expect(
    clippy::print_stderr,
    reason = "the frame benchmark reports its failures and measurements on the terminal"
)]
pub(super) fn run(opened: OpenedReplay, output: &Path) -> BenchResult {
    fs::create_dir_all(output)?;
    let hz = std::env::var("SOULAR_BENCH_HZ")
        .ok()
        .map(|hz| hz.parse::<f64>())
        .transpose()?
        .unwrap_or(PLAYBACK_SAMPLE_HZ);
    if !hz.is_finite() || hz <= 0. {
        return Err("sample rate must be positive and finite".into());
    }
    let starts = clip_starts(&opened.replay, hz)?;
    let mut trial = Trial::open(opened, output, hz)?;
    eprintln!(
        "Resident memory with the dashboard drawn: {}",
        resident_memory()
    );
    let mut reversed = starts;
    reversed.reverse();
    for (block, clips) in [starts, reversed].into_iter().enumerate() {
        for start in clips {
            trial.clip(block, start)?;
        }
    }
    trial.app.run_until_parked();
    eprintln!(
        "Measured panel builds [map, playback, hero cards, trend, difference, scoreboard, events] {:?}",
        trial.draw_totals
    );
    trial.app.update(|cx| {
        let cache = crate::artwork::CacheStats::read(cx);
        eprintln!(
            "Artwork {} bytes, {} prepared, {} pending, {} cache hits, {} resize requests, {:?} resize time, marker pixels {} bytes",
            cache.bytes,
            cache.images,
            cache.pending,
            cache.hits,
            cache.requests,
            cache.work,
            trial.dashboard.read(cx).marker_bytes()
        );
    });
    eprintln!("Resident memory after the clips: {}", resident_memory());
    Ok(())
}

fn resident_memory() -> String {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .filter(|line| line.starts_with("VmRSS") || line.starts_with("VmHWM"))
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(", ")
}

#[expect(
    clippy::print_stderr,
    reason = "the frame benchmark reports its failures and measurements on the terminal"
)]
fn clip_starts(replay: &PreparedReplay, hz: f64) -> BenchResult<[u32; 3]> {
    if std::env::var_os("SOULAR_BENCH_EVENT_CLIPS").is_none() {
        return Ok(STARTS);
    }
    let center = replay
        .time
        .elapsed_position(GameTick(0).into(), elapsed(WARMUP + SAMPLES / 2, hz))
        .tick
        .0;
    let nearest_action = |target, kind| {
        replay
            .transcript
            .iter()
            .copied()
            .filter(|event| EventType::from(*event) == kind)
            .map(super::super::model::events::TranscriptEvent::tick)
            .min_by_key(|tick| tick.0.abs_diff(target))
    };
    let mut starts = STARTS;
    let [kill, structure, pickup] = starts;
    let events = [
        nearest_action(kill, EventType::Kill),
        replay
            .events
            .iter()
            .filter(|event| event.owner.is_some())
            .map(|event| event.tick)
            .min_by_key(|tick| tick.0.abs_diff(structure)),
        nearest_action(pickup, EventType::SoulBag),
    ];
    for (start, event) in starts.iter_mut().zip(events) {
        let tick = event.ok_or("the replay lacks a requested event type")?;
        *start = tick.0.saturating_sub(center).max(replay.time.start.0);
        eprintln!("Event-centered clip starts at {start}, event at {}", tick.0);
    }
    Ok(starts)
}
