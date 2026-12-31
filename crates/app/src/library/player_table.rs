use gpui_kit::component::{ActiveTheme as _, button::Button, label::Label, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Div, FontWeight, InteractiveElement as _, ParentElement as _, Rems, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

use super::copy_identifier::{self, Identifier};
use super::players::{hero_head, win_rate};
use super::records::{PlayerColumn, PlayerPage, SavedPlayer};
use super::{Library, PerformanceColumn, Route, column, empty_list, line, table_panel};
use crate::format::{Compact, Count, MISSING, OrMissing};
use crate::table::{Column, RowAction, Table};
use crate::theme::{
    self, border, size, space,
    text::{TextRole, TextStyled as _},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlayerLayout {
    Inline,
    WithoutIdentifiers,
    Compact,
}

impl PlayerLayout {
    fn layout(window: &Window, cx: &App) -> Self {
        let rem_size = window.rem_size();
        let inset = space::CARD_INSET.to_pixels(rem_size) + border::HAIRLINE;
        let width = crate::app::content_width(window, cx) - inset * 2.;
        [Self::Inline, Self::WithoutIdentifiers]
            .into_iter()
            .find(|layout| layout.minimum_width().to_pixels(rem_size) <= width)
            .unwrap_or(Self::Compact)
    }

    fn minimum_width(self) -> Rems {
        let gap = space::SECTION_GAP;
        let fields = self.columns().map(|column| column.width(self) + gap);
        fields.fold(space::ITEM_GAP * 2., |width, field| width + field) - gap
    }

    fn columns(self) -> impl Iterator<Item = PlayerColumn> {
        PlayerColumn::all().filter(move |column| {
            self == Self::Inline
                || !matches!(column, PlayerColumn::SteamId | PlayerColumn::FriendCode)
        })
    }

    fn table(self) -> Table<PlayerColumn> {
        let columns = self.columns().map(|column| column.specification(self));
        Table::new("player", columns)
    }
}

impl PerformanceColumn {
    pub(super) fn compact_width(self) -> Rems {
        match self {
            Self::Kills => size::PLAYER_COMPACT_KILLS_WIDTH,
            Self::Deaths | Self::Assists => size::PLAYER_COMPACT_COUNT_WIDTH,
            Self::Healing | Self::Damage => size::PLAYER_COMPACT_TOTAL_WIDTH,
            Self::NetWorth => size::PLAYER_COMPACT_NET_WORTH_WIDTH,
        }
    }
}

impl PlayerColumn {
    fn all() -> impl Iterator<Item = Self> {
        [
            Self::Name,
            Self::SteamId,
            Self::FriendCode,
            Self::Matches,
            Self::Wins,
            Self::Losses,
            Self::WinRate,
        ]
        .into_iter()
        .chain(PerformanceColumn::ALL.map(Self::Performance))
    }

    fn width(self, layout: PlayerLayout) -> Rems {
        match self {
            Self::Name => size::PLAYER_IDENTITY_WIDTH,
            Self::SteamId => size::PLAYER_STEAM_ID_WIDTH,
            Self::FriendCode => size::PLAYER_FRIEND_CODE_WIDTH,
            Self::Matches | Self::Losses if layout == PlayerLayout::Compact => {
                size::PLAYER_COMPACT_COUNT_WIDTH
            }
            Self::Wins if layout == PlayerLayout::Compact => size::PLAYER_COMPACT_RECORD_WIDTH,
            Self::WinRate if layout == PlayerLayout::Compact => size::PROFILE_PERCENT_WIDTH,
            Self::Performance(metric) if layout == PlayerLayout::Compact => metric.compact_width(),
            Self::Matches
            | Self::Wins
            | Self::Losses
            | Self::Performance(
                PerformanceColumn::Kills | PerformanceColumn::Deaths | PerformanceColumn::Assists,
            ) => size::PLAYER_COUNT_WIDTH,
            Self::WinRate
            | Self::Performance(PerformanceColumn::Healing | PerformanceColumn::Damage) => {
                size::PLAYER_TOTAL_WIDTH
            }
            Self::Performance(PerformanceColumn::NetWorth) => size::PLAYER_NET_WORTH_WIDTH,
        }
    }

    fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::Name => ("name", "Player"),
            Self::SteamId => ("steam-id", Identifier::Steam.label()),
            Self::FriendCode => ("friend-code", Identifier::FriendCode.label()),
            Self::Matches => ("matches", "Games"),
            Self::Wins => ("wins", "Wins"),
            Self::Losses => ("losses", "Losses"),
            Self::WinRate => ("win-rate", "Win rate"),
            Self::Performance(metric) => (metric.key(), metric.label()),
        }
    }

    fn specification(self, layout: PlayerLayout) -> Column<Self> {
        let (key, label) = self.labels();
        let column = Column::new(self, key, label);
        let width = self.width(layout);
        match self {
            Self::Name => column,
            Self::SteamId | Self::FriendCode => column.width(width),
            Self::Matches | Self::Wins | Self::Losses | Self::WinRate | Self::Performance(_) => {
                column.width(width).descending()
            }
        }
    }

    fn value(self, frame: Div, player: &SavedPlayer, index: usize, cx: &App) -> Div {
        let (key, label) = self.labels();
        let frame = frame.when(self != Self::Name, |frame| {
            frame.debug_selector(move || format!("player-{key}-{index}"))
        });
        let value = match self {
            Self::Name => return frame.child(identity(player, index, cx)),
            Self::SteamId => {
                return frame.child(copy_identifier::button(
                    key,
                    Identifier::Steam,
                    player.steam_id.to_string(),
                    cx,
                ));
            }
            Self::FriendCode => {
                return frame.child(copy_identifier::button(
                    key,
                    Identifier::FriendCode,
                    player.steam_id.account_id().to_string(),
                    cx,
                ));
            }
            Self::WinRate => {
                return frame.child(win_rate(player.wins, player.losses));
            }
            Self::Matches => Some(player.match_count),
            Self::Wins => Some(player.wins),
            Self::Losses => Some(player.losses),
            Self::Performance(metric) => metric.player(player),
        };
        let number_label = Label::new(OrMissing(value.map(compact)).to_string())
            .id(key)
            .when(self == Self::Wins, |cell| {
                cell.text_color(theme::color::healthy())
            })
            .when(self == Self::Losses, |cell| {
                cell.text_color(theme::color::critical())
            });
        if let Some(number) = value.filter(|&value| value >= 1_000) {
            let description = format!("{label}  {}", Count(number));
            frame.child(
                div()
                    .id(SharedString::from(format!("player-{key}-{}", player.id)))
                    .tooltip(move |window, cx| Tooltip::new(description.clone()).build(window, cx))
                    .child(number_label),
            )
        } else {
            frame.child(number_label)
        }
    }
}

impl Library {
    pub(super) fn player_table(
        &self,
        page: &PlayerPage,
        search: &str,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let body = column().flex_grow(1.);
        let card = table_panel("player-table", cx);
        let pages = Self::pagination(page.page_number, &page.players, Route::Players, cx);
        if page.total_count == 0 {
            return body.child(card.child(empty_list(
                search,
                "No identified players yet. Open a replay or add a watched directory in Settings.",
                "No players found",
                cx,
            ))).child(pages);
        }
        let layout = PlayerLayout::layout(window, cx);
        let row_height = crate::table::row_height(window);
        let table = layout.table();
        let header = table.sortable(
            page.sort,
            |view, sort, cx| {
                view.player_sort = sort;
                view.show(Route::Players(0), cx);
            },
            cx,
        );
        let rows = page
            .players
            .rows
            .iter()
            .take(self.page_size.get())
            .enumerate()
            .map(|(index, player)| {
                let cells = table.row(cx, |column, frame| column.value(frame, player, index, cx));
                player_row(player, index, cells, cx)
                    .flex_none()
                    .h(row_height)
            });
        body.child(card.child(header.flex_none()).children(rows))
            .child(pages)
    }
}

pub(super) fn compact(value: u64) -> String {
    if let Ok(value) = i64::try_from(value) {
        Compact { value, decimals: 1 }.to_string()
    } else {
        Count(value).to_string()
    }
}

fn player_row(player: &SavedPlayer, index: usize, cells: Div, cx: &Context<Library>) -> Button {
    let id = player.id.clone();
    let button_id = SharedString::from(format!("library-player-{id}"));
    RowAction::Navigate(|view: &mut Library, id, cx| view.show(Route::Player(id), cx))
        .button(button_id, id, cx)
        .debug_selector(move || format!("library-player-{index}"))
        .child(cells)
}

fn identity(player: &SavedPlayer, index: usize, cx: &App) -> Div {
    let name = player.name.as_deref().unwrap_or(MISSING);
    let label = div()
        .debug_selector(move || format!("player-name-{index}"))
        .min_w_0()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .child(Label::new(name.to_owned()).truncate());
    let names = column()
        .flex_1()
        .gap_0()
        .text_role(TextRole::Figure)
        .when(player.matched_name.is_some(), |names| {
            names.line_height(size::PORTRAIT / 2.)
        })
        .child(label)
        .when_some(player.matched_name.as_ref(), |names, alias| {
            names.child(
                div()
                    .truncate()
                    .text_role(TextRole::Note)
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Also {alias}")),
            )
        });
    let id = player.id.clone();
    line()
        .debug_selector(move || format!("player-identity-{id}"))
        .child(hero_head(player.hero_id, name))
        .child(names)
}
