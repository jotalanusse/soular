mod ability_tile;
mod hero_card;
mod inventory_grid;
mod layout;
mod player_header;
mod reading;
mod tile;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Axis, Context, Div, Entity, InteractiveElement as _, ParentElement as _,
    Pixels, Stateful, StyleRefinement, Styled, Window, div,
};

use soular_analysis::MatchTeam;

use self::hero_card::HeroCard;
use self::layout::{LANE_PARTNERS, LineupLayout};
use super::dashboard::Dashboard;
use super::lane_heading::LaneHeading;
use super::lanes::{Lane, roster_by_lane};
use super::layout::team_divider;
use super::model::{PreparedReplay, Snapshot};
use super::selection::Selection;
use super::team_label::TeamToggle;
use crate::theme::space::{ITEM_GAP, SECTION_GAP};

pub(super) use reading::CardReading;

#[derive(Clone, Copy)]
pub(super) struct LineupState<'a> {
    pub(super) selection: &'a Selection,
    pub(super) snapshot: &'a Snapshot,
}

pub(super) struct HeroLineup {
    teams: [TeamLineup; 2],
}

impl HeroLineup {
    pub(super) fn new(prepared: &PreparedReplay, cx: &mut Context<Dashboard>) -> Self {
        Self {
            teams: MatchTeam::ALL.map(|team| TeamLineup::new(prepared, team, cx)),
        }
    }

    fn cards(&self) -> impl Iterator<Item = &Entity<HeroCard>> {
        self.teams
            .iter()
            .flat_map(|team| &team.lanes)
            .flat_map(|lane| &lane.players)
    }

    pub(super) fn invalidate_all(&self, cx: &mut App) {
        for card in self.cards() {
            cx.notify(card.entity_id());
        }
    }

    pub(super) fn invalidate_changed(&self, previous: &Snapshot, next: &Snapshot, cx: &mut App) {
        for card in self.cards() {
            let index = card.read(cx).index;
            if previous.players[index].card != next.players[index].card {
                cx.notify(card.entity_id());
            }
        }
    }

    #[cfg(any(test, feature = "frame-bench"))]
    pub(super) fn card_draws(&self, cx: &App) -> usize {
        self.cards().map(|card| card.read(cx).draws).sum()
    }

    pub(super) fn render(
        &self,
        state: LineupState<'_>,
        width: Pixels,
        window: &Window,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let layout = LineupLayout::new(
            width,
            self.teams.each_ref().map(TeamLineup::lane_count),
            window.rem_size(),
        );
        let [amber, sapphire] = self
            .teams
            .each_ref()
            .map(|team| team.render(state, layout, cx));
        let body = div()
            .flex()
            .gap(SECTION_GAP)
            .justify_center()
            .when(!layout.is_side_by_side, |body| {
                body.flex_col().items_center()
            })
            .child(amber)
            .when(layout.is_side_by_side, |body| {
                body.child(team_divider(Axis::Vertical, cx))
            })
            .child(sapphire);
        crate::theme::card(cx)
            .id("hero-lineup")
            .debug_selector(|| "hero-lineup".to_owned())
            .child(body)
    }
}

struct TeamLineup {
    team: MatchTeam,
    lanes: Vec<LanePair>,
}

impl TeamLineup {
    fn new(prepared: &PreparedReplay, team: MatchTeam, cx: &mut Context<Dashboard>) -> Self {
        let mut players = roster_by_lane(prepared, team);
        let unassigned = std::mem::take(&mut players[Lane::Unassigned.index()]);
        let mut lanes = Lane::ALL
            .into_iter()
            .filter(|lane| !matches!(lane, Lane::Unassigned))
            .map(|lane| LanePair::new(lane, &players[lane.index()], prepared, cx))
            .collect::<Vec<_>>();
        if !unassigned.is_empty() {
            lanes.push(LanePair::new(Lane::Unassigned, &unassigned, prepared, cx));
        }
        Self { team, lanes }
    }

    fn lane_count(&self) -> u16 {
        crate::theme::grid_columns(self.lanes.len())
    }

    fn render(&self, state: LineupState<'_>, layout: LineupLayout, cx: &Context<Dashboard>) -> Div {
        let team = self.team;
        let columns = self.lane_count().min(layout.columns);
        let button = TeamToggle::new("lineup", team, state.selection, cx.weak_entity()).when(
            self.lanes.iter().all(|lane| lane.players.is_empty()),
            TeamToggle::disabled,
        );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(layout.team_width(columns))
            .gap(ITEM_GAP)
            .child(
                div()
                    .flex()
                    .when(
                        team == MatchTeam::Sapphire && layout.is_side_by_side,
                        Styled::justify_end,
                    )
                    .child(button),
            )
            .child(
                div()
                    .id(("lineup-lanes", team.index()))
                    .grid()
                    .grid_cols(columns)
                    .gap(SECTION_GAP)
                    .children(self.lanes.iter().map(|pair| pair.render(layout.tile, cx))),
            )
    }
}

struct LanePair {
    heading: LaneHeading,
    players: Vec<Entity<HeroCard>>,
}

impl LanePair {
    fn new(
        lane: Lane,
        roster: &[usize],
        prepared: &PreparedReplay,
        cx: &mut Context<Dashboard>,
    ) -> Self {
        Self {
            heading: LaneHeading::new(lane, prepared.artwork),
            players: roster
                .iter()
                .map(|&index| {
                    let owner = cx.weak_entity();
                    cx.new(|_| {
                        HeroCard::new(index, &prepared.roster[index], prepared.game_version, owner)
                    })
                })
                .collect(),
        }
    }

    fn render(&self, tile_size: Pixels, cx: &App) -> Div {
        let height = HeroCard::height(tile_size, cx);
        let players = div()
            .grid()
            .grid_cols(LANE_PARTNERS)
            .gap(SECTION_GAP)
            .children(self.players.iter().map(|player| {
                player.read(cx).tile_size.set(tile_size);
                player
                    .clone()
                    .cached(StyleRefinement::default().w_full().h(height))
            }));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(ITEM_GAP)
            .child(self.heading.render(cx))
            .child(players)
    }
}
