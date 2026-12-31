use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::{App, Div, InteractiveElement as _, ParentElement as _, Pixels, Styled as _};

use super::{
    column, compact, heading, hero_head, hero_identity, hero_name, note, panel, percentage,
    win_rate,
};
use crate::format::{Count, OrMissing};
use crate::library::records::{HeroRecord, PerformanceColumn, PlayerDetail};
use crate::table::{Column, Table};
use crate::theme::{self, size, space};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Hero,
    Share,
    Games,
    Wins,
    Losses,
    WinRate,
    Total(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Standard,
    Compact,
    Portrait,
}

impl Layout {
    fn fit(width: Pixels, rem: Pixels) -> (Self, Table<Field>) {
        for layout in [Self::Standard, Self::Compact] {
            let table = layout.table();
            if table.fits_panel(width, rem) {
                return (layout, table);
            }
        }
        (Self::Portrait, Self::Portrait.table())
    }

    fn table(self) -> Table<Field> {
        let compact = matches!(self, Self::Compact | Self::Portrait);
        let identity = if self == Self::Portrait {
            size::MATCH_COMPACT_HERO_WIDTH
        } else {
            size::PLAYER_IDENTITY_WIDTH
        };
        let (record_width, gap) = if compact {
            (size::PLAYER_COMPACT_RECORD_WIDTH, space::ITEM_GAP)
        } else {
            (size::PROFILE_COUNT_WIDTH, space::SECTION_GAP)
        };
        let summary = [
            Column::new(Field::Hero, "hero", "Hero").min_width(identity),
            Column::new(Field::Share, "share", "Share of games").width(size::HERO_SHARE_WIDTH),
            Column::new(Field::Games, "games", "Games").min_width(record_width),
            Column::new(Field::Wins, "wins", "Wins").min_width(record_width),
            Column::new(Field::Losses, "losses", "Losses").min_width(record_width),
            Column::new(Field::WinRate, "win-rate", "Win rate")
                .min_width(size::PROFILE_PERCENT_WIDTH),
        ];
        let (count_width, value_width) = if compact {
            (size::PROFILE_COUNT_WIDTH, size::PLAYER_COMPACT_TOTAL_WIDTH)
        } else {
            (size::PLAYER_COUNT_WIDTH, size::PLAYER_TOTAL_WIDTH)
        };
        let totals = PerformanceColumn::ALL
            .into_iter()
            .enumerate()
            .map(|(index, metric)| {
                let width = match metric {
                    PerformanceColumn::Kills
                    | PerformanceColumn::Deaths
                    | PerformanceColumn::Assists => count_width,
                    PerformanceColumn::Healing
                    | PerformanceColumn::Damage
                    | PerformanceColumn::NetWorth => value_width,
                };
                Column::new(Field::Total(index), metric.key(), metric.label()).min_width(width)
            });
        Table::new("profile-hero", summary.into_iter().chain(totals)).column_gap(gap)
    }

    fn row(
        self,
        table: &Table<Field>,
        hero: &HeroRecord,
        index: usize,
        total: u64,
        cx: &App,
    ) -> Div {
        let record = hero.record;
        table
            .row(cx, |field, frame| match field {
                Field::Hero => {
                    let name = hero_name(hero.hero_id);
                    let identity = if self == Self::Portrait {
                        hero_head(hero.hero_id, name)
                    } else {
                        hero_identity(hero.hero_id, name)
                    };
                    frame
                        .debug_selector(move || format!("profile-hero-name-{index}"))
                        .child(identity)
                }
                Field::Share => frame.child(
                    Label::new(percentage(record.match_count, total))
                        .text_color(cx.theme().foreground),
                ),
                Field::Games => frame.child(Label::new(Count(record.match_count).to_string())),
                Field::Wins => frame.child(
                    Label::new(Count(record.wins).to_string()).text_color(theme::color::healthy()),
                ),
                Field::Losses => frame.child(
                    Label::new(Count(record.losses).to_string())
                        .text_color(theme::color::critical()),
                ),
                Field::WinRate => frame.child(win_rate(record.wins, record.losses)),
                Field::Total(slot) => frame.child(Label::new(
                    OrMissing(hero.totals[slot].map(compact)).to_string(),
                )),
            })
            .debug_selector(move || format!("hero-row-{index}"))
    }
}

pub(super) fn played(detail: &PlayerDetail, width: Pixels, rem: Pixels, cx: &App) -> Div {
    let card =
        panel(cx).child(heading("Heroes played").debug_selector(|| "profile-hero-title".into()));
    if detail.heroes.is_empty() {
        return card.child(note("No games recorded.", cx));
    }
    let (layout, table) = Layout::fit(width, rem);
    let header = table
        .headings()
        .debug_selector(|| "profile-hero-labels".into());
    let total = detail.appearances.len() as u64;
    let rows = detail
        .heroes
        .iter()
        .enumerate()
        .map(|(index, hero)| layout.row(&table, hero, index, total, cx));
    card.child(column().gap_0().child(header).children(rows))
}
