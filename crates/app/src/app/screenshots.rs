use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, ExternalPaths, FileDropEvent,
    HeadlessAppContext, Modifiers, MouseExitEvent, Pixels, PlatformHeadlessRenderer, PlatformInput,
    Point, ScrollDelta, ScrollEvent, Size, TestAppContext, VisualTestContext, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_wgpu::{CosmicTextSystem, WgpuHeadlessRenderer};
use image::ImageFormat;
use soular_analysis::GameTick;
use soular_corpus::Corpus;
use soular_test_support::{SCREENSHOT_DIRECTORY_VARIABLE, TemporaryDirectory, TestResult};

use super::{SidebarPreference, Workspace};
use crate::artwork::AppAssets;
use crate::diagnostics::SystemInfo;
use crate::replay::TestLoad;
use crate::theme::size::{DEFAULT_WINDOW, MIN_WINDOW};

const NARROW_WINDOW_SIZE: Size<Pixels> = size(MIN_WINDOW.width, DEFAULT_WINDOW.height);
const LARGE_WINDOW_SIZE: Size<Pixels> = size(px(2560.), px(1440.));
const FULL_OVERVIEW_SIZE: Size<Pixels> = size(LARGE_WINDOW_SIZE.width, px(1800.));
const FIRST_TICK: GameTick = GameTick(0);
const MID_MATCH_TICK: GameTick = GameTick(126_868);
const DEAD_HERO_TICK: GameTick = GameTick(40_777);
const CRITICAL_HERO_TICK: GameTick = GameTick(186_009);
const SETTLE_ROUNDS: usize = 4;
const TOOLTIP_WAIT: Duration = Duration::from_millis(600);
const FALLBACK_FONT_FAMILY: &str = "IBM Plex Sans";

const CAPTURES: [Capture; 59] = [
    Capture::new(
        View::LibraryEmpty,
        "01-replays-library-empty",
        "Replays page with no replay open",
    ),
    Capture::new(
        View::LoadFailure,
        "02-replays-load-failure",
        "Replays page after a file that is not a replay failed to open",
    ),
    Capture::new(
        View::UnreadableDrop,
        "39-replays-unreadable-input",
        "Replays page after a directory was dropped, which cannot be read as a file",
    ),
    Capture::new(
        View::TwoFileDrop,
        "27-replays-two-file-drop",
        "Replays page after two files were dropped at once",
    ),
    Capture::new(
        View::Loading,
        "03-replays-loading",
        "Replays page while the replay starts loading",
    ),
    Capture::new(
        View::OverviewLastTick,
        "04-replay-overview-last-tick",
        "Overview at the victory tick, as the replay opens",
    ),
    Capture::new(
        View::OverviewFirstTick,
        "05-replay-overview-first-tick",
        "Overview at the first tick of the match",
    ),
    Capture::new(
        View::OverviewMidMatch,
        "06-replay-overview-mid-match",
        "Overview at a hero kill in a mid-match teamfight, sidebar expanded",
    ),
    Capture::new(
        View::OverviewMidMatch,
        "53-lineup-wide",
        "Both teams with the lineup at 2116 logical pixels",
    )
    .sized(size(px(2372.), px(1080.))),
    Capture::new(
        View::OverviewMidMatch,
        "54-lineup-compact",
        "Both teams with the lineup at 1649 logical pixels",
    )
    .sized(size(px(1905.), px(1080.))),
    Capture::new(
        View::RiftOpen,
        "52-rift-open",
        "Contestable Rift on the map, playback and both charts",
    )
    .sized(FULL_OVERVIEW_SIZE),
    Capture::new(
        View::RejuvenatorDrop,
        "51-rejuvenator-drop",
        "Green crystal on the playback timeline, both charts and the transcript at its drop tick",
    )
    .sized(FULL_OVERVIEW_SIZE),
    Capture::new(
        View::SelectedPlayer,
        "28-replay-overview-selected-player",
        "Overview at the mid-match kill with one player selected and the others muted",
    ),
    Capture::new(
        View::FocusedTeam,
        "29-replay-overview-focused-team",
        "Overview at the mid-match kill with the Sapphire team focused",
    ),
    Capture::new(
        View::DeadHeroCard,
        "30-replay-overview-dead-hero",
        "Overview at a tick where a hero card shows its respawn countdown",
    ),
    Capture::new(
        View::PausedMatch,
        "40-replay-overview-paused-match",
        "Overview at the first tick of the replay's first match pause",
    ),
    Capture::new(
        View::CriticalHeroCard,
        "41-replay-overview-critical-hero",
        "Overview at a tick where a hero card shows its critical-health image",
    ),
    Capture::new(
        View::TransportTooltip,
        "31-replay-transport-tooltip",
        "Pointer over the rewind button, its tooltip shown",
    ),
    Capture::new(
        View::SpeedMenuOpen,
        "32-replay-speed-menu-open",
        "Playback speed menu opened",
    ),
    Capture::new(
        View::OverviewMidMatch,
        "07-replay-overview-mid-match-scale-2",
        "Overview at the mid-match kill at scale factor 2",
    )
    .scaled(2.),
    Capture::new(
        View::MapMidMatch,
        "08-replay-map-mid-match",
        "Overview scrolled to the map and charts at the mid-match kill, default map layers",
    ),
    Capture::new(
        View::PawnDisagreement,
        "49-replay-health-chart-pawn-disagreement",
        "Current health chart at the first tick from the mid-match kill at which a hero's pawn \
         is hidden or reports another health than its controller",
    ),
    Capture::new(
        View::Scoreboard,
        "09-replay-scoreboard-mid-match",
        "Overview scrolled to the scoreboard and match events at the mid-match kill",
    ),
    Capture::new(
        View::EventFilterOpen,
        "36-replay-event-filter-open",
        "Event type filter of the match events opened",
    ),
    Capture::new(
        View::ChartHover,
        "10-replay-chart-hover-readout",
        "Pointer over the middle of the statistic chart",
    ),
    Capture::new(
        View::EventOverflow,
        "42-replay-chart-event-overflow",
        "Pointer over the chart marker that stands for the events a stack cannot show",
    ),
    Capture::new(
        View::StatisticPickerOpen,
        "11-replay-statistic-picker-open",
        "Statistic picker of the chart opened",
    ),
    Capture::new(
        View::DifferencePickerOpen,
        "33-replay-difference-picker-open",
        "Statistic picker of the team-difference chart opened",
    ),
    Capture::new(
        View::LayerPickerOpen,
        "12-replay-map-layer-picker-open",
        "Map layer picker opened with the default layers",
    ),
    Capture::new(
        View::MapAllLayers,
        "13-replay-map-all-layers",
        "Map and charts at the mid-match kill with every map layer shown",
    ),
    Capture::new(
        View::MapZoomed,
        "34-replay-map-zoomed",
        "Map at the mid-match kill zoomed in two steps",
    ),
    Capture::new(
        View::Comparison,
        "14-replay-lane-comparison",
        "Comparison page at the mid-match kill",
    ),
    Capture::new(
        View::Comparison,
        "56-replay-formations",
        "Lane comparison and both team formations at the same replay tick",
    )
    .sized(size(DEFAULT_WINDOW.width, px(1350.))),
    Capture::new(
        View::LaneMetricPickerOpen,
        "35-replay-lane-metric-picker-open",
        "Comparison page with its statistic picker opened",
    ),
    Capture::new(
        View::SidebarCollapsed,
        "15-replay-overview-sidebar-collapsed",
        "Overview at the mid-match kill with the sidebar collapsed",
    ),
    Capture::new(
        View::OverviewMidMatch,
        "16-replay-overview-narrow",
        "Overview at the mid-match kill in the narrowest window",
    )
    .sized(NARROW_WINDOW_SIZE),
    Capture::new(
        View::OverviewMidMatch,
        "50-replay-overview-minimum-window",
        "Overview at the mid-match kill in the smallest window the app allows",
    )
    .sized(MIN_WINDOW),
    Capture::new(
        View::Scoreboard,
        "17-replay-scoreboard-narrow",
        "Scoreboard and match events in the narrowest window",
    )
    .sized(NARROW_WINDOW_SIZE),
    Capture::new(
        View::OverviewMidMatch,
        "18-replay-overview-large",
        "Overview at the mid-match kill in a large window",
    )
    .sized(LARGE_WINDOW_SIZE),
    Capture::new(
        View::Scoreboard,
        "19-replay-scoreboard-large",
        "Scoreboard and match events in a large window",
    )
    .sized(LARGE_WINDOW_SIZE),
    Capture::new(
        View::HeroRoster,
        "21-heroes-roster",
        "Heroes page with the stats of the replay game version",
    ),
    Capture::new(
        View::HeroGameVersionPickerOpen,
        "22-heroes-build-picker-open",
        "Heroes page with the game version picker opened",
    ),
    Capture::new(
        View::HeroRoster,
        "37-heroes-roster-narrow",
        "Heroes page in the narrowest window",
    )
    .sized(NARROW_WINDOW_SIZE),
    Capture::new(
        View::AboutOverview,
        "23-about-overview",
        "About and changelog with sample system information",
    ),
    Capture::new(
        View::AboutOverview,
        "38-about-overview-narrow",
        "About and changelog at the minimum width",
    )
    .sized(NARROW_WINDOW_SIZE),
    Capture::new(
        View::Performance,
        "24-performance",
        "Performance page with sample measurements",
    ),
    Capture::new(
        View::Performance,
        "55-performance-narrow",
        "Performance page at the minimum window width",
    )
    .sized(NARROW_WINDOW_SIZE),
    Capture::new(
        View::AboutChangelog,
        "25-about-changelog",
        "About with the changelog scrolled to the end",
    ),
    Capture::new(
        View::ReportPreview,
        "26-about-debug-report-preview",
        "About page with the debug report preview dialog",
    ),
    Capture::new(
        View::PanicFailure,
        "44-replays-internal-error",
        "Replays page after the reader panicked on a replay",
    ),
    Capture::new(
        View::MapUnavailable,
        "45-replay-map-unavailable",
        "Overview of the regression replay read without its map artwork",
    ),
    Capture::new(
        View::Players,
        "57-players",
        "Players in a temporary library sorted by hero damage",
    ),
    Capture::new(
        View::Players,
        "58-players-narrow",
        "Players at the minimum window width",
    )
    .sized(NARROW_WINDOW_SIZE),
    Capture::new(
        View::Profile("profile-tab-overview"),
        "59-player-overview",
        "Heroes played",
    ),
    Capture::new(
        View::Profile("profile-tab-overview"),
        "60-player-overview-narrow",
        "Heroes played at the minimum window width",
    )
    .sized(NARROW_WINDOW_SIZE),
    Capture::new(
        View::Profile("profile-tab-shared"),
        "61-player-shared",
        "Shared matches",
    ),
    Capture::new(
        View::Profile("profile-tab-shared"),
        "62-player-shared-narrow",
        "Shared matches at the minimum window width",
    )
    .sized(NARROW_WINDOW_SIZE),
    Capture::new(
        View::Profile("profile-tab-baseline"),
        "63-player-baseline",
        "Personal baseline",
    ),
    Capture::new(
        View::Profile("profile-tab-baseline"),
        "64-player-baseline-narrow",
        "Personal baseline at the minimum window width",
    )
    .sized(NARROW_WINDOW_SIZE),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    LibraryEmpty,
    Players,
    Profile(&'static str),
    LoadFailure,
    Loading,
    OverviewLastTick,
    OverviewFirstTick,
    OverviewMidMatch,
    RejuvenatorDrop,
    RiftOpen,
    MapMidMatch,
    PawnDisagreement,
    Scoreboard,
    ChartHover,
    StatisticPickerOpen,
    LayerPickerOpen,
    MapAllLayers,
    Comparison,
    SidebarCollapsed,
    HeroRoster,
    HeroGameVersionPickerOpen,
    AboutOverview,
    Performance,
    AboutChangelog,
    ReportPreview,
    TwoFileDrop,
    SelectedPlayer,
    FocusedTeam,
    DeadHeroCard,
    TransportTooltip,
    SpeedMenuOpen,
    DifferencePickerOpen,
    MapZoomed,
    LaneMetricPickerOpen,
    EventFilterOpen,
    UnreadableDrop,
    PausedMatch,
    CriticalHeroCard,
    EventOverflow,
    PanicFailure,
    MapUnavailable,
}

impl View {
    const fn section(self) -> Option<Section> {
        match self {
            Self::MapMidMatch
            | Self::PawnDisagreement
            | Self::ChartHover
            | Self::StatisticPickerOpen
            | Self::LayerPickerOpen
            | Self::MapAllLayers
            | Self::DifferencePickerOpen
            | Self::MapZoomed
            | Self::EventOverflow => Some(Section::Map),
            Self::Scoreboard | Self::EventFilterOpen => Some(Section::Scoreboard),
            Self::LibraryEmpty
            | Self::Players
            | Self::Profile(_)
            | Self::LoadFailure
            | Self::Loading
            | Self::OverviewLastTick
            | Self::OverviewFirstTick
            | Self::OverviewMidMatch
            | Self::RiftOpen
            | Self::RejuvenatorDrop
            | Self::Comparison
            | Self::SidebarCollapsed
            | Self::HeroRoster
            | Self::HeroGameVersionPickerOpen
            | Self::AboutOverview
            | Self::Performance
            | Self::AboutChangelog
            | Self::ReportPreview
            | Self::TwoFileDrop
            | Self::SelectedPlayer
            | Self::FocusedTeam
            | Self::DeadHeroCard
            | Self::TransportTooltip
            | Self::SpeedMenuOpen
            | Self::LaneMetricPickerOpen
            | Self::UnreadableDrop
            | Self::PausedMatch
            | Self::CriticalHeroCard
            | Self::PanicFailure
            | Self::MapUnavailable => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Section {
    Map,
    Scoreboard,
}

impl Section {
    const fn card(self) -> &'static str {
        match self {
            Self::Map => "replay-map-card",
            Self::Scoreboard => "scoreboard-card",
        }
    }

    const fn heading(self) -> &'static str {
        match self {
            Self::Map => "replay-map-heading",
            Self::Scoreboard => "scoreboard-heading",
        }
    }
}

struct Capture {
    view: View,
    file_stem: &'static str,
    description: &'static str,
    window_size: Size<Pixels>,
    scale_factor: f32,
}

impl Capture {
    const fn new(view: View, file_stem: &'static str, description: &'static str) -> Self {
        Self {
            view,
            file_stem,
            description,
            window_size: DEFAULT_WINDOW,
            scale_factor: 1.,
        }
    }

    const fn sized(self, window_size: Size<Pixels>) -> Self {
        Self {
            window_size,
            ..self
        }
    }

    const fn scaled(self, scale_factor: f32) -> Self {
        Self {
            scale_factor,
            ..self
        }
    }

    fn index_line(&self) -> String {
        let window = self.window_size.to_device_pixels(1.);
        format!(
            "{}.png\t{}x{}\tscale {}\t{}",
            self.file_stem, window.width.0, window.height.0, self.scale_factor, self.description,
        )
    }
}

struct Session {
    cx: TestAppContext,
    visual: VisualTestContext,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    replay: PathBuf,
    broken_replay: PathBuf,
    headless: HeadlessAppContext,
}

impl Session {
    fn open(replay: PathBuf, broken_replay: PathBuf) -> TestResult<Self> {
        let text_system = Arc::new(CosmicTextSystem::new(FALLBACK_FONT_FAMILY));
        let headless = HeadlessAppContext::with_platform(text_system, Arc::new(AppAssets), || {
            let renderer: Box<dyn PlatformHeadlessRenderer> =
                Box::new(WgpuHeadlessRenderer::new()?);
            Ok(Some(renderer))
        });
        let cx = crate::test_support::headless_test_context(&headless);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Point::default(),
                DEFAULT_WINDOW,
            ))),
            window_min_size: Some(MIN_WINDOW),
            ..WindowOptions::default()
        };
        let (window, workspace) = cx.update(|app| {
            crate::test_support::init(app);
            app.set_reduce_motion(true);
            app.set_global(SidebarPreference::default());
            gpui_kit::open_window(options, app, |window, app| {
                app.new(|cx| Workspace::new(window, cx))
            })
        })?;
        cx.update(|app| {
            let about = workspace.read(app).about.clone();
            about.update(app, |about, _| about.show_system(SystemInfo::sample()));
        });
        cx.simulate_window_scale_factor_change(window, 1.);
        let visual = VisualTestContext::from_window(window, &cx);
        let mut session = Self {
            cx,
            visual,
            window,
            workspace,
            replay,
            broken_replay,
            headless,
        };
        session.settle()?;
        Ok(session)
    }

    fn prepare(&mut self, view: View) -> TestResult {
        if let Some(section) = view.section() {
            let viewport = self.bounds("replay-content")?;
            let card = self.bounds(section.card())?;
            self.scroll(
                point(viewport.left(), viewport.center().y),
                viewport.top() - card.top(),
            )?;
        }
        self.show_sample_performance(view);
        match view {
            View::LibraryEmpty | View::OverviewLastTick | View::MapMidMatch | View::Scoreboard => {}
            View::LoadFailure => self.drop_file(&self.broken_replay.clone())?,
            View::Loading => self.drop_file(&self.replay.clone())?,
            View::OverviewFirstTick => self.pin(FIRST_TICK)?,
            View::RiftOpen => self.pin(GameTick(49_034))?,
            View::RejuvenatorDrop => self.pin(GameTick(109_256))?,
            View::OverviewMidMatch => self.pin(MID_MATCH_TICK)?,
            View::ChartHover => self.hover("trend-chart")?,
            View::StatisticPickerOpen => self.click("trend-picker")?,
            View::LayerPickerOpen => self.open_layer_picker()?,
            View::MapAllLayers => self.toggle_layer("Presence")?,
            View::Comparison => self.click("replay-tab-Comparison")?,
            View::SidebarCollapsed => self.click("sidebar-toggle")?,
            View::HeroRoster => self.click("sidebar-Heroes")?,
            View::Players => self.show_player_table()?,
            View::Profile(tab) => {
                if self.visual.debug_bounds("player-summary").is_none() {
                    self.show_player_table()?;
                    self.click("library-player-0")?;
                    crate::storage::tests::flush(&mut self.cx)?;
                    self.settle()?;
                }
                self.click(tab)?;
            }
            View::HeroGameVersionPickerOpen => self.click("hero-game-version")?,
            View::AboutOverview => self.click("about")?,
            View::Performance => self.click("sidebar-Performance")?,
            View::AboutChangelog => {
                let area = self.bounds("changelog-page")?;
                self.scroll(area.center(), -LARGE_WINDOW_SIZE.height)?;
            }
            View::ReportPreview => self.click("create-report")?,
            View::TwoFileDrop => {
                let paths = [self.replay.clone(), self.broken_replay.clone()];
                self.drop_files(&paths)?;
            }
            View::SelectedPlayer => self.click("lineup-player-1")?,
            View::FocusedTeam => self.click("lineup-team-1")?,
            View::DeadHeroCard => self.pin(DEAD_HERO_TICK)?,
            View::TransportTooltip => self.show_tooltip("replay-rewind")?,
            View::SpeedMenuOpen => self.click("replay-speed")?,
            View::DifferencePickerOpen => self.click("difference-picker")?,
            View::MapZoomed => {
                self.click("map-zoom-in")?;
                self.click("map-zoom-in")?;
            }
            View::LaneMetricPickerOpen => {
                self.click("replay-tab-Comparison")?;
                self.settle()?;
                self.click("lane-comparison-metric")?;
            }
            View::EventFilterOpen => self.click("transcript-filter-trigger")?,
            View::UnreadableDrop => {
                let directory = self.broken_replay.with_file_name("");
                self.drop_file(&directory)?;
            }
            View::PausedMatch => self.pin_found(
                crate::replay::ReplayView::first_paused_tick,
                "the regression replay has no match pause",
            )?,
            View::CriticalHeroCard => self.pin(CRITICAL_HERO_TICK)?,
            View::PawnDisagreement => {
                self.select_statistic("Current health")?;
                self.pin_found(
                    |view| view.first_pawn_disagreement(MID_MATCH_TICK),
                    "every pawn agrees with its controller after the mid-match kill",
                )?;
            }
            View::EventOverflow => self.show_tooltip("trend-overflow")?,
            View::PanicFailure => {
                self.click("sidebar-Replays")?;
                if self.bounds("replay-drop-zone").is_err() {
                    self.click("sidebar-Replays")?;
                }
                self.drop_file(&self.replay.clone())?;
                self.load(self.broken_replay.clone(), TestLoad::Panic)?;
            }
            View::MapUnavailable => self.load(self.replay.clone(), TestLoad::WithoutArtwork)?,
        }
        if view != View::Loading {
            self.settle()?;
        }
        Ok(())
    }

    fn restore(&mut self, view: View) -> TestResult {
        match view {
            View::LibraryEmpty
            | View::Players
            | View::Profile(_)
            | View::LoadFailure
            | View::Loading
            | View::OverviewLastTick
            | View::OverviewFirstTick
            | View::OverviewMidMatch
            | View::MapMidMatch
            | View::Scoreboard
            | View::HeroRoster
            | View::AboutOverview
            | View::ReportPreview
            | View::TwoFileDrop
            | View::UnreadableDrop
            | View::PanicFailure
            | View::MapUnavailable => {}
            View::Performance => self.click("about")?,
            View::ChartHover | View::TransportTooltip | View::EventOverflow => {
                self.leave_window()?;
            }
            View::DeadHeroCard
            | View::PausedMatch
            | View::CriticalHeroCard
            | View::RiftOpen
            | View::RejuvenatorDrop => {
                self.pin(MID_MATCH_TICK)?;
            }
            View::PawnDisagreement => {
                self.select_statistic("Soul net worth")?;
                self.pin(MID_MATCH_TICK)?;
            }
            View::StatisticPickerOpen
            | View::LayerPickerOpen
            | View::HeroGameVersionPickerOpen
            | View::SpeedMenuOpen
            | View::DifferencePickerOpen
            | View::EventFilterOpen => {
                self.close_popover()?;
            }
            View::SelectedPlayer => self.click("lineup-player-1")?,
            View::FocusedTeam => self.click("lineup-team-1")?,
            View::MapZoomed => {
                self.click("map-zoom-out")?;
                self.click("map-zoom-out")?;
            }
            View::LaneMetricPickerOpen => {
                self.close_popover()?;
                self.click("replay-tab-Overview")?;
            }
            View::MapAllLayers => self.toggle_layer("Presence")?,
            View::Comparison => self.click("replay-tab-Overview")?,
            View::SidebarCollapsed => {
                self.cx
                    .update(|app| app.set_global(SidebarPreference::default()));
                self.cx.refresh()?;
            }
            View::AboutChangelog => {
                let area = self.bounds("changelog-page")?;
                self.scroll(area.center(), LARGE_WINDOW_SIZE.height)?;
            }
        }
        if let Some(section) = view.section() {
            let heading = self.bounds(section.heading())?;
            self.scroll(heading.center(), LARGE_WINDOW_SIZE.height * 4.)?;
        }
        self.settle()
    }

    fn environment(&mut self) -> TestResult<String> {
        let git = |arguments: &[&str]| -> TestResult<String> {
            let output = std::process::Command::new("git").args(arguments).output()?;
            Ok(String::from_utf8(output.stdout)?.trim().to_owned())
        };
        let commit = git(&["rev-parse", "HEAD"])?;
        let changes = if git(&["status", "--porcelain"])?.is_empty() {
            ""
        } else {
            " with uncommitted changes"
        };
        let instance = gpui_wgpu::WgpuContext::instance(None);
        let adapters =
            gpui::block_on(instance.enumerate_adapters(gpui_wgpu::wgpu::Backends::all()))
                .iter()
                .map(|adapter| {
                    let info = adapter.get_info();
                    format!(
                        "{} ({:?}, {:?}, driver {} {})",
                        info.name, info.device_type, info.backend, info.driver, info.driver_info
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
        let fonts = self.cx.update_window(self.window, |_, _, app| {
            let names = app.text_system().all_font_names();
            let family = gpui_kit::component::ActiveTheme::theme(app)
                .font_family
                .to_string();
            [family.as_str(), FALLBACK_FONT_FAMILY]
                .map(|name| {
                    let state = if names.iter().any(|known| known == name) {
                        "registered"
                    } else {
                        "missing"
                    };
                    format!("{name} ({state})")
                })
                .join(", ")
        })?;
        Ok(format!(
            "Commit {commit}{changes}. Adapters, of which the renderer takes the first usable \
             one in the order discrete, integrated, other, virtual, CPU: {adapters}. \
             Fonts: {fonts}."
        ))
    }

    fn frame(&mut self, window_size: Size<Pixels>, scale_factor: f32) -> TestResult {
        self.cx.simulate_window_resize(self.window, window_size);
        self.cx
            .simulate_window_scale_factor_change(self.window, scale_factor);
        self.headless.run_until_parked();
        self.headless.advance_clock(crate::window_resize::SETTLE);
        self.settle()
    }

    fn capture(&mut self, capture: &Capture, directory: &Path) -> TestResult {
        let image = self
            .cx
            .update_window(self.window, |_, window, _| window.render_to_image())??;
        let expected = capture.window_size.to_device_pixels(capture.scale_factor);
        assert_eq!(
            (i64::from(image.width()), i64::from(image.height())),
            (i64::from(expected.width.0), i64::from(expected.height.0)),
            "{}: image size",
            capture.file_stem
        );
        let path = directory.join(format!("{}.png", capture.file_stem));
        let file = File::options().write(true).create_new(true).open(&path)?;
        let mut writer = BufWriter::new(file);
        image.write_to(&mut writer, ImageFormat::Png)?;
        writer.flush()?;
        Ok(())
    }

    fn settle(&mut self) -> TestResult {
        for _ in 0..SETTLE_ROUNDS {
            self.headless.run_until_parked();
            self.cx.refresh()?;
        }
        Ok(())
    }

    fn check_objective_icons(&mut self) -> TestResult {
        let crystal = crate::theme::color::rejuvenator();
        let boss = crate::theme::color::mid_boss();
        for (id, color) in [
            ("timeline-event-109256", crystal),
            ("trend-event-109256", crystal),
            ("difference-event-109256", crystal),
            ("transcript-actor-rejuvenator-109256", crystal),
            ("timeline-event-3", boss),
        ] {
            self.check_glyph_color(id, color)?;
        }
        let map = self.bounds("tactical-map")?;
        self.visual.update(|window, _| {
            let map = map.scale(window.scale_factor());
            assert!(
                window
                    .rendered_scene()
                    .monochrome_sprites
                    .iter()
                    .all(|sprite| {
                        !map.contains(&sprite.bounds.center()) || sprite.color != crystal
                    }),
                "the crystal pickups must stay off the minimap at their drop tick"
            );
        });
        Ok(())
    }

    fn check_rift_icons(&mut self) -> TestResult {
        let purple = crate::theme::color::rift();
        for id in [
            "tactical-map",
            "replay-seek-track",
            "trend-chart",
            "difference-chart",
        ] {
            self.check_glyph_color(id, purple)?;
        }
        self.pin(GameTick(50_399))?;
        self.settle()?;
        self.check_glyph_color("transcript-objective-Rift", purple)
    }

    fn check_glyph_color(&mut self, id: &'static str, color: gpui::Hsla) -> TestResult {
        let bounds = self.bounds(id)?;
        self.visual.update(|window, _| {
            let bounds = bounds.scale(window.scale_factor());
            assert!(
                window
                    .rendered_scene()
                    .monochrome_sprites
                    .iter()
                    .any(|sprite| {
                        bounds.contains(&sprite.bounds.center()) && sprite.color == color
                    }),
                "{id} must use its objective color"
            );
        });
        Ok(())
    }

    fn bounds(&mut self, selector: &'static str) -> TestResult<Bounds<Pixels>> {
        Ok(self.visual.debug_bounds(selector).ok_or(selector)?)
    }

    fn click(&mut self, selector: &'static str) -> TestResult {
        let control = self.bounds(selector)?;
        self.click_at(control.center())
    }

    fn click_at(&mut self, position: Point<Pixels>) -> TestResult {
        self.visual.simulate_click(position, Modifiers::default());
        self.cx.refresh()?;
        self.leave_window()
    }

    fn hover(&mut self, selector: &'static str) -> TestResult {
        let target = self.bounds(selector)?;
        self.visual
            .simulate_mouse_move(target.center(), None, Modifiers::default());
        self.cx.refresh()?;
        Ok(())
    }

    fn show_tooltip(&mut self, selector: &'static str) -> TestResult {
        self.hover(selector)?;
        self.headless.run_until_parked();
        self.headless.advance_clock(TOOLTIP_WAIT);
        self.cx.refresh()?;
        Ok(())
    }

    fn leave_window(&mut self) -> TestResult {
        let outside = point(px(-1.), px(-1.));
        self.visual
            .simulate_mouse_move(outside, None, Modifiers::default());
        self.visual.simulate_event(MouseExitEvent {
            position: outside,
            pressed_button: None,
            modifiers: Modifiers::default(),
        });
        self.cx.refresh()?;
        Ok(())
    }

    fn close_popover(&mut self) -> TestResult {
        self.visual.simulate_keystrokes("escape");
        self.cx.refresh()?;
        self.leave_window()
    }

    fn open_layer_picker(&mut self) -> TestResult {
        let trigger = self.bounds("map-layers-trigger")?;
        self.click_at(point(trigger.center().x, trigger.bottom() - px(2.)))
    }

    fn toggle_layer(&mut self, label: &str) -> TestResult {
        self.open_layer_picker()?;
        self.visual.simulate_input(label);
        self.cx.refresh()?;
        self.visual.simulate_keystrokes("enter");
        self.cx.refresh()?;
        self.close_popover()
    }

    fn scroll(&mut self, position: Point<Pixels>, distance: Pixels) -> TestResult {
        self.visual.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), distance)),
            ..ScrollEvent::default()
        });
        self.cx.refresh()?;
        Ok(())
    }

    fn pin_found(
        &mut self,
        find: impl FnOnce(&crate::replay::ReplayView) -> Option<GameTick>,
        missing: &'static str,
    ) -> TestResult {
        let tick = self
            .cx
            .read(|app| find(self.workspace.read(app).replay.read(app)))
            .ok_or(missing)?;
        self.pin(tick)
    }

    fn show_player_table(&mut self) -> TestResult {
        if self.visual.debug_bounds("player-table").is_none() {
            for control in ["sidebar-Players", "player-sort-damage"] {
                self.click(control)?;
                crate::storage::tests::flush(&mut self.cx)?;
                self.settle()?;
            }
        }
        self.bounds("library-player-0")?;
        Ok(())
    }

    fn show_sample_performance(&mut self, view: View) {
        if matches!(view, View::Performance | View::ReportPreview) {
            let performance = self
                .workspace
                .read_with(&self.cx, |workspace, _| workspace.performance.clone());
            self.cx.update(|app| {
                performance.update(app, |page, cx| page.show_sample(cx));
            });
        }
    }

    fn select_statistic(&mut self, title: &str) -> TestResult {
        self.click("trend-picker")?;
        self.visual.simulate_input(title);
        self.cx.refresh()?;
        self.visual.simulate_keystrokes("enter");
        self.cx.refresh()?;
        self.leave_window()
    }

    fn pin(&mut self, tick: GameTick) -> TestResult {
        let replay = self.cx.read(|app| self.workspace.read(app).replay.clone());
        self.cx
            .update(|app| replay.update(app, |view, cx| view.pin_tick(tick, cx)))?;
        self.cx.refresh()?;
        Ok(())
    }

    fn load(&mut self, path: PathBuf, load: TestLoad) -> TestResult {
        let replay = self.cx.read(|app| self.workspace.read(app).replay.clone());
        self.cx
            .update(|app| replay.update(app, |view, cx| view.load_for_test(path, load, cx)));
        self.cx.refresh()?;
        Ok(())
    }

    fn drop_file(&mut self, path: &Path) -> TestResult {
        self.drop_files(&[path.to_path_buf()])
    }

    fn drop_files(&mut self, paths: &[PathBuf]) -> TestResult {
        let position = self.bounds("replay-drop-zone")?.center();
        let paths = ExternalPaths(paths.iter().cloned().collect());
        self.cx.update_window(self.window, |_, window, app| {
            for event in [
                FileDropEvent::Entered { position, paths },
                FileDropEvent::Submit { position },
                FileDropEvent::Ended,
            ] {
                let _ = window.dispatch_event(PlatformInput::FileDrop(event), app);
            }
        })?;
        self.cx.refresh()?;
        Ok(())
    }
}

#[test]
fn every_view_is_captured_when_a_screenshot_directory_is_set() -> TestResult {
    let Some(directory) = std::env::var_os(SCREENSHOT_DIRECTORY_VARIABLE).map(PathBuf::from) else {
        return Ok(());
    };
    if !directory.is_absolute() {
        return Err(format!("{SCREENSHOT_DIRECTORY_VARIABLE} must be an absolute path").into());
    }
    let replay = Corpus::open_workspace()?
        .regression_demo()?
        .ok_or("the regression replay is missing from the demo directory")?;
    let scratch = TemporaryDirectory::new("screenshot-broken-replay")?;
    let broken_replay = scratch.path().join("not-a-replay.dem");
    fs::write(&broken_replay, b"not a Deadlock replay")?;
    if let Some(parent) = directory.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(&directory)?;
    let mut index = File::options()
        .write(true)
        .create_new(true)
        .open(directory.join("index.txt"))?;
    writeln!(
        index,
        "Regression replay: match {}. Window sizes are logical pixels.",
        replay.manifest_entry.match_id
    )?;
    let mut session = Session::open(replay.path.clone(), broken_replay)?;
    crate::storage::tests::install_temporary(&mut session.cx, scratch.path())?;
    writeln!(index, "{}", session.environment()?)?;
    for capture in &CAPTURES {
        session.frame(capture.window_size, capture.scale_factor)?;
        session.prepare(capture.view)?;
        session.capture(capture, &directory)?;
        if capture.view == View::RejuvenatorDrop {
            session.check_objective_icons()?;
        } else if capture.view == View::RiftOpen {
            session.check_rift_icons()?;
        }
        writeln!(index, "{}", capture.index_line())?;
        session.restore(capture.view)?;
    }
    Ok(())
}
