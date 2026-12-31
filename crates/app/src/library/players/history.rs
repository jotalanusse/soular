mod columns;

use gpui_kit::component::label::Label;
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, Pixels, Styled as _, Window,
};

use soular_analysis::MatchId;

use super::{
    Content, Library, Profile, Tab, column, compact, heading, hero_head, hero_identity, hero_name,
    pair, panel,
};
use crate::format::{Clock, OrMissing};
use crate::library::copy_identifier;
use crate::library::records::{Appearance, PlayerDetail};
use crate::outcome_badge::OutcomeBadge;
use crate::table::{self, Page, RowAction, Table};

use columns::Layout;

pub(super) use columns::HistoryColumn;

const OVERVIEW_GAMES_PER_PAGE: usize = 10;
const BASELINE_GAMES_PER_PAGE: usize = 5;

impl Profile {
    pub(in crate::library) fn order_history(&mut self, detail: &mut PlayerDetail) {
        let games = &detail.appearances;
        self.history_anchor = self.history_anchor.min(games.len().saturating_sub(1));
        let order = &mut detail.history_order;
        order.clear();
        if self.history_sort != table::Sort::default() {
            order.extend(0..games.len());
            order.sort_by(|&left, &right| {
                self.history_sort.compare_games(&games[left], &games[right])
            });
        }
    }

    fn history_page_size(&self) -> usize {
        if self.tab == Tab::Baseline {
            BASELINE_GAMES_PER_PAGE
        } else {
            OVERVIEW_GAMES_PER_PAGE
        }
    }
}

impl Library {
    pub(super) fn overview(
        &self,
        detail: &PlayerDetail,
        width: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let heroes = super::heroes::played(detail, width, window.rem_size(), cx);
        let peers = pair()
            .child(self.leaders(
                "Teammates",
                &detail.teammates,
                super::shared::Side::With,
                cx,
            ))
            .child(self.leaders(
                "Opponents",
                &detail.opponents,
                super::shared::Side::Against,
                cx,
            ));
        column()
            .child(heroes)
            .child(self.match_history(
                detail,
                width,
                &RowAction::Navigate(Self::open_match),
                window,
                cx,
            ))
            .child(peers)
    }

    pub(super) fn match_history(
        &self,
        detail: &PlayerDetail,
        width: Pixels,
        action: &RowAction<Self, MatchId>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let layout = Layout::fit(width, window.rem_size());
        let row_height = table::row_height(window);
        let page_size = self.profile.history_page_size();
        let page = self.profile.history_anchor / page_size;
        let games = if detail.history_order.is_empty() {
            Page::from_iter(detail.appearances.iter(), page, page_size)
        } else {
            Page::from_iter(
                detail
                    .history_order
                    .iter()
                    .map(|&index| &detail.appearances[index]),
                page,
                page_size,
            )
        };
        let table = layout.table();
        let header = table
            .sortable(
                self.profile.history_sort,
                |view, next, cx| {
                    view.profile.history_sort = next;
                    view.profile.history_anchor = 0;
                    if let Some(Ok(Content::Player(_, detail, _))) = &mut view.content {
                        view.profile.order_history(detail);
                    }
                    cx.notify();
                },
                cx,
            )
            .debug_selector(|| "history-headings".into());
        let rows = games.rows.iter().enumerate().map(|(index, game)| {
            let id = game.game.match_id;
            let row = self.history_row(game, index, layout, &table, cx);
            action
                .button(("history-game", id.0), id, cx)
                .debug_selector(move || format!("history-match-{index}"))
                .h(row_height)
                .child(row.h_full())
        });
        let table = column().gap_0().child(header).children(rows);
        panel(cx)
            .child(heading("Match history"))
            .child(table)
            .child(table::pagination(
                "history",
                page,
                &games,
                move |view, page, _| view.profile.history_anchor = page.saturating_mul(page_size),
                cx,
            ))
    }

    fn history_row(
        &self,
        game: &Appearance,
        index: usize,
        layout: Layout,
        table: &Table<HistoryColumn>,
        cx: &Context<Self>,
    ) -> Div {
        let match_id = game.game.match_id;
        table.row(cx, |field, frame| {
            let key = field.key();
            let frame = frame.debug_selector(move || format!("history-cell-{key}-{index}"));
            match field {
                HistoryColumn::Hero => {
                    let hero = game.score.hero_id;
                    let name = hero_name(hero);
                    if layout == Layout::Portrait {
                        frame.child(hero_head(hero, name))
                    } else {
                        frame.child(hero_identity(hero, name))
                    }
                }
                HistoryColumn::Match => {
                    frame.child(copy_identifier::match_id("history-match-id", match_id, cx))
                }
                HistoryColumn::Played => {
                    frame.child(Label::new(self.dates.ago(game.game.started_at)).truncate())
                }
                HistoryColumn::Duration => {
                    frame.child(Label::new(Clock(game.game.duration_seconds()).to_string()))
                }
                HistoryColumn::Result => frame.child(OutcomeBadge::new(game.outcome)),
                HistoryColumn::Performance(metric) => frame.child(Label::new(
                    OrMissing(metric.score(&game.score).map(compact)).to_string(),
                )),
            }
        })
    }
}
