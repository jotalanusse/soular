use gpui_kit::component::label::Label;
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _,
};

use super::{Content, Side, peers::sort_names, person};
use crate::library::Library;
use crate::library::players::{column, compact, heading, note, pane, win_rate};
use crate::library::records::{Outcomes, Partner};
use crate::table::{Column, RowAction, Sort, Table};
use crate::theme::{self, size};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::library::players) enum LeaderColumn {
    Player,
    Games,
    Wins,
    Losses,
    WinRate,
}

impl Sort<LeaderColumn> {
    pub(super) fn order_leaders(self, players: &mut [Partner], side: Side) {
        if self.column == LeaderColumn::Player {
            sort_names(players, self, |player| player);
            return;
        }
        players.sort_by(|left, right| {
            let a = side.record(left);
            let b = side.record(right);
            match self.column {
                LeaderColumn::Player | LeaderColumn::Games => {
                    self.compare(a.match_count, b.match_count)
                }
                LeaderColumn::Wins => self.compare(a.wins, b.wins),
                LeaderColumn::Losses => self.compare(a.losses, b.losses),
                LeaderColumn::WinRate => {
                    self.compare_ratio((a.wins, a.wins + a.losses), (b.wins, b.wins + b.losses))
                }
            }
            .then_with(|| b.match_count.cmp(&a.match_count))
            .then_with(|| left.id.cmp(&right.id))
        });
    }
}

impl Default for Sort<LeaderColumn> {
    fn default() -> Self {
        Self {
            column: LeaderColumn::Games,
            is_descending: true,
        }
    }
}

impl LeaderColumn {
    fn table(id: &'static str) -> Table<Self> {
        Table::new(
            id,
            [
                Column::new(Self::Player, "player", "Player"),
                Column::new(Self::Games, "games", "Games")
                    .width(size::PLAYER_COUNT_WIDTH)
                    .descending(),
                Column::new(Self::Wins, "wins", "Wins")
                    .width(size::PLAYER_COUNT_WIDTH)
                    .descending(),
                Column::new(Self::Losses, "losses", "Losses")
                    .width(size::PLAYER_COUNT_WIDTH)
                    .descending(),
                Column::new(Self::WinRate, "win-rate", "Win rate")
                    .width(size::PLAYER_TOTAL_WIDTH)
                    .descending(),
            ],
        )
    }

    fn value(self, frame: Div, peer: &Partner, record: Outcomes) -> Div {
        let value = match self {
            Self::Player => return frame.child(person(peer)),
            Self::Games => Label::new(compact(record.match_count)),
            Self::Wins => Label::new(compact(record.wins)).text_color(theme::color::healthy()),
            Self::Losses => Label::new(compact(record.losses)).text_color(theme::color::critical()),
            Self::WinRate => win_rate(record.wins, record.losses),
        };
        frame.child(value.truncate())
    }
}

impl Library {
    pub(in crate::library::players) fn leaders(
        &self,
        title: &'static str,
        players: &[Partner],
        side: Side,
        cx: &Context<Self>,
    ) -> Div {
        let card = pane(cx).child(heading(title));
        if players.is_empty() {
            return card.child(note("No shared games with identified players.", cx));
        }
        let (id, sort) = if side == Side::With {
            ("teammates", self.profile.teammate_sort)
        } else {
            ("opponents", self.profile.opponent_sort)
        };
        let table = LeaderColumn::table(id);
        let header = table.sortable(
            sort,
            move |view, sort, cx| {
                if let Some(Ok(Content::Player(_, detail, _))) = &mut view.content {
                    if side == Side::With {
                        view.profile.teammate_sort = sort;
                        sort.order_leaders(&mut detail.teammates, side);
                    } else {
                        view.profile.opponent_sort = sort;
                        sort.order_leaders(&mut detail.opponents, side);
                    }
                    cx.notify();
                }
            },
            cx,
        );
        let rows = players.iter().enumerate().map(|(index, peer)| {
            let record = side.record(peer);
            let id = peer.id.clone();
            let position = peer.position;
            let button_id = SharedString::from(format!("leader-{}-{id}", side.key()));
            RowAction::Navigate(|view: &mut Self, (position, id, side), cx| {
                view.select_peer(position, id, side);
                view.scroll.set_offset(gpui_kit::Point::default());
                cx.notify();
            })
            .button(button_id, (position, id, side), cx)
            .debug_selector(move || format!("leader-{}-{index}", side.key()))
            .child(table.row(cx, |field, frame| field.value(frame, peer, record)))
        });
        card.child(column().gap_0().child(header).children(rows))
    }
}
