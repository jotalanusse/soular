use std::cmp::Ordering;

use gpui_kit::{Pixels, Rems};

use super::hero_name;
use crate::library::PerformanceColumn;
use crate::library::copy_identifier::Identifier;
use crate::library::records::{Appearance, PlayerOutcome};
use crate::table::{Column, Sort, Table};
use crate::theme::{border, size, space};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    Full,
    Compact,
    Portrait,
}

impl Layout {
    pub(super) fn fit(width: Pixels, rem_size: Pixels) -> Self {
        let inset = space::CARD_INSET.to_pixels(rem_size) + border::HAIRLINE;
        let available = width - inset * 2.;
        [Self::Full, Self::Compact]
            .into_iter()
            .find(|layout| layout.minimum_width().to_pixels(rem_size) <= available)
            .unwrap_or(Self::Portrait)
    }

    fn minimum_width(self) -> Rems {
        let gap = space::SECTION_GAP;
        let fields = HistoryColumn::all().map(|column| column.width(self) + gap);
        fields.fold(space::ITEM_GAP * 2., |width, field| width + field) - gap
    }

    pub(super) fn table(self) -> Table<HistoryColumn> {
        let table = Table::new(
            "history",
            HistoryColumn::all().map(|field| field.column(self)),
        );
        if self == Self::Portrait {
            table.column_gap(space::ITEM_GAP)
        } else {
            table
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::library::players) enum HistoryColumn {
    Hero,
    Match,
    Played,
    Duration,
    Result,
    Performance(PerformanceColumn),
}

impl HistoryColumn {
    fn all() -> impl Iterator<Item = Self> {
        [
            Self::Hero,
            Self::Match,
            Self::Played,
            Self::Duration,
            Self::Result,
        ]
        .into_iter()
        .chain(PerformanceColumn::ALL.map(Self::Performance))
    }

    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::Hero => "hero",
            Self::Match => "match",
            Self::Played => "played",
            Self::Duration => "duration",
            Self::Result => "result",
            Self::Performance(metric) => metric.key(),
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Hero => "Hero",
            Self::Match => Identifier::Match.label(),
            Self::Played => "Played",
            Self::Duration => "Duration",
            Self::Result => "Result",
            Self::Performance(metric) => metric.label(),
        }
    }

    fn width(self, layout: Layout) -> Rems {
        let compact = layout != Layout::Full;
        match self {
            Self::Hero if layout == Layout::Portrait => size::MATCH_COMPACT_HERO_WIDTH,
            Self::Hero => size::PLAYER_IDENTITY_WIDTH,
            Self::Match if compact => size::MATCH_COMPACT_ID_WIDTH,
            Self::Match => size::MATCH_ID_WIDTH,
            Self::Played if compact => size::MATCH_COMPACT_AGE_WIDTH,
            Self::Played => size::MATCH_AGE_WIDTH,
            Self::Duration if compact => size::MATCH_COMPACT_DURATION_WIDTH,
            Self::Duration => size::PLAYER_TOTAL_WIDTH,
            Self::Result if compact => size::MATCH_COMPACT_RESULT_WIDTH,
            Self::Performance(metric) if compact => metric.compact_width(),
            Self::Result
            | Self::Performance(
                PerformanceColumn::Kills | PerformanceColumn::Deaths | PerformanceColumn::Assists,
            ) => size::PLAYER_COUNT_WIDTH,
            Self::Performance(
                PerformanceColumn::Healing
                | PerformanceColumn::Damage
                | PerformanceColumn::NetWorth,
            ) => size::PLAYER_NET_WORTH_WIDTH,
        }
    }

    fn column(self, layout: Layout) -> Column<Self> {
        let column = Column::new(self, self.key(), self.label()).min_width(self.width(layout));
        match self {
            Self::Hero | Self::Match => column,
            Self::Played | Self::Duration | Self::Result | Self::Performance(_) => {
                column.descending()
            }
        }
    }
}

impl Sort<HistoryColumn> {
    pub(super) fn compare_games(self, left: &Appearance, right: &Appearance) -> Ordering {
        match self.column {
            HistoryColumn::Hero => self.compare_optional(
                left.score.hero_id.map(|id| hero_name(Some(id))),
                right.score.hero_id.map(|id| hero_name(Some(id))),
            ),
            HistoryColumn::Match => self.compare(left.game.match_id.0, right.game.match_id.0),
            HistoryColumn::Played => {
                self.compare_optional(left.game.started_at, right.game.started_at)
            }
            HistoryColumn::Duration => self.compare(left.game.duration_ms, right.game.duration_ms),
            HistoryColumn::Result => self.compare_optional(won(left.outcome), won(right.outcome)),
            HistoryColumn::Performance(metric) => {
                self.compare_optional(metric.score(&left.score), metric.score(&right.score))
            }
        }
    }
}

impl Default for Sort<HistoryColumn> {
    fn default() -> Self {
        Self {
            column: HistoryColumn::Played,
            is_descending: true,
        }
    }
}

fn won(result: PlayerOutcome) -> Option<bool> {
    match result {
        PlayerOutcome::Win => Some(true),
        PlayerOutcome::Loss => Some(false),
        PlayerOutcome::Unknown => None,
    }
}
