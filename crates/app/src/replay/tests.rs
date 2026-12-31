mod charts;
mod critical_health;
mod dashboard;
mod formations;
mod inventory;
mod lane_comparison;
mod lineup;
mod loading;
mod logging;
mod map;
mod map_layers;
mod player_presentation;
mod portrait_states;
mod record;
mod scoreboard;
mod scroll;
mod shortcuts;
mod spectator_timers;
pub(super) mod summary;
mod transcript;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{
    AnyWindowHandle, AppContext as _, Entity, ExternalPaths, FileDropEvent, Modifiers, MouseButton,
    Pixels, PlatformInput, ScrollDelta, ScrollEvent, Size, TestAppContext, VisualTestContext,
    point, px, size,
};
use prost::Message as _;

use soular_analysis::{GameTick, LobbyPlayerSlot, MatchId, MatchTeam};
use soular_corpus::{Corpus, CorpusDemo, DemoSelection};
use soular_demo::DemoError;
use soular_demo::frames::{CommandKind, ContainerError};
use soular_demo::ids::GameVersion;
use soular_demo::protos::{CDemoFileHeader, ProtoSet};
use soular_game_data::ReplayMapArtwork;
use soular_test_support::{DemoWriter, TemporaryDirectory, TestResult};

use super::dashboard::{Dashboard, DashboardPage};
use super::drawn_paths::scene_paints;
use super::event_overlay;
use super::load::{LoadStage, OpenedReplay, PendingLoad};
use super::model::events::EventRole;
use super::model::statistics::{Scope, Statistic};
use super::model::{MatchTime, PreparedReplay};
use super::transport::PlaybackSpeed;
use super::views::failure::error_message;
use super::{FailureReason, ReplayView, SelectionError};
use crate::replay::map::painted_bounds::MapBounds as _;
use crate::replay::selection::{Emphasis, Selection};
use crate::test_support::{bounds, click};

type ReplayWindow = (AnyWindowHandle, Entity<ReplayView>);

struct ReplayPage {
    cx: TestAppContext,
    visual: VisualTestContext,
    window: AnyWindowHandle,
    view: Entity<ReplayView>,
    dashboard: Entity<Dashboard>,
    prepared: Arc<PreparedReplay>,
    artwork: &'static ReplayMapArtwork,
}

impl ReplayPage {
    fn open(window_size: Size<Pixels>) -> TestResult<Option<Self>> {
        Self::open_in(crate::test_support::test_context(), window_size)
    }

    fn open_in(cx: TestAppContext, window_size: Size<Pixels>) -> TestResult<Option<Self>> {
        Self::open_with(cx, window_size, open_test_window)
    }

    fn open_with(
        mut cx: TestAppContext,
        window_size: Size<Pixels>,
        open_window: fn(&mut TestAppContext) -> TestResult<ReplayWindow>,
    ) -> TestResult<Option<Self>> {
        let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
            return Ok(None);
        };
        let (window, view) = open_window(&mut cx)?;
        cx.simulate_window_resize(window, window_size);
        let loaded = shared_replay(&replay)?;
        let prepared = Arc::clone(&loaded.replay);
        show_replay(&mut cx, &view, loaded)?;
        let dashboard = cx
            .read(|app| view.read(app).dashboard.clone())
            .ok_or("no dashboard")?;
        let visual = VisualTestContext::from_window(window, &cx);
        let artwork = prepared
            .artwork
            .ok_or("missing regression replay map artwork")?;
        Ok(Some(Self {
            cx,
            visual,
            window,
            view,
            dashboard,
            prepared,
            artwork,
        }))
    }

    fn displayed(&self) -> GameTick {
        self.cx
            .read(|app| self.dashboard.read(app).displayed_tick())
    }
}

pub(in crate::replay) fn shared_replay(recording: &CorpusDemo) -> TestResult<OpenedReplay> {
    type Timeline = Arc<OnceLock<Result<Arc<PreparedReplay>, String>>>;
    static TIMELINES: Mutex<BTreeMap<PathBuf, Timeline>> = Mutex::new(BTreeMap::new());
    let cell = Arc::clone(
        TIMELINES
            .lock()
            .map_err(|_| "a test panicked while it held the prepared replays")?
            .entry(recording.path.clone())
            .or_default(),
    );
    let prepared = cell
        .get_or_init(|| {
            OpenedReplay::open(&recording.path)
                .map(|loaded| loaded.replay)
                .map_err(|error| error.to_string())
        })
        .clone()?;
    Ok(OpenedReplay {
        record: None,
        path: recording.path.clone(),
        replay: prepared,
    })
}

fn scroll_page(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    position: gpui::Point<Pixels>,
    delta: Pixels,
) -> TestResult {
    visual.simulate_mouse_move(position, None, Modifiers::default());
    visual.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), delta)),
        ..Default::default()
    });
    cx.refresh()?;
    Ok(())
}

fn center_page_on(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    selector: &'static str,
) -> TestResult {
    let target = bounds(visual, selector)?;
    let page = bounds(visual, "replay-content")?;
    let inset = crate::test_support::pixels(visual, crate::theme::space::PAGE_INSET);
    let pointer = point(page.left() + inset / 2., page.center().y);
    scroll_page(cx, visual, pointer, page.center().y - target.center().y)?;
    assert!(
        page.contains(&bounds(visual, selector)?.center()),
        "{selector} is outside the page"
    );
    Ok(())
}

fn open_test_window(cx: &mut TestAppContext) -> TestResult<ReplayWindow> {
    crate::test_support::open_window(cx, |_, app| app.new(|_| ReplayView::default()))
}

fn show_replay(
    cx: &mut TestAppContext,
    view: &Entity<ReplayView>,
    replay: OpenedReplay,
) -> TestResult {
    view.update(cx, |view, cx| {
        view.opened = Some(replay);
        cx.notify();
    });
    cx.refresh()?;
    Ok(())
}

fn select_path(cx: &mut TestAppContext, view: &Entity<ReplayView>, path: Option<PathBuf>) {
    view.update(cx, ReplayView::choose_replay);
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files);
        assert!(!options.directories);
        assert!(!options.multiple);
        path.map(|path| vec![path])
    });
    cx.run_until_parked();
}

fn supported_game_version() -> TestResult<GameVersion> {
    Ok(ProtoSet::LATEST
        .game_versions()
        .last()
        .copied()
        .ok_or("the latest proto set has no game versions")?)
}

fn write_replay_header(path: &Path, game_version: GameVersion) -> TestResult {
    let header = CDemoFileHeader {
        game_directory: Some(format!("citadel_v{game_version}/citadel")),
        ..CDemoFileHeader::default()
    };
    let mut demo = DemoWriter::new();
    demo.frame(
        CommandKind::FileHeader.id(),
        u32::MAX,
        &header.encode_to_vec(),
    );
    fs::write(path, demo.as_bytes())?;
    Ok(())
}

fn check_hover_tooltips(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    targets: &[(&'static str, bool)],
) -> TestResult {
    use std::{cell::Cell, rc::Rc, time::Duration};

    use gpui_kit::component::tooltip::Tooltip;

    let shown = Rc::new(Cell::new(0));
    let counter = shown.clone();
    let _observation =
        cx.update(|app| app.observe_new::<Tooltip>(move |_, _, _| counter.set(counter.get() + 1)));
    let delay = cx.update(|app| gpui_kit::base::TooltipDefaults::global(app).show_delay());
    let margin = Duration::from_millis(50);
    for &(id, has_tooltip) in targets {
        let before = shown.get();
        let bounds = visual.debug_bounds(id).ok_or(id)?;
        visual.simulate_mouse_move(bounds.center(), None, Modifiers::default());
        cx.run_until_parked();
        cx.executor().advance_clock(delay.saturating_sub(margin));
        cx.run_until_parked();
        assert_eq!(shown.get(), before, "{id} showed its tooltip too early");
        cx.executor().advance_clock(margin * 2);
        cx.run_until_parked();
        assert_eq!(shown.get(), before + usize::from(has_tooltip), "{id}");
    }
    Ok(())
}

fn select_statistic(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    id: &'static str,
    title: &str,
) -> TestResult {
    click(visual, id)?;
    cx.refresh()?;
    visual.simulate_input(title);
    cx.refresh()?;
    visual.simulate_keystrokes("enter");
    cx.refresh()?;
    Ok(())
}

fn check_empty_picker(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    trigger: &'static str,
) -> TestResult {
    let control = visual.debug_bounds(trigger).ok_or(trigger)?;
    visual.simulate_click(control.center(), Modifiers::default());
    cx.refresh()?;
    let opened = visual.debug_bounds("picker-menu").ok_or("missing menu")?;
    assert!(
        opened.top() >= control.bottom(),
        "picker opened above {trigger}"
    );
    visual.simulate_input("unmatched query");
    cx.refresh()?;
    let empty = visual
        .debug_bounds("picker-empty")
        .ok_or("missing empty results")?;
    let menu = visual.debug_bounds("picker-menu").ok_or("missing menu")?;
    assert_eq!(menu.top(), opened.top());
    let width = crate::test_support::pixels(visual, crate::theme::size::PICKER_MENU_WIDTH);
    let height = crate::test_support::pixels(visual, crate::theme::size::PICKER_EMPTY_HEIGHT);
    assert_eq!(empty.size, size(width, height));
    assert_eq!(empty.size.width, menu.size.width);
    assert!(visual.debug_bounds("picker-scrolling-options").is_none());
    visual.simulate_event(ScrollEvent {
        position: empty.center(),
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });
    cx.refresh()?;
    assert_eq!(visual.debug_bounds("picker-empty"), Some(empty));
    visual.simulate_keystrokes("escape");
    cx.refresh()?;
    assert!(visual.debug_bounds("picker-menu").is_none());
    Ok(())
}

fn check_rift_row(visual: &mut VisualTestContext, axis: gpui::Axis) -> TestResult {
    let actor = visual
        .debug_bounds("transcript-actor-rift-50399")
        .ok_or("missing Rift actor")?;
    let action = visual
        .debug_bounds("transcript-action-rift-50399")
        .ok_or("missing Rift action")?;
    let target = visual
        .debug_bounds("transcript-target-rift-50399")
        .ok_or("missing Rift target")?;
    let row = visual
        .debug_bounds("transcript-rift-50399")
        .ok_or("missing Rift row")?;
    let gap = crate::test_support::pixels(visual, crate::theme::space::SECTION_GAP);
    for cell in [actor, action, target] {
        assert!(
            row.contains(&cell.origin) && row.contains(&cell.bottom_right()),
            "Rift cell {cell:?} outside its clickable row {row:?}"
        );
    }
    if axis == gpui::Axis::Horizontal {
        assert!((actor.center().y - action.center().y).abs() <= px(1.));
        assert!((action.left() - actor.right() - gap).abs() <= px(1.));
        assert!((action.center().y - target.center().y).abs() <= px(1.));
        assert!((target.left() - action.right() - gap).abs() <= px(1.));
    } else {
        assert!(action.top() >= actor.bottom());
        if action.right() + gap + target.size.width <= row.right() {
            assert!((target.left() - action.right() - gap).abs() <= px(1.));
        } else {
            assert!(target.top() >= action.bottom());
            assert!((target.left() - actor.left()).abs() <= px(1.));
        }
    }
    let symbol = visual
        .debug_bounds("transcript-team-marker-rift-50399")
        .ok_or("missing Rift team marker")?;
    assert_eq!(
        symbol.size,
        size(
            crate::theme::size::TEAM_SYMBOL,
            crate::theme::size::TEAM_SYMBOL
        )
    );
    assert_eq!(
        symbol.center(),
        point(actor.left() + px(16.), actor.center().y)
    );
    if let Some(rift) = visual.debug_bounds("transcript-objective-Rift") {
        assert_eq!(
            rift.center(),
            point(target.left() + px(16.), target.center().y)
        );
    }
    Ok(())
}

fn check_lane_headers(
    visual: &mut VisualTestContext,
    artwork: &ReplayMapArtwork,
    team_controls: [(&'static str, &'static str); 2],
) -> TestResult {
    let control_height = crate::test_support::pixels(visual, crate::theme::size::CONTROL);
    for (control, marker) in team_controls {
        let button = visual.debug_bounds(control).ok_or(control)?;
        assert_eq!(button.size.height, control_height, "{control}");
        let symbol = visual.debug_bounds(marker).ok_or(marker)?;
        assert_eq!(
            symbol.size,
            size(
                crate::theme::size::TEAM_MARKER,
                crate::theme::size::TEAM_MARKER
            )
        );
        assert!(button.contains(&symbol.center()));
    }
    let mut colors = artwork.lane_colors.values();
    for (id, name) in [
        ("lane-rule-York", "lane-name-York"),
        ("lane-rule-Broadway", "lane-name-Broadway"),
        ("lane-rule-Greenwich", "lane-name-Greenwich"),
    ] {
        let &[red, green, blue] = colors.next().ok_or("missing lane color")?;
        let accent = gpui::rgb(u32::from_be_bytes([0, red, green, blue])).into();
        let rule = visual.debug_bounds(id).ok_or(id)?;
        assert_eq!(rule.size.height, crate::theme::border::LANE_RULE);
        let name = visual.debug_bounds(name).ok_or(name)?;
        assert!(
            name.size.height > px(0.) && name.bottom() <= rule.top(),
            "{name:?}"
        );
        assert!(
            name.size.width < rule.size.width
                && (name.center().x - rule.center().x).abs() <= px(1.),
            "{name:?} is not centred over {rule:?}"
        );
        visual.update(|window, _| {
            let bounds = window.pixel_snap_bounds(rule).scale(window.scale_factor());
            assert!(
                window
                    .painted_quads()
                    .iter()
                    .any(|quad| quad.bounds == bounds && quad.background.as_solid() == Some(accent)),
                "wrong or missing lane color for {id}"
            );
        });
    }
    Ok(())
}
