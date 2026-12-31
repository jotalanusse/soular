mod roster;
mod stats;
#[cfg(test)]
mod tests;

use gpui_kit::component::{ActiveTheme as _, label::Label, select::SelectItem};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _, Point, Render,
    ScrollHandle, SharedString, Styled as _, Subscription, Window, div,
};
use soular_game_data::Gameplay;
use soular_ids::GameVersion;

use self::roster::hero_roster;
use self::stats::HeroStats;
use crate::picker::{self, Changed, Choices, Picker};
use crate::theme::text::{TextRole, TextStyled as _};
use crate::theme::{self, size, space};

pub(crate) struct HeroesView {
    latest_game_version: Option<GameVersion>,
    replay_game_version: Option<GameVersion>,
    catalog: Option<&'static Gameplay>,
    game_versions: Entity<Picker<GameVersionChoice>>,
    roster: Vec<HeroStats>,
    scroll: ScrollHandle,
    _game_version_subscription: Subscription,
}

impl HeroesView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut choices: Vec<_> = Gameplay::game_versions()
            .map(GameVersionChoice::Exact)
            .collect();
        let latest_game_version = Gameplay::game_versions().last();
        choices.reverse();
        choices.insert(0, GameVersionChoice::Automatic);
        let game_versions = cx.new(|cx| {
            Picker::new(
                "Hero stats game version",
                "Search game versions",
                choices,
                Choices::Single(GameVersionChoice::Automatic),
                window,
                cx,
            )
        });
        let catalog = GameVersionChoice::Automatic.catalog(None, latest_game_version);
        let game_version_subscription = cx.subscribe(&game_versions, |view, _, _: &Changed, cx| {
            view.update_catalog(cx);
        });
        let view = Self {
            latest_game_version,
            replay_game_version: None,
            catalog,
            game_versions,
            roster: catalog.map_or_else(Vec::new, stats::roster),
            scroll: ScrollHandle::new(),
            _game_version_subscription: game_version_subscription,
        };
        view.log_catalog(GameVersionChoice::Automatic);
        view
    }

    pub(crate) fn set_replay_game_version(
        &mut self,
        game_version: Option<GameVersion>,
        cx: &mut Context<Self>,
    ) {
        if self.replay_game_version != game_version {
            self.replay_game_version = game_version;
            self.update_catalog(cx);
        }
    }

    fn update_catalog(&mut self, cx: &mut Context<Self>) {
        let choice = self.game_version_choice(cx);
        let catalog = choice.catalog(self.replay_game_version, self.latest_game_version);
        if self.catalog.map(Gameplay::game_version) != catalog.map(Gameplay::game_version) {
            self.catalog = catalog;
            self.roster = catalog.map_or_else(Vec::new, stats::roster);
            self.scroll.set_offset(Point::default());
        }
        self.log_catalog(choice);
        cx.notify();
    }

    fn log_catalog(&self, choice: GameVersionChoice) {
        let automatic = choice == GameVersionChoice::Automatic;
        if let Some(catalog) = self.catalog
            && !self.roster.is_empty()
        {
            tracing::debug!(
                event = "catalog.resolved",
                game_version = catalog.game_version().0,
                replay_game_version = self.replay_game_version.map(|version| version.0),
                automatic,
                hero_count = self.roster.len(),
                "hero catalog resolved"
            );
        } else {
            let requested = match choice {
                GameVersionChoice::Automatic => {
                    self.replay_game_version.or(self.latest_game_version)
                }
                GameVersionChoice::Exact(version) => Some(version),
            };
            tracing::warn!(
                event = "catalog.unavailable",
                game_version = requested.map(|version| version.0),
                automatic,
                "hero catalog unavailable"
            );
        }
    }

    fn game_version_choice(&self, cx: &App) -> GameVersionChoice {
        self.game_versions
            .read(cx)
            .selected_value()
            .unwrap_or(GameVersionChoice::Automatic)
    }

    fn version_controls(&self, cx: &App) -> Div {
        let fallback = self
            .replay_game_version
            .zip(self.catalog)
            .and_then(|(replay, catalog)| {
                let version = catalog.game_version();
                (self.game_version_choice(cx) == GameVersionChoice::Automatic && replay != version)
                    .then(|| {
                        Label::new(format!(
                            "Stats unavailable for {replay}. Showing {version}."
                        ))
                        .text_role(TextRole::Figure)
                        .text_color(cx.theme().muted_foreground)
                    })
            });
        theme::page_controls()
            .flex_wrap()
            .children(fallback)
            .child(Label::new("Game version").text_role(TextRole::Body))
            .child(picker::field(
                "hero-game-version",
                &self.game_versions,
                size::PICKER_WIDTH,
            ))
    }
}

impl Render for HeroesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inset = space::PAGE_INSET;
        let roster = if self.roster.is_empty() {
            Label::new("Released heroes are unavailable for this game version.")
                .text_role(TextRole::Body)
                .px(inset)
                .into_any_element()
        } else {
            crate::scroll::page(
                "hero-roster",
                &self.scroll,
                cx,
                |view, width, window, cx| hero_roster(&view.roster, width, window, cx),
            )
            .flex_1()
            .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(space::SECTION_GAP)
            .py(inset)
            .bg(cx.theme().background)
            .child(self.version_controls(cx).px(inset))
            .child(roster)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GameVersionChoice {
    Automatic,
    Exact(GameVersion),
}

impl GameVersionChoice {
    fn catalog(
        self,
        replay_game_version: Option<GameVersion>,
        latest_game_version: Option<GameVersion>,
    ) -> Option<&'static Gameplay> {
        match self {
            Self::Automatic => replay_game_version
                .and_then(Gameplay::from_game_version)
                .or_else(|| latest_game_version.and_then(Gameplay::from_game_version)),
            Self::Exact(game_version) => Gameplay::from_game_version(game_version),
        }
    }
}

impl SelectItem for GameVersionChoice {
    type Value = Self;

    fn title(&self) -> SharedString {
        match self {
            Self::Automatic => "Automatic".into(),
            Self::Exact(game_version) => game_version.to_string().into(),
        }
    }

    fn value(&self) -> &Self::Value {
        self
    }
}
