mod copy_identifier;
mod dates;
mod matches;
pub(crate) mod model;
mod navigation;
mod player_table;
mod players;
mod query;
pub(crate) mod records;
mod replays;

use std::num::NonZeroUsize;
use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, label::Label, scroll::Scrollbar};
use gpui_kit::{
    App, Context, Div, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollHandle, Styled as _, Subscription, Task, Window, div,
};

use crate::app::Page;
use crate::database::Result;
use crate::storage;
use crate::table::Search;
use crate::theme::{
    self, ButtonRole, space,
    text::{TextRole, TextStyled as _},
};
use players::{BaselineControls, Profile};
use query::{Content, Route};
use records::{MatchList, PerformanceColumn, PlayerSort};
use replays::ReplayActions;

pub(crate) use navigation::{Location, Navigated};

const SEARCH_DELAY: Duration = Duration::from_millis(180);

pub(crate) struct ReplayRequest {
    pub(crate) action: storage::replays::ReplayAction,
    pub(crate) file: model::ReplayFile,
}

pub(crate) struct Library {
    route: Route,
    content: Option<Result<Content>>,
    dashboard: Option<gpui_kit::Entity<crate::replay::SavedDashboard>>,
    task: Option<Task<()>>,
    scroll: ScrollHandle,
    search: Search,
    match_search: Search,
    player_sort: PlayerSort,
    player_anchor: usize,
    page_size: NonZeroUsize,
    loaded_page_size: NonZeroUsize,
    dates: dates::RelativeDates,
    profile: Profile,
    baseline: BaselineControls,
    files: ReplayActions,
    _subscriptions: [Subscription; 3],
}

impl Library {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = Search::new("Name, Steam ID or friend code", window, cx, |view, cx| {
            if matches!(view.route, Route::Players(_)) {
                view.player_anchor = 0;
                view.route = Route::Players(0);
                let timer = cx.background_executor().timer(SEARCH_DELAY);
                view.task = Some(cx.spawn(async move |view, cx| {
                    timer.await;
                    let _ = view.update(cx, |view, cx| view.show(Route::Players(0), cx));
                }));
            }
        });
        let match_search = Search::new("Match ID, hero or map", window, cx, |view, cx| {
            if let Route::Matches(list) = &mut view.route {
                list.first_row = 0;
                let timer = cx.background_executor().timer(SEARCH_DELAY);
                view.task = Some(cx.spawn(async move |view, cx| {
                    timer.await;
                    let _ = view.update(cx, |view, cx| view.load(Refresh::Navigation, cx));
                }));
            }
        });
        let page_size = crate::table::page_size(window);
        Self {
            route: Route::Matches(MatchList::default()),
            content: None,
            dashboard: None,
            task: None,
            scroll: ScrollHandle::new(),
            search,
            match_search,
            player_sort: PlayerSort::default(),
            player_anchor: 0,
            page_size,
            loaded_page_size: page_size,
            dates: dates::RelativeDates::default(),
            profile: Profile::default(),
            baseline: BaselineControls::new(window, cx),
            files: ReplayActions::default(),
            _subscriptions: Self::observe_changes(window, cx),
        }
    }

    pub(crate) fn open(&mut self, page: Page, window: &Window, cx: &mut Context<Self>) {
        self.page_size = crate::table::page_size(window);
        self.visit(
            if page == Page::Players {
                Route::Players(0)
            } else {
                Route::Matches(MatchList::default())
            },
            cx,
        );
    }

    pub(crate) fn leave(&mut self) {
        self.dates.clear();
        self.dashboard = None;
        self.content = None;
        self.task = None;
        self.files.reset();
        self.route = Route::Matches(MatchList::default());
        self.profile = Profile::default();
    }

    fn observe_changes(window: &mut Window, cx: &mut Context<Self>) -> [Subscription; 3] {
        [
            cx.observe_window_activation(window, |view, window, cx| {
                if window.is_window_active()
                    && matches!(
                        view.content,
                        Some(Ok(Content::Matches(_) | Content::Score(..)))
                    )
                {
                    view.load(Refresh::InPlace, cx);
                }
            }),
            cx.observe_global::<storage::watched::Imported>(|view, cx| {
                if view.task.is_some() {
                    view.load(Refresh::InPlace, cx);
                }
            }),
            cx.observe_global::<storage::Status>(|view, cx| {
                if view.task.is_some() && matches!(storage::status(cx), storage::Status::Recorded) {
                    view.load(Refresh::InPlace, cx);
                }
            }),
        ]
    }

    fn visit(&mut self, route: Route, cx: &mut Context<Self>) {
        if let Route::Players(page) = &route {
            self.player_anchor = page.saturating_mul(self.page_size.get());
        }
        if let Route::Player(id) = &route {
            self.profile.open(id);
        } else if matches!(route, Route::Players(_)) {
            self.profile = Profile::default();
        }
        let same_list = match (&route, &self.content) {
            (Route::Players(_), Some(Ok(Content::Players { .. }))) => true,
            (Route::Matches(list), Some(Ok(Content::Matches(page)))) => {
                list.player == page.list.player
            }
            _ => false,
        };
        if !same_list {
            self.files.reset();
            self.dashboard = None;
            self.content = None;
        }
        self.route = route;
        self.load(Refresh::Navigation, cx);
        cx.notify();
    }

    fn load(&mut self, refresh: Refresh, cx: &mut Context<Self>) {
        let query = query::LibraryQuery {
            route: self.route.clone(),
            search: if matches!(self.route, Route::Matches(_)) {
                self.match_search.value(cx)
            } else {
                self.search.value(cx)
            }
            .to_string(),
            sort: self.player_sort,
            page_size: self.page_size,
        };
        let page_size = query.page_size;
        let response = storage::request(cx, query.operation(), move |db, profile| {
            query.read(db, profile)
        });
        self.task = Some(cx.spawn(async move |view, cx| {
            let (mut result, present) = match response.await {
                Ok(mut content) if content.needs_file_check() => {
                    cx.background_executor()
                        .spawn(async move {
                            let present = content.check_files(page_size);
                            (Ok(content), present)
                        })
                        .await
                }
                result => (result, std::collections::HashSet::new()),
            };
            let _ = view.update(cx, |view, cx| {
                view.files.refresh(present);
                if let Ok(Content::Player(player, detail, _)) = &mut result {
                    view.profile.order_history(detail);
                    view.profile.order_shared(detail);
                    view.profile.name.clone_from(&player.name);
                }
                if let Ok(Content::Players { page, .. }) = &result {
                    view.route = Route::Players(page.page_number);
                }
                if matches!(refresh, Refresh::Navigation) {
                    view.scroll.set_offset(gpui_kit::Point::default());
                }
                view.loaded_page_size = page_size;
                if let (
                    Some(Ok(Content::Score(previous, before, _))),
                    Ok(Content::Score(current, after, _)),
                ) = (&view.content, &mut result)
                    && previous.same_dashboard(current)
                    && before == after
                {
                    *after = before.clone();
                } else {
                    view.dashboard = None;
                }
                view.content = Some(result);
                cx.notify();
            });
        }));
    }

    fn navigate(
        id: &'static str,
        label: &'static str,
        route: Route,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        theme::button(id, ButtonRole::Ordinary)
            .debug_selector(move || id.to_owned())
            .label(label)
            .on_click(cx.listener(move |view, _, _, cx| view.show(route.clone(), cx)))
    }

    fn pagination<T>(
        page: usize,
        entries: &records::Page<T>,
        link: impl Fn(usize) -> Route + 'static,
        cx: &Context<Self>,
    ) -> Div {
        crate::table::pagination(
            "library",
            page,
            entries,
            move |view, next, cx| {
                if view.page_size != view.loaded_page_size {
                    return;
                }
                if let Some(Ok(Content::Players { page, search })) = &view.content
                    && (view.search.value(cx).as_ref() != search || view.player_sort != page.sort)
                {
                    return;
                }
                if let Some(Ok(Content::Matches(page))) = &view.content
                    && (view.match_search.value(cx).as_ref() != page.search
                        || !matches!(&view.route, Route::Matches(list) if *list == page.list))
                {
                    return;
                }
                view.show(link(next), cx);
            },
            cx,
        )
    }

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let notice = self.files.notice().map(|text| {
            div()
                .min_w_0()
                .debug_selector(|| "replay-file-notice".into())
                .text_role(TextRole::Note)
                .text_color(cx.theme().muted_foreground)
                .child(Label::new(text).truncate())
        });
        match &self.route {
            Route::Matches(list) => list_toolbar()
                .children(notice)
                .children(list.player.as_ref().map(|_| self.breadcrumbs(cx)))
                .child(
                    self.match_search
                        .field("match", "Search by match ID, hero or map", cx),
                ),
            Route::Players(_) => list_toolbar().child(self.search.field(
                "player",
                "Search by recorded name, Steam ID or friend code",
                cx,
            )),
            Route::Player(_) => self.profile_toolbar(cx),
            Route::Score(..) => line().child(self.breadcrumbs(cx)).children(notice),
        }
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.dates.begin(cx);
        let content = match &self.content {
            None => match self.route {
                Route::Matches(_) | Route::Players(_) => panel(cx).flex_grow(1.),
                Route::Player(_) | Route::Score(..) => message("Reading local library…", cx),
            },
            Some(Err(error)) => message(&error.to_string(), cx),
            Some(Ok(Content::Matches(page))) => self.matches(page, window, cx),
            Some(Ok(Content::Players { page, search })) => {
                self.player_table(page, search, window, cx)
            }
            Some(Ok(Content::Player(player, detail, _))) => self.player(player, detail, window, cx),
            Some(Ok(Content::Score(game, history, files))) => {
                use gpui_kit::{AppContext as _, prelude::FluentBuilder as _};
                let info = self.match_information(game, files, cx);
                let layout = crate::replay::SavedLayout::new(window, cx);
                let dashboard = self.dashboard.get_or_insert_with(|| {
                    let library = cx.weak_entity();
                    cx.new(|cx| {
                        crate::replay::SavedDashboard::new(
                            game,
                            history.clone(),
                            window,
                            cx,
                            move |id, cx| {
                                let _ =
                                    library.update(cx, |view, cx| view.show(Route::Player(id), cx));
                            },
                        )
                    })
                });
                div()
                    .flex()
                    .gap(space::SECTION_GAP)
                    .when(layout.is_beside, gpui_kit::Styled::items_start)
                    .when(!layout.is_beside, gpui_kit::Styled::flex_col)
                    .child(info.when(layout.is_beside, |panel| {
                        panel.w(theme::size::MATCH_INFO_WIDTH).flex_none()
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .when(layout.is_beside, gpui_kit::Styled::flex_1)
                            .when(!layout.is_beside, |charts| charts.w_full().flex_none())
                            .child(dashboard.clone()),
                    )
            }
        };
        self.dates.schedule(cx);
        column()
            .p(space::PAGE_INSET)
            .child(self.toolbar(cx))
            .child(content)
    }
}

impl EventEmitter<ReplayRequest> for Library {}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fit_page(window, cx);
        if let Some(shared) = self.shared_viewport(cx) {
            shared
        } else if matches!(self.route, Route::Player(_) | Route::Score(..)) {
            let body = self.body(window, cx);
            crate::scroll::scroll_area_with_gutter(
                "library",
                &self.scroll,
                body,
                Scrollbar::width(),
            )
        } else {
            crate::scroll::page("library", &self.scroll, cx, |view, _, window, cx| {
                view.body(window, cx)
            })
        }
    }
}

enum Refresh {
    Navigation,
    InPlace,
}

fn line() -> Div {
    div()
        .flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(space::SECTION_GAP)
}

fn column() -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(space::SECTION_GAP)
        .text_role(TextRole::Body)
}

fn panel(cx: &App) -> Div {
    theme::card(cx)
        .flex()
        .flex_col()
        .flex_none()
        .gap(space::SECTION_GAP)
}

fn list_toolbar() -> Div {
    line().flex_none().h(theme::size::CONTROL).justify_end()
}

fn table_panel(id: &'static str, cx: &App) -> Div {
    panel(cx)
        .debug_selector(move || id.to_owned())
        .flex_grow(1.)
        .gap_0()
}

fn empty_list(search: &str, initial: &'static str, no_results: &'static str, cx: &App) -> Div {
    if search.trim().is_empty() {
        div()
            .text_color(cx.theme().muted_foreground)
            .child(Label::new(initial))
    } else {
        theme::empty_search(no_results, cx)
    }
}

fn message(text: &str, cx: &App) -> Div {
    panel(cx)
        .text_color(cx.theme().muted_foreground)
        .child(text.to_owned())
}
