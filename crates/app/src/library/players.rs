mod baseline;
mod heroes;
mod history;
#[cfg(test)]
mod layout_tests;
mod recorded_names;
mod shared;

use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Div, FontWeight, InteractiveElement as _, ParentElement as _, Pixels, Rems,
    Styled as _, Window, div,
};
use soular_analysis::{HeroId, MatchId};
use soular_game_data::{Gameplay, Hero, HeroArt};

use super::copy_identifier::{self, Identifier};
use super::player_table::compact;
use super::query::ScoreOrigin;
use super::records::{PlayerDetail, SavedPlayer};
use super::{Content, Library, MatchList, PerformanceColumn, Route, column, line, panel};
use crate::artwork::{self, Tone};
use crate::database;
use crate::format::{Count, MISSING, OrMissing, Percent};
use crate::hero_portrait::{hero_icon, hero_portrait};
use crate::storage;
use crate::table::Sort;
use crate::theme::{
    self, ButtonRole, border, size, space,
    text::{TextRole, TextStyled as _},
};

use recorded_names::recorded_names;

pub(super) use baseline::BaselineControls;

#[derive(Clone, Default)]
pub(super) struct Profile {
    owner: Option<String>,
    pub(super) name: Option<String>,
    tab: Tab,
    shared_layout: shared::SharedLayout,
    history_anchor: usize,
    history_sort: Sort<history::HistoryColumn>,
    teammate_sort: Sort<shared::LeaderColumn>,
    opponent_sort: Sort<shared::LeaderColumn>,
    peer_sort: Sort<shared::PeerColumn>,
    encounter_sort: Sort<shared::EncounterColumn>,
    peer: shared::PeerSelection,
    side: shared::Side,
    encounter_anchor: usize,
    baseline_match: Option<MatchId>,
}

impl Profile {
    pub(super) fn open(&mut self, id: &str) {
        if self.owner.as_deref() != Some(id) {
            *self = Self {
                owner: Some(id.to_owned()),
                ..Self::default()
            };
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Overview,
    Shared,
    Baseline,
}

impl Tab {
    const ALL: [Self; 3] = [Self::Overview, Self::Shared, Self::Baseline];

    fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Shared => "Shared matches",
            Self::Baseline => "Personal baseline",
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::Overview => "profile-tab-overview",
            Self::Shared => "profile-tab-shared",
            Self::Baseline => "profile-tab-baseline",
        }
    }
}

impl Library {
    pub(super) fn profile_toolbar(&self, cx: &Context<Self>) -> Div {
        let toolbar = line().child(self.breadcrumbs(cx));
        let Some(Ok(Content::Player(player, _, linked))) = &self.content else {
            return toolbar;
        };
        let id = player.id.clone();
        let is_linked = linked.as_ref() == Some(&id);
        let link = theme::button("link-player", ButtonRole::Ordinary)
            .debug_selector(|| "link-player".into())
            .label(if is_linked {
                "Unlink my profile"
            } else {
                "Set as my player"
            })
            .on_click(cx.listener(move |view, _, _, cx| {
                let id = id.clone();
                let change = storage::request(cx, "link_player", move |db, profile| {
                    database::link_player(
                        &mut db.connection,
                        profile,
                        (!is_linked).then_some(id.as_str()),
                    )
                });
                view.task = Some(cx.spawn(async move |view, cx| {
                    let result = change.await;
                    let _ = view.update(cx, |view, cx| match result {
                        Ok(()) => view.show(view.route.clone(), cx),
                        Err(error) => {
                            view.content = Some(Err(error));
                            cx.notify();
                        }
                    });
                }));
            }));
        toolbar
            .child(Self::navigate(
                "player-games",
                "Matches",
                Route::Matches(MatchList {
                    player: Some(player.id.clone()),
                    ..MatchList::default()
                }),
                cx,
            ))
            .child(link)
    }

    pub(super) fn player(
        &self,
        player: &SavedPlayer,
        detail: &PlayerDetail,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let width =
            crate::app::content_width(window, cx) - gpui_kit::component::scroll::Scrollbar::width();
        let tabs = theme::page_tabs("profile-tabs", cx).children(
            Tab::ALL.into_iter().enumerate().map(|(index, tab)| {
                theme::page_tab(index, tab.title(), tab, self.profile.tab, cx)
                    .debug_selector(move || tab.selector().into())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.profile.tab = tab;
                        cx.notify();
                    }))
            }),
        );
        let section = match self.profile.tab {
            Tab::Overview => self.overview(detail, width, window, cx),
            Tab::Shared => self.shared(detail, cx),
            Tab::Baseline => self.baseline(detail, width, window, cx),
        };
        column()
            .child(summary(player, &detail.aliases, width, window, cx))
            .child(tabs)
            .child(section)
    }

    fn open_match(&mut self, id: MatchId, cx: &mut Context<Self>) {
        let Some(Ok(Content::Player(_, detail, _))) = &self.content else {
            return;
        };
        if let Some(player) = detail
            .appearances
            .iter()
            .find(|game| game.game.match_id == id)
            .and_then(|game| game.score.player_id.clone())
        {
            self.show(Route::Score(id, ScoreOrigin::Player(player)), cx);
        }
    }
}

pub(super) fn hero_head(hero_id: Option<HeroId>, name: &str) -> Div {
    let art = hero_id.and_then(|id| artwork::portrait(id, HeroArt::SmallPortrait));
    hero_icon(art, "library", name, size::PORTRAIT, Tone::Original)
}

#[track_caller]
pub(super) fn win_rate(wins: u64, losses: u64) -> Label {
    Label::new(outcome_rate(wins, losses)).text_color(theme::color::win_rate(wins, losses))
}

fn outcome_rate(wins: u64, losses: u64) -> String {
    percentage(wins, wins + losses)
}

fn hero_identity(hero_id: Option<HeroId>, name: &str) -> Div {
    line()
        .gap(space::ITEM_GAP)
        .text_role(TextRole::Figure)
        .child(hero_head(hero_id, name))
        .child(Label::new(name.to_owned()).flex_1().min_w_0().truncate())
}

fn percentage(part: u64, total: u64) -> String {
    if total == 0 {
        return MISSING.into();
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "A local history has fewer than 2^53 matches"
    )]
    let percent = part as f64 * 100. / total as f64;
    Percent {
        percent,
        decimals: 1,
    }
    .to_string()
}

fn hero_name(id: Option<HeroId>) -> &'static str {
    id.and_then(|hero| {
        Gameplay::game_versions()
            .last()
            .and_then(Gameplay::from_game_version)?
            .hero(hero)
    })
    .and_then(Hero::name_english)
    .unwrap_or("Unknown hero")
}

fn profile_identifiers(player: &SavedPlayer, cx: &App) -> Div {
    let identifiers = [
        (
            "profile-steam-id",
            Identifier::Steam,
            player.steam_id.0.to_string(),
            size::PLAYER_STEAM_ID_WIDTH,
        ),
        (
            "profile-friend-code",
            Identifier::FriendCode,
            player.steam_id.account_id().0.to_string(),
            size::PLAYER_FRIEND_CODE_WIDTH,
        ),
    ];
    line()
        .h(TextRole::Figure.line_height())
        .children(identifiers.map(|(id, kind, value, width)| {
            div()
                .flex()
                .items_center()
                .gap(space::ITEM_GAP)
                .child(note(kind.label(), cx))
                .child(div().flex_none().w(width).child(
                    copy_identifier::button(id, kind, value, cx).debug_selector(move || id.into()),
                ))
        }))
}

fn profile_identity(player: &SavedPlayer, aliases: &[String], cx: &App) -> Div {
    let name = player.name.as_deref().unwrap_or(MISSING);
    column()
        .debug_selector(|| "profile-identity".into())
        .flex_1()
        .gap_0()
        .child(
            line()
                .h(TextRole::Panel.line_height())
                .gap(space::ITEM_GAP)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_role(TextRole::Panel)
                        .child(Label::new(name.to_owned()).truncate()),
                )
                .when(!aliases.is_empty(), |row| {
                    row.child(recorded_names("profile-names", aliases, cx))
                }),
        )
        .child(profile_identifiers(player, cx))
}

fn summary(
    player: &SavedPlayer,
    aliases: &[String],
    width: Pixels,
    window: &Window,
    cx: &App,
) -> Div {
    let wide = width >= size::PROFILE_SUMMARY_WIDTH.to_pixels(window.rem_size());
    let art = player.hero_id.and_then(artwork::hero_card);
    let portrait = hero_portrait(
        art,
        player.name.as_deref().unwrap_or(MISSING),
        cx.theme().radius_lg - border::HAIRLINE,
        Tone::Original,
        cx,
    )
    .debug_selector(|| "profile-portrait".into())
    .aspect_ratio(art.map_or(1., |art| art.aspect_ratio));
    let identity = profile_identity(player, aliases, cx).when(wide, |identity| {
        identity.min_w(size::PROFILE_PANEL_MIN_WIDTH)
    });
    let details = column()
        .flex_1()
        .border_l_1()
        .border_color(cx.theme().border)
        .p(space::CARD_INSET)
        .when(wide, |body| body.flex_row().items_center())
        .child(identity)
        .child(profile_totals(player, cx).when(!wide, |row| row.w_full().justify_between()));
    panel(cx)
        .debug_selector(|| "player-summary".into())
        .flex_row()
        .p_0()
        .gap_0()
        .child(portrait)
        .child(details)
}

fn profile_totals(player: &SavedPlayer, cx: &App) -> Div {
    let fields = [
        ("Games", Label::new(Count(player.match_count).to_string())),
        ("Wins", Label::new(Count(player.wins).to_string())),
        ("Losses", Label::new(Count(player.losses).to_string())),
        ("Win rate", win_rate(player.wins, player.losses)),
    ]
    .into_iter()
    .chain(PerformanceColumn::ALL.map(|column| {
        (
            column.label(),
            Label::new(OrMissing(column.player(player).map(compact)).to_string()),
        )
    }));
    div()
        .debug_selector(|| "profile-totals".into())
        .flex()
        .min_w_0()
        .items_center()
        .gap_x(space::WIDE_GAP)
        .gap_y(space::ITEM_GAP)
        .flex_wrap()
        .children(fields.map(|(title, value)| {
            div()
                .debug_selector(move || format!("profile-total-{title}"))
                .flex_none()
                .flex()
                .flex_col()
                .items_start()
                .child(note(title, cx))
                .child(
                    value
                        .id(title)
                        .text_role(TextRole::Figure)
                        .font_weight(FontWeight::SEMIBOLD),
                )
        }))
}

#[track_caller]
fn note(text: impl Into<String>, cx: &App) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_role(TextRole::Note)
        .text_color(cx.theme().muted_foreground)
        .child(
            Label::new(text.into())
                .text_color(cx.theme().muted_foreground)
                .truncate(),
        )
}

fn heading(title: impl Into<String>) -> Div {
    line().min_h(size::CONTROL).child(
        Label::new(title.into())
            .text_role(TextRole::Panel)
            .flex_1()
            .min_w_0()
            .truncate(),
    )
}

#[track_caller]
fn number(width: Rems, value: impl Into<String>) -> Label {
    Label::new(value.into()).flex_none().w(width).truncate()
}

fn pair() -> Div {
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .items_start()
        .gap(space::SECTION_GAP)
}

fn pane(cx: &App) -> Div {
    panel(cx).min_w(size::PROFILE_PANEL_MIN_WIDTH).flex_1()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_and_loss_rates_use_only_decided_matches() {
        assert_eq!(outcome_rate(0, 0), MISSING);
        assert_eq!(outcome_rate(2, 1), "66.7%");
        assert_eq!(outcome_rate(1, 2), "33.3%");
        assert_eq!(outcome_rate(0, 1), "0.0%");
    }
}
