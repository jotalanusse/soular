use std::num::NonZeroUsize;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::Link;
use gpui_kit::component::{ActiveTheme as _, Icon, label::Label};
use gpui_kit::{
    App, Context, Div, EventEmitter, InteractiveElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};

use super::query::{Route, ScoreOrigin};
use super::records::MatchList;
use super::{Library, PlayerSort, Profile, Refresh};
use crate::app::Page;
use crate::theme::{
    space,
    text::{TextRole, TextStyled as _},
};

const RESIZE_DELAY: Duration = Duration::from_millis(100);

#[derive(Clone)]
pub(crate) struct Location {
    route: Route,
    profile: Profile,
    search: SharedString,
    match_search: SharedString,
    sort: PlayerSort,
    player_anchor: usize,
}

impl Location {
    pub(crate) fn page(&self) -> Page {
        self.route.page()
    }
}

pub(crate) struct Navigated(pub(crate) Location);

impl Route {
    fn page(&self) -> Page {
        match self {
            Self::Matches(list) | Self::Score(_, ScoreOrigin::Matches(list))
                if list.player.is_some() =>
            {
                Page::Players
            }
            Self::Players(_) | Self::Player(_) | Self::Score(_, ScoreOrigin::Player(_)) => {
                Page::Players
            }
            Self::Score(..) | Self::Matches(_) => Page::Matches,
        }
    }

    fn same_destination(&self, next: &Self) -> bool {
        match (self, next) {
            (Self::Matches(a), Self::Matches(b)) => a == b,
            (Self::Players(a), Self::Players(b)) => a == b,
            (Self::Player(a), Self::Player(b)) => a == b,
            (Self::Score(a, ..), Self::Score(b, ..)) => a == b,
            _ => false,
        }
    }
}

impl Library {
    pub(crate) fn page(&self) -> Page {
        self.route.page()
    }

    pub(crate) fn is_root(&self) -> bool {
        matches!(
            self.route,
            Route::Players(0)
                | Route::Matches(MatchList {
                    player: None,
                    first_row: 0,
                    ..
                })
        )
    }

    pub(crate) fn location(&self, cx: &App) -> Location {
        Location {
            route: self.route.clone(),
            profile: self.profile.clone(),
            search: self.search.value(cx),
            match_search: self.match_search.value(cx),
            sort: self.player_sort,
            player_anchor: self.player_anchor,
        }
    }

    pub(crate) fn restore(
        &mut self,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search.restore(location.search, window, cx);
        self.match_search.restore(location.match_search, window, cx);
        self.player_sort = location.sort;
        self.player_anchor = location.player_anchor;
        self.profile = location.profile;
        self.route = location.route;
        self.resize_page(crate::table::page_size(window));
        self.files.reset();
        self.content = None;
        self.load(Refresh::Navigation, cx);
        cx.notify();
    }

    pub(super) fn show(&mut self, route: Route, cx: &mut Context<Self>) {
        if !self.route.same_destination(&route) {
            cx.emit(Navigated(self.location(cx)));
        }
        self.visit(route, cx);
    }

    pub(super) fn fit_page(&mut self, window: &Window, cx: &mut Context<Self>) {
        let size = crate::table::page_size(window);
        if self.page_size != size {
            self.resize_page(size);
            if matches!(self.route, Route::Players(_) | Route::Matches(_)) {
                let timer = cx.background_executor().timer(RESIZE_DELAY);
                self.task = Some(cx.spawn(async move |view, cx| {
                    timer.await;
                    let _ = view.update(cx, |view, cx| view.load(Refresh::InPlace, cx));
                }));
            }
        }
    }

    fn resize_page(&mut self, size: NonZeroUsize) {
        self.page_size = size;
        if let Route::Players(page) = &mut self.route {
            *page = self.player_anchor / size;
        }
    }

    pub(super) fn breadcrumbs(&self, cx: &Context<Self>) -> Div {
        let link = |id: &'static str, label: String, route: Route| {
            Link::new(id)
                .min_w_0()
                .cursor_pointer()
                .text_color(cx.theme().muted_foreground)
                .hover(|link| link.text_color(cx.theme().foreground))
                .tab_stop(false)
                .on_activate(cx.listener(move |view, _, _, cx| view.show(route.clone(), cx)))
                .child(Label::new(label).truncate())
        };
        let separator = || {
            Icon::new(IconName::ChevronRight)
                .size(TextRole::Figure.size())
                .text_color(cx.theme().foreground)
        };
        let mut trail = div()
            .debug_selector(|| "library-breadcrumbs".into())
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(space::ITEM_GAP)
            .text_role(TextRole::Figure);
        let mut current = "Matches".to_owned();
        if self.page() == Page::Players {
            let name = self.profile.name.as_deref().unwrap_or("Player").to_owned();
            trail = trail
                .child(link(
                    "crumb-players",
                    "Players".into(),
                    Route::Players(self.player_anchor / self.page_size),
                ))
                .child(separator());
            let owner = match &self.route {
                Route::Matches(list) | Route::Score(_, ScoreOrigin::Matches(list)) => {
                    list.player.as_ref()
                }
                Route::Score(_, ScoreOrigin::Player(id)) => Some(id),
                Route::Players(_) | Route::Player(_) => None,
            };
            if let Some(id) = owner {
                trail = trail
                    .child(link("crumb-profile", name, Route::Player(id.clone())))
                    .child(separator());
            } else {
                current = name;
            }
        }
        if let Route::Score(match_id, origin) = &self.route {
            if let ScoreOrigin::Matches(list) = origin {
                trail = trail
                    .child(link(
                        "crumb-matches",
                        "Matches".into(),
                        Route::Matches(list.clone()),
                    ))
                    .child(separator());
            }
            current = format!("Match {}", match_id.0);
        }
        trail.child(Label::new(current).truncate())
    }
}

impl EventEmitter<Navigated> for Library {}
