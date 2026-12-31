mod navigation;
#[cfg(test)]
mod screenshots;
mod sidebar;
#[cfg(test)]
mod tests;

use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;

use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Global, InteractiveElement as _,
    IntoElement, KeyBinding, MouseButton, ParentElement as _, Pixels, QuitMode, Render,
    Styled as _, Subscription, TitlebarOptions, Window, WindowBounds, WindowOptions, actions, div,
    px,
};

use crate::about::AboutPage;
use crate::artwork::AppAssets;
use crate::diagnostics::performance::PerformanceSampler;
use crate::heroes::HeroesView;
use crate::library::{Library, Location, Navigated, ReplayRequest};
use crate::performance::PerformancePage;
use crate::reference::ReferencePage;
use crate::replay::ReplayView;
use crate::settings::SettingsPage;

actions!(soular, [OpenReplay]);

const WORKSPACE_CONTEXT: &str = "SoularWorkspace";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Replays,
    Players,
    Matches,
    Heroes,
    Reference,
    Performance,
    Settings,
    About,
}

impl Page {
    const PRIMARY: [Self; 7] = [
        Self::Replays,
        Self::Players,
        Self::Matches,
        Self::Heroes,
        Self::Reference,
        Self::Performance,
        Self::Settings,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Replays => "Replays",
            Self::Players => "Players",
            Self::Matches => "Matches",
            Self::Heroes => "Heroes",
            Self::Reference => "Reference",
            Self::Performance => "Performance",
            Self::Settings => "Settings",
            Self::About => "About",
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::Replays => IconName::Library,
            Self::Players => IconName::Contact,
            Self::Matches => IconName::Archive,
            Self::Heroes => IconName::Users,
            Self::Reference => IconName::BookOpen,
            Self::Performance => IconName::Activity,
            Self::Settings => IconName::Settings,
            Self::About => IconName::Info,
        }
    }
}

pub(crate) struct Workspace {
    page: Page,
    history: navigation::History,
    focus: FocusHandle,
    pub(crate) replay: Entity<ReplayView>,
    heroes: Entity<HeroesView>,
    settings: Entity<SettingsPage>,
    library: Entity<Library>,
    _replay_request: Subscription,
    _library_navigation: Subscription,
    _library_history: Subscription,
    performance: Entity<PerformancePage>,
    reference: Entity<ReferencePage>,
    about: Entity<AboutPage>,
    _resize: Subscription,
    _replay_subscription: Subscription,
}

impl Workspace {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let resize = crate::window_resize::observe(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let replay = cx.new(|_| ReplayView::default());
        let settings = cx.new(SettingsPage::new);
        let library = cx.new(|cx| Library::new(window, cx));
        let replay_request = cx.subscribe(&library, |workspace, _, event: &ReplayRequest, cx| {
            use crate::storage::replays::ReplayAction;
            match event.action {
                ReplayAction::Play => {
                    workspace.remember(cx);
                    workspace.set_page(Page::Replays, cx);
                    workspace
                        .replay
                        .update(cx, |view, cx| view.load_verified(event.file.clone(), cx));
                    cx.notify();
                }
                ReplayAction::Reveal => cx.reveal_path(&event.file.path),
            }
        });
        let library_history = cx.subscribe(&library, |workspace, _, event: &Navigated, _| {
            if matches!(workspace.page, Page::Matches | Page::Players) {
                workspace.history.visit_library(event.0.clone());
            }
        });
        let library_navigation = cx.observe(&library, |workspace, library, cx| {
            let page = library.read(cx).page();
            if matches!(workspace.page, Page::Players | Page::Matches) && workspace.page != page {
                workspace.set_page(page, cx);
                cx.notify();
            }
        });
        let heroes = cx.new(|cx| HeroesView::new(window, cx));
        let replay_subscription = cx.observe(&replay, |workspace, replay, cx| {
            let game_version = replay.read(cx).game_version();
            workspace.heroes.update(cx, |heroes, cx| {
                heroes.set_replay_game_version(game_version, cx);
            });
            cx.notify();
        });
        let sampler = cx.new(|cx| PerformanceSampler::new(replay.downgrade(), cx));
        replay.update(cx, |view, _| view.attach_performance(&sampler));
        let performance = cx.new(|cx| PerformancePage::new(sampler.clone(), window, cx));
        let reference = cx.new(|cx| ReferencePage::new(window, cx));
        let about = cx.new(|cx| AboutPage::new(replay.clone(), sampler, window, cx));
        Self {
            page: Page::Replays,
            history: navigation::History::default(),
            focus,
            replay,
            heroes,
            library,
            settings,
            _replay_request: replay_request,
            _library_navigation: library_navigation,
            _library_history: library_history,
            performance,
            reference,
            about,
            _resize: resize,
            _replay_subscription: replay_subscription,
        }
    }

    fn open_page(
        &mut self,
        page: Page,
        location: Option<Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == Page::Replays && page != Page::Replays {
            self.replay.update(cx, ReplayView::pause);
        }
        if self.page != page || location.is_some() {
            self.focus.focus(window, cx);
        }
        if page == Page::Replays && self.page != Page::Replays {
            if let Some(focus) = self.replay.read(cx).playback_focus() {
                focus.focus(window, cx);
            }
        } else if page == Page::Replays {
            self.replay
                .update(cx, ReplayView::switch_between_library_and_replay);
        }
        if matches!(page, Page::Matches | Page::Players) {
            self.library.update(cx, |library, cx| match location {
                Some(location) => library.restore(location, window, cx),
                None => library.open(page, window, cx),
            });
        }
        if page == Page::Performance {
            self.performance
                .update(cx, |view, cx| view.open(window, cx));
        }
        if page == Page::About {
            self.about.update(cx, AboutPage::open);
        }
        self.set_page(page, cx);
        cx.notify();
    }

    fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page == Page::Performance && page != Page::Performance {
            self.performance.update(cx, |view, _| view.leave());
        }
        if self.page == Page::Settings && page != Page::Settings {
            self.settings.update(cx, |settings, _| settings.leave());
        }
        if matches!(self.page, Page::Matches | Page::Players)
            && !matches!(page, Page::Matches | Page::Players)
        {
            self.library.update(cx, |library, _| library.leave());
        }
        if self.page == Page::About && page != Page::About {
            self.about.update(cx, |about, _| about.leave());
        }
        if self.page != page {
            tracing::debug!(
                event = "ui.page_changed",
                from = self.page.label(),
                to = page.label(),
                "workspace page changed"
            );
        }
        self.page = page;
    }

    fn choose_replay(&mut self, cx: &mut Context<Self>) {
        self.replay.update(cx, ReplayView::choose_replay);
        cx.notify();
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match self.page {
            Page::Replays => self.replay.clone().into_any_element(),
            Page::Settings => self.settings.clone().into_any_element(),
            Page::Matches | Page::Players => self.library.clone().into_any_element(),
            Page::Heroes => self.heroes.clone().into_any_element(),
            Page::Performance => self.performance.clone().into_any_element(),
            Page::Reference => self.reference.clone().into_any_element(),
            Page::About => self.about.clone().into_any_element(),
        };
        div()
            .id("workspace")
            .track_focus(&self.focus)
            .key_context(WORKSPACE_CONTEXT)
            .capture_key_down(crate::shortcuts::suppress_navigation)
            .font_features(crate::theme::text::TABULAR_FIGURES.clone())
            .size_full()
            .flex()
            .bg(cx.theme().background)
            .capture_any_mouse_down(cx.listener(
                |workspace, event: &gpui_kit::MouseDownEvent, window, cx| {
                    if let MouseButton::Navigate(direction) = event.button {
                        cx.stop_propagation();
                        workspace.travel(direction, window, cx);
                    }
                },
            ))
            .on_action(cx.listener(|workspace, _: &OpenReplay, window, cx| {
                if workspace.page != Page::Replays {
                    workspace.navigate(Page::Replays, window, cx);
                }
                workspace.choose_replay(cx);
            }))
            .child(self.sidebar(window, cx))
            .child(div().flex_1().min_w_0().min_h_0().child(page))
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) enum SidebarPreference {
    Collapsed,
    #[default]
    Expanded,
}

impl SidebarPreference {
    fn is_collapsed(cx: &App) -> bool {
        matches!(cx.try_global::<Self>(), Some(Self::Collapsed))
    }
}

impl Global for SidebarPreference {}

pub(crate) fn content_width(window: &Window, cx: &App) -> Pixels {
    let viewport = window.viewport_size().width;
    let sidebar = if !cx.has_global::<SidebarPreference>() {
        px(0.0)
    } else if SidebarPreference::is_collapsed(cx) {
        crate::theme::size::COLLAPSED_SIDEBAR_WIDTH
    } else {
        crate::theme::size::WIDE_SIDEBAR_WIDTH
    };
    (viewport - sidebar - crate::theme::space::PAGE_INSET.to_pixels(window.rem_size()) * 2.)
        .max(px(0.0))
}

pub(crate) fn application() -> gpui_kit::Application {
    gpui_kit::Application::new_inaccessible(gpui_kit::platform::current_platform(false))
        .with_assets(AppAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
}

pub(crate) fn init(app: &mut App) {
    gpui_kit::init(app);
    crate::toast::install(app);
}

pub(crate) fn run() {
    let started = std::time::Instant::now();
    tracing::info!(
        event = "app.starting",
        version = env!("SOULAR_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        "starting desktop application"
    );
    application().run(move |app| {
        init(app);
        if crate::theme::install(app).is_err() {
            tracing::error!(
                event = "app.theme_failed",
                "could not apply the desktop theme"
            );
        }
        crate::storage::start(app, move |app| open_workspace(app, started));
    });
    tracing::info!(
        event = "app.stopped",
        elapsed_ms = started.elapsed().as_millis(),
        "desktop event loop stopped"
    );
}

pub(crate) fn bind_keys(app: &mut App) {
    app.bind_keys([KeyBinding::new(
        "ctrl-o",
        OpenReplay,
        Some(WORKSPACE_CONTEXT),
    )]);
    crate::shortcuts::disable_navigation_bindings(app);
    app.bind_keys(crate::picker::key_bindings());
    app.bind_keys(crate::about::dialog::key_bindings());
}

fn open_workspace(app: &mut App, started: std::time::Instant) {
    app.set_global(if crate::storage::configuration(app).is_sidebar_collapsed {
        SidebarPreference::Collapsed
    } else {
        SidebarPreference::Expanded
    });
    bind_keys(app);

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            None,
            crate::theme::size::DEFAULT_WINDOW,
            app,
        )),
        window_min_size: Some(crate::theme::size::MIN_WINDOW),
        titlebar: Some(TitlebarOptions {
            title: Some("Soular".into()),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    };

    if gpui_kit::open_window(options, app, |window, app| {
        app.new(|cx| Workspace::new(window, cx))
    })
    .is_err()
    {
        tracing::error!(
            event = "app.window_failed",
            "could not open the desktop window"
        );
        std::process::exit(1);
    }

    app.activate(true);
    tracing::info!(
        event = "app.ready",
        elapsed_ms = started.elapsed().as_millis(),
        "desktop window opened"
    );
}
