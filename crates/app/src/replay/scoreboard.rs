mod saved;

use gpui_kit::base::Selectable as _;
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Axis, Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Rems, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled, div,
};

use soular_analysis::{LobbyPlayerSlot, MatchTeam};

use super::dashboard::Dashboard;
use super::layout::{name_label, optional_count, panel, player_row_insets, team_divider};
use super::model::{PlayerSnapshot, PreparedReplay, Score, Snapshot};
use super::player_portrait::PlayerPortraits;
use super::selection::Selection;
use super::team_label::TeamToggle;
use crate::theme::size::{
    COMPACT_SCORE_COLUMNS, PORTRAIT, SCORE_COLUMNS, SCORE_ROW_HEIGHT, SCOREBOARD_COMPACT_WIDTH,
    SCOREBOARD_SIDE_BY_SIDE_WIDTH, SCOREBOARD_STACKED_WIDTH,
};
use crate::theme::text::{TextRole, TextStyled as _};

pub(crate) use saved::saved_scoreboard;

const COLUMN_NAMES: [&str; 6] = [
    "kills",
    "deaths",
    "assists",
    "hero-healing",
    "hero-damage",
    "net-worth",
];

pub(super) struct Scoreboard {
    teams: [TeamScore; 2],
}

impl Scoreboard {
    pub(super) fn new(prepared: &PreparedReplay) -> Self {
        Self {
            teams: MatchTeam::ALL.map(|team| TeamScore {
                team,
                players: prepared
                    .roster
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.player.team == team)
                    .map(|(index, row)| PlayerScore {
                        index,
                        slot: row.player.lobby_player_slot,
                        name: row.name.clone().into(),
                        portraits: row.portraits,
                        hero: row
                            .hero
                            .map(|hero| hero.name_english().unwrap_or_else(|| hero.name())),
                    })
                    .collect(),
            }),
        }
    }

    pub(super) fn render(
        &self,
        snapshot: &Snapshot,
        selection: &Selection,
        width: Pixels,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        scoreboard_panel(width, None, cx, |team, columns| {
            self.teams[team.index()].render(snapshot, selection, columns, cx)
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ScoreboardLayout {
    is_side_by_side: bool,
    has_stacked_columns: bool,
    is_compact: bool,
}

impl ScoreboardLayout {
    pub(super) fn new(width: Pixels, rem_size: Pixels) -> Self {
        let is_side_by_side = width >= SCOREBOARD_SIDE_BY_SIDE_WIDTH.to_pixels(rem_size);
        let team_width = if is_side_by_side { width / 2. } else { width };
        Self {
            is_side_by_side,
            has_stacked_columns: team_width < SCOREBOARD_STACKED_WIDTH.to_pixels(rem_size),
            is_compact: team_width < SCOREBOARD_COMPACT_WIDTH.to_pixels(rem_size),
        }
    }
}

#[derive(Clone, Copy)]
struct ScoreColumns {
    widths: [Rems; COLUMN_NAMES.len()],
    is_stacked: bool,
}

impl ScoreColumns {
    fn team(
        self,
        team: MatchTeam,
        heading: impl IntoElement,
        players: impl IntoIterator<Item = Button>,
        (label, score): (&'static str, Score),
        cx: &App,
    ) -> Stateful<Div> {
        let totals = self
            .data_row(
                "total",
                &format!("score-total-{}", team.index()),
                div()
                    .min_w_0()
                    .child(Label::new(label).text_role(TextRole::Figure).truncate()),
                score,
                cx,
            )
            .debug_selector(move || format!("score-total-{}", team.index()))
            .font_weight(FontWeight::SEMIBOLD);
        div()
            .id(("team-score", team.index()))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .px(crate::theme::space::SECTION_GAP)
                    .child(heading),
            )
            .child(
                self.row(
                    "columns",
                    &format!("score-heading-{}", team.index()),
                    div()
                        .debug_selector(move || format!("score-player-heading-{}", team.index()))
                        .child(Label::new("Player").text_role(TextRole::Figure)),
                    [
                        "Kills",
                        "Deaths",
                        "Assists",
                        "Healing",
                        "Damage",
                        "Net worth",
                    ],
                    cx,
                )
                .px(crate::theme::space::SECTION_GAP)
                .tooltip(|window, cx| {
                    Tooltip::new("Damage and healing are hero totals.").build(window, cx)
                }),
            )
            .children(players)
            .child(totals)
    }

    fn player(
        self,
        slot: LobbyPlayerSlot,
        name: SharedString,
        portrait: Div,
        score: Score,
        cx: &App,
    ) -> Button {
        let identity = div()
            .min_w_0()
            .gap(crate::theme::space::SECTION_GAP)
            .child(portrait)
            .child(
                name_label(name)
                    .debug_selector(move || format!("score-name-{}", slot.0))
                    .flex_1(),
            );
        let data = self.data_row(
            "score-cells",
            &format!("score-{}", slot.0),
            identity,
            score,
            cx,
        );
        Button::new(("scoreboard-player", slot.0))
            .ghost()
            .rounded(crate::theme::border::SELECTABLE_ROW)
            .w_full()
            .p_0()
            .h_auto()
            .child(data)
    }

    fn data_row(
        self,
        id: &'static str,
        selector: &str,
        identity: Div,
        score: Score,
        app: &App,
    ) -> Stateful<Div> {
        self.row(
            id,
            selector,
            identity.flex().items_center().min_h(PORTRAIT),
            [
                optional_count(score.kills),
                optional_count(score.deaths),
                optional_count(score.assists),
                optional_count(score.hero_healing),
                optional_count(score.hero_damage),
                optional_count(score.net_worth),
            ],
            app,
        )
        .map(player_row_insets)
        .w_full()
    }

    fn row(
        self,
        id: impl Into<ElementId>,
        selector: &str,
        identity: impl IntoElement,
        values: [impl Into<SharedString>; COLUMN_NAMES.len()],
        app: &App,
    ) -> Stateful<Div> {
        let figures = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::theme::space::ITEM_GAP)
            .when(self.is_stacked, |figures| figures.w_full().flex_wrap())
            .children(values.into_iter().zip(self.widths).enumerate().map(
                |(column, (value, width))| {
                    let value = value.into();
                    let text = value.clone();
                    let selector = selector.to_owned();
                    let cell = div().w(width).flex_none();
                    cell.debug_selector(move || {
                        format!("{selector}-{}-{text}", COLUMN_NAMES[column])
                    })
                    .child(
                        Label::new(value)
                            .id(("value", column))
                            .text_role(TextRole::Figure),
                    )
                },
            ));
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(crate::theme::space::ITEM_GAP)
            .min_h(SCORE_ROW_HEIGHT)
            .border_t_1()
            .border_color(app.theme().border)
            .when(self.is_stacked, |row| row.flex_col().items_start())
            .child(
                div()
                    .min_w_0()
                    .map(|cell| {
                        if self.is_stacked {
                            cell.w_full()
                        } else {
                            cell.flex_1()
                        }
                    })
                    .child(identity),
            )
            .child(figures)
    }
}

struct TeamScore {
    team: MatchTeam,
    players: Vec<PlayerScore>,
}

impl TeamScore {
    fn render(
        &self,
        snapshot: &Snapshot,
        selection: &Selection,
        columns: ScoreColumns,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let team = self.team;
        let selected = self
            .players
            .iter()
            .filter(|player| selection.includes(player.slot));
        let is_full_team = selected.clone().count() == self.players.len();
        let (label, score) = if is_full_team {
            ("Team total", snapshot.teams[self.team.index()])
        } else {
            (
                "Selected total",
                Score::sum(selected.map(|player| snapshot.players[player.index].score)),
            )
        };
        let heading = TeamToggle::new("score", team, selection, cx.weak_entity())
            .when(self.players.is_empty(), TeamToggle::disabled);
        let players = self
            .players
            .iter()
            .map(|player| player.render(&snapshot.players[player.index], selection, columns, cx));
        columns.team(team, heading, players, (label, score), cx)
    }
}

struct PlayerScore {
    index: usize,
    slot: LobbyPlayerSlot,
    name: SharedString,
    hero: Option<&'static str>,
    portraits: PlayerPortraits,
}

impl PlayerScore {
    fn render(
        &self,
        player: &PlayerSnapshot,
        selection: &Selection,
        columns: ScoreColumns,
        cx: &Context<Dashboard>,
    ) -> Button {
        let slot = self.slot;
        let emphasis = selection.emphasis(slot);
        let portrait = self
            .portraits
            .icon("score", &self.name, emphasis)
            .debug_selector(move || format!("score-portrait-{}", slot.0));
        let description = self.hero.map_or_else(
            || self.name.to_string(),
            |hero| format!("{}, {hero}", self.name),
        );
        columns
            .player(slot, self.name.clone(), portrait, player.score, cx)
            .cursor_pointer()
            .debug_selector(move || format!("scoreboard-player-{}", slot.0))
            .selected(selection.picked(slot))
            .opacity(emphasis.opacity())
            .tooltip(description)
            .on_click(cx.listener(move |view, _, _, cx| view.toggle_hero(slot, cx)))
    }
}

fn scoreboard_panel(
    width: Pixels,
    clock: Option<Div>,
    cx: &App,
    render: impl Fn(MatchTeam, ScoreColumns) -> Stateful<Div>,
) -> Stateful<Div> {
    let layout = ScoreboardLayout::new(width, cx.theme().font_size);
    let columns = ScoreColumns {
        widths: if layout.is_compact {
            COMPACT_SCORE_COLUMNS
        } else {
            SCORE_COLUMNS
        },
        is_stacked: layout.has_stacked_columns,
    };
    let [amber, sapphire] = MatchTeam::ALL.map(|team| {
        render(team, columns).when(layout.is_side_by_side, |table| table.flex_1().min_w_0())
    });
    let divider_axis = if layout.is_side_by_side {
        Axis::Vertical
    } else {
        Axis::Horizontal
    };
    let tables = div()
        .flex()
        .gap(crate::theme::space::SECTION_GAP)
        .when(!layout.is_side_by_side, Styled::flex_col)
        .child(amber)
        .child(team_divider(divider_axis, cx).debug_selector(|| "scoreboard-divider".into()))
        .child(sapphire);
    panel("scoreboard", "Scoreboard", clock, cx).child(tables)
}
