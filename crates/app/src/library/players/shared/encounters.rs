use gpui_kit::component::{ActiveTheme as _, button::Button, label::Label};
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, Pixels, Rems, Styled as _,
};

use super::{Content, Side};
use crate::format::{Clock, MISSING};
use crate::library::copy_identifier::{self, Identifier};
use crate::library::players::{heading, hero_head, hero_name, note, pane};
use crate::library::records::{Appearance, Peer, PlayerDetail, SharedGame};
use crate::library::{Library, column};
use crate::outcome_badge::OutcomeBadge;
use crate::table::{Column, Page, RowAction, Sort, Table};
use crate::theme::{border, size, space};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::library::players) enum EncounterColumn {
    Players,
    Match,
    Played,
    Duration,
    Result,
}

impl EncounterColumn {
    const FIELDS: [(Self, &'static str, Rems); 5] = [
        (Self::Players, "Players", size::PROFILE_RECORD_WIDTH),
        (Self::Match, Identifier::Match.label(), size::MATCH_ID_WIDTH),
        (Self::Played, "Played", size::MATCH_AGE_WIDTH),
        (Self::Duration, "Duration", size::PLAYER_TOTAL_WIDTH),
        (Self::Result, "Result", size::PROFILE_COUNT_WIDTH),
    ];

    const fn key(self) -> &'static str {
        match self {
            Self::Players => "players",
            Self::Match => "match",
            Self::Played => "played",
            Self::Duration => "duration",
            Self::Result => "result",
        }
    }

    fn table() -> Table<Self> {
        Table::new(
            "encounters",
            Self::FIELDS.map(|(field, title, width)| {
                let column = Column::new(field, field.key(), title).min_width(width);
                match field {
                    Self::Players | Self::Result => column.unsortable(),
                    Self::Match => column,
                    Self::Played | Self::Duration => column.descending(),
                }
            }),
        )
    }

    fn pane_width(rem: Pixels) -> Pixels {
        let inset = space::CARD_INSET + space::ITEM_GAP;
        let gap = space::SECTION_GAP;
        let fields = Self::FIELDS.map(|(_, _, width)| width + gap);
        let width = fields
            .into_iter()
            .fold(inset * 2., |sum, field| sum + field)
            - gap;
        width.to_pixels(rem) + border::HAIRLINE * 2.
    }
}

impl Sort<EncounterColumn> {
    pub(super) fn order_games(self, games: &mut [SharedGame], appearances: &[Appearance]) {
        games.sort_unstable_by(|a, b| {
            let left = &appearances[a.appearance].game;
            let right = &appearances[b.appearance].game;
            match self.column {
                EncounterColumn::Match => self.compare(left.match_id.0, right.match_id.0),
                EncounterColumn::Duration => self.compare(left.duration_ms, right.duration_ms),
                EncounterColumn::Played => self.compare_optional(left.started_at, right.started_at),
                EncounterColumn::Players | EncounterColumn::Result => std::cmp::Ordering::Equal,
            }
            .then_with(|| a.appearance.cmp(&b.appearance))
        });
    }
}

impl Default for Sort<EncounterColumn> {
    fn default() -> Self {
        Self {
            column: EncounterColumn::Played,
            is_descending: true,
        }
    }
}

impl Library {
    pub(super) fn encounters(&self, detail: &PlayerDetail, peer: &Peer, cx: &Context<Self>) -> Div {
        let selected = self.profile.side;
        let page_size = self.profile.shared_layout.encounters();
        let page = self.profile.encounter_anchor / page_size;
        let meetings = &peer.games;
        let games = if selected == Side::All {
            Page::from_iter(meetings.iter(), page, page_size)
        } else {
            Page::from_iter(
                meetings.iter().filter(|game| selected.matches(game)),
                page,
                page_size,
            )
        };
        let table = EncounterColumn::table();
        let player = match &peer.partner.name {
            Some(name) => format!("Player “{name}”"),
            None => format!("Player {MISSING}"),
        };
        let title = heading(player).debug_selector(|| "encounter-title".into());
        let header = table
            .sortable(
                self.profile.encounter_sort,
                |view, sort, cx| {
                    view.profile.encounter_sort = sort;
                    view.profile.encounter_anchor = 0;
                    if let Some(Ok(Content::Player(_, detail, _))) = &mut view.content {
                        view.profile.prepare_encounters(detail);
                    }
                    cx.notify();
                },
                cx,
            )
            .debug_selector(|| "encounter-headings".into());
        let rows = games.rows.iter().enumerate().map(|(index, encounter)| {
            let game = &detail.appearances[encounter.appearance];
            self.encounter_row(&table, index, game, encounter, cx)
        });
        pane(cx)
            .debug_selector(|| "shared-encounters".into())
            .min_w(EncounterColumn::pane_width(cx.theme().font_size))
            .min_h(self.profile.shared_layout.height)
            .child(title)
            .child(column().flex_grow(1.).gap_0().child(header).children(rows))
            .child(crate::table::pagination(
                "encounters",
                page,
                &games,
                move |view, page, _| view.profile.encounter_anchor = page.saturating_mul(page_size),
                cx,
            ))
    }

    fn encounter_row(
        &self,
        table: &Table<EncounterColumn>,
        index: usize,
        game: &Appearance,
        encounter: &SharedGame,
        cx: &Context<Self>,
    ) -> Button {
        let row = table.row(cx, |field, frame| {
            let key = field.key();
            let frame = frame.debug_selector(move || format!("encounter-cell-{key}-{index}"));
            match field {
                EncounterColumn::Players => {
                    let hero = game.score.hero_id;
                    let other = encounter.hero_id;
                    frame
                        .gap(space::ITEM_GAP)
                        .child(hero_head(
                            hero,
                            game.score
                                .name
                                .as_deref()
                                .unwrap_or_else(|| hero_name(hero)),
                        ))
                        .child(note(if encounter.is_teammate { "+" } else { "vs" }, cx))
                        .child(hero_head(other, hero_name(other)))
                }
                EncounterColumn::Match => frame.child(copy_identifier::match_id(
                    "encounter-match-id",
                    game.game.match_id,
                    cx,
                )),
                EncounterColumn::Played => {
                    frame.child(Label::new(self.dates.ago(game.game.started_at)).truncate())
                }
                EncounterColumn::Duration => {
                    frame.child(Label::new(Clock(game.game.duration_seconds()).to_string()))
                }
                EncounterColumn::Result => frame.child(OutcomeBadge::new(game.outcome)),
            }
        });
        let id = game.game.match_id;
        RowAction::Navigate(Self::open_match)
            .button(("encounter-game", id.0), id, cx)
            .debug_selector(move || format!("encounter-{index}"))
            .child(row)
    }
}
