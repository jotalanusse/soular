use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use super::{map_label, winner};
use crate::format::{Clock, MISSING, memory_size};
use crate::library::copy_identifier::{self, Identifier};
use crate::library::query::{MatchPage, ScoreOrigin};
use crate::library::records::{MatchColumn, SavedMatch};
use crate::library::{Library, MatchList, Route, column, empty_list, table_panel};
use crate::table::{Column, Table};
use crate::theme::{size, space};

impl MatchColumn {
    fn table() -> Table<Self> {
        Table::new(
            "matches",
            [
                Column::new(Self::Match, "match", Identifier::Match.label())
                    .min_width(size::MATCH_ID_WIDTH),
                Column::new(Self::Played, "played", "Played")
                    .min_width(size::MATCH_AGE_WIDTH)
                    .descending(),
                Column::new(Self::Map, "map", "Map").min_width(size::MATCH_MAP_WIDTH),
                Column::new(Self::Version, "version", "Version")
                    .min_width(size::MATCH_VERSION_WIDTH)
                    .descending(),
                Column::new(Self::Duration, "duration", "Duration")
                    .min_width(size::MATCH_DURATION_WIDTH)
                    .descending(),
                Column::new(Self::Winner, "winner", "Winner")
                    .min_width(size::MATCH_WINNER_WIDTH)
                    .leading_gap(space::ITEM_GAP),
                Column::new(Self::Size, "size", "Size")
                    .min_width(size::MATCH_FILE_SIZE_WIDTH)
                    .descending(),
                Column::new(Self::Actions, "actions", "Actions")
                    .width(size::CONTROL * 2. + space::ITEM_GAP)
                    .leading_gap(space::ITEM_GAP)
                    .unsortable(),
            ],
        )
    }
}

impl Library {
    pub(in crate::library) fn matches(
        &self,
        page: &MatchPage,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let body = column().flex_grow(1.);
        let card = table_panel("match-table", cx);
        let list = page.list.clone();
        let page_size = self.loaded_page_size;
        let pager = Self::pagination(
            page.list.first_row / page_size,
            &page.games,
            move |page| {
                Route::Matches(MatchList {
                    first_row: page.saturating_mul(page_size.get()),
                    ..list.clone()
                })
            },
            cx,
        );
        if page.games.rows.is_empty() {
            return body.child(card.child(empty_list(
                &page.search,
                "Enable match history, then open a replay or add a watched directory in Settings.",
                "No matches found",
                cx,
            ))).child(pager);
        }
        let table = MatchColumn::table();
        let header = table.sortable(
            page.list.sort,
            |view, sort, cx| {
                if let Route::Matches(list) = &view.route {
                    let list = MatchList {
                        sort,
                        first_row: 0,
                        player: list.player.clone(),
                    };
                    view.show(Route::Matches(list), cx);
                }
            },
            cx,
        );
        let height = crate::table::row_height(window);
        let rows = page
            .games
            .rows
            .iter()
            .take(self.page_size.get())
            .enumerate()
            .map(|(index, game)| self.match_row(page, game, index, &table, cx).h(height));
        body.child(card.child(header.flex_none()).children(rows))
            .child(pager)
    }

    fn match_row(
        &self,
        page: &MatchPage,
        game: &SavedMatch,
        index: usize,
        table: &Table<MatchColumn>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let route = Route::Score(game.match_id, ScoreOrigin::Matches(page.list.clone()));
        let file = self.recording(&page.files, game);
        let match_id = game.match_id.0;
        table
            .row(cx, |key, frame| match key {
                MatchColumn::Match => {
                    frame.child(copy_identifier::match_id("match-id", game.match_id, cx))
                }
                MatchColumn::Played => {
                    frame.child(Label::new(self.dates.ago(game.started_at)).truncate())
                }
                MatchColumn::Map => {
                    frame.child(Label::new(map_label(&game.map).to_owned()).truncate())
                }
                MatchColumn::Version => {
                    frame.child(Label::new(game.game_version.0.to_string()).truncate())
                }
                MatchColumn::Duration => {
                    frame.child(Label::new(Clock(game.duration_seconds()).to_string()).truncate())
                }
                MatchColumn::Winner => frame.child(winner(game.winner, index)),
                MatchColumn::Size => frame.child(
                    Label::new(file.map_or_else(
                        || MISSING.to_owned(),
                        |file| memory_size(file.size_bytes.unsigned_abs()).to_string(),
                    ))
                    .truncate(),
                ),
                MatchColumn::Actions => frame
                    .debug_selector(move || format!("match-actions-{index}"))
                    .children(file.map(|file| self.file_actions(index, file, cx))),
            })
            .flex_none()
            .id(("saved-match", match_id))
            .debug_selector(move || format!("saved-match-{index}"))
            .cursor_pointer()
            .hover(|row| row.bg(cx.theme().secondary))
            .on_click(cx.listener(move |view, _, _, cx| view.show(route.clone(), cx)))
    }
}
