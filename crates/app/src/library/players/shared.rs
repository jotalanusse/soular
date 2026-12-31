mod encounters;
mod layout;
mod leaders;
mod peers;

use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div,
};

use super::{Content, Library, Profile, Tab, column, compact, heading, hero_identity, note, pane};
use crate::format::MISSING;
use crate::library::records::{Outcomes, Partner, PlayerDetail, SharedGame};
use crate::table::{Page, Sort, Table};
use crate::theme::{
    self, size, space,
    text::{TextRole, TextStyled as _},
};

pub(super) use encounters::EncounterColumn;
pub(super) use layout::SharedLayout;
pub(super) use leaders::LeaderColumn;
pub(super) use peers::PeerColumn;

#[derive(Clone, Default)]
pub(super) struct PeerSelection {
    position: usize,
    id: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Side {
    #[default]
    All,
    With,
    Against,
}

impl Side {
    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::With => "with",
            Self::Against => "against",
        }
    }

    fn matches(self, game: &SharedGame) -> bool {
        match self {
            Self::All => true,
            Self::With => game.is_teammate,
            Self::Against => !game.is_teammate,
        }
    }

    fn record(self, peer: &Partner) -> Outcomes {
        match self {
            Self::All => Outcomes {
                match_count: peer.with.match_count + peer.against.match_count,
                wins: peer.with.wins + peer.against.wins,
                losses: peer.with.losses + peer.against.losses,
            },
            Self::With => peer.with,
            Self::Against => peer.against,
        }
    }
}

impl Profile {
    pub(in crate::library) fn order_shared(&mut self, detail: &mut PlayerDetail) {
        if self.peer_sort != Sort::default() {
            self.peer_sort.order_peers(&mut detail.peers);
        }
        if self.teammate_sort != Sort::default() {
            self.teammate_sort
                .order_leaders(&mut detail.teammates, Side::With);
        }
        if self.opponent_sort != Sort::default() {
            self.opponent_sort
                .order_leaders(&mut detail.opponents, Side::Against);
        }
        self.prepare_encounters(detail);
    }

    fn prepare_encounters(&mut self, detail: &mut PlayerDetail) {
        let peers = &mut detail.peers;
        if let Some(id) = &self.peer.id
            && peers
                .get(self.peer.position)
                .is_none_or(|peer| peer.partner.id != *id)
        {
            if let Some(index) = peers.iter().position(|peer| peer.partner.id == *id) {
                self.peer.position = index;
            } else {
                self.peer = PeerSelection::default();
                self.side = Side::All;
                self.encounter_anchor = 0;
            }
        }
        if let Some(peer) = peers.get_mut(self.peer.position) {
            self.encounter_sort
                .order_games(&mut peer.games, &detail.appearances);
            if self.encounter_anchor as u64 >= self.side.record(&peer.partner).match_count {
                self.encounter_anchor = 0;
            }
        }
    }
}

impl Library {
    fn select_peer(&mut self, position: usize, id: String, side: Side) {
        self.profile.tab = Tab::Shared;
        self.profile.peer = PeerSelection {
            position,
            id: Some(id),
        };
        self.profile.side = side;
        self.profile.encounter_anchor = 0;
        if let Some(Ok(Content::Player(_, detail, _))) = &mut self.content {
            self.profile.prepare_encounters(detail);
        }
    }

    pub(super) fn shared(&self, detail: &PlayerDetail, cx: &Context<Self>) -> Div {
        let Some(current) = detail.peers.get(self.profile.peer.position) else {
            return super::panel(cx)
                .child(heading("Shared matches"))
                .child(note("No shared matches with identified players.", cx));
        };
        let page_size = self.profile.shared_layout.peer_page_size();
        let page = self.profile.peer.position / page_size;
        let peers = Page::from_iter(detail.peers.iter(), page, page_size);
        let table = PeerColumn::table();
        let header = table
            .sortable(
                self.profile.peer_sort,
                |view, sort, cx| {
                    view.profile.peer_sort = sort;
                    if let Some(Ok(Content::Player(_, detail, _))) = &mut view.content {
                        sort.order_peers(&mut detail.peers);
                        if view.profile.peer.id.is_none() {
                            view.profile.encounter_anchor = 0;
                        }
                        view.profile.prepare_encounters(detail);
                    }
                    cx.notify();
                },
                cx,
            )
            .debug_selector(|| "peer-headings".into());
        let rows = peers.rows.iter().enumerate().map(|(index, entry)| {
            self.peer_row(&table, &entry.partner, index, &current.partner.id, cx)
        });
        let list = pane(cx)
            .debug_selector(|| "shared-list".into())
            .min_h(self.profile.shared_layout.height)
            .child(heading("Shared matches").debug_selector(|| "shared-title".into()))
            .child(column().flex_grow(1.).gap_0().child(header).children(rows))
            .child(crate::table::pagination(
                "peers",
                page,
                &peers,
                move |view, page, _| {
                    let position = page.saturating_mul(page_size);
                    if let Some(Ok(Content::Player(_, detail, _))) = &view.content
                        && let Some(peer) = detail.peers.get(position)
                    {
                        view.select_peer(position, peer.partner.id.clone(), Side::All);
                    }
                },
                cx,
            ));
        self.shared_panes(cx)
            .child(list)
            .child(self.encounters(detail, current, cx))
    }

    fn peer_row(
        &self,
        table: &Table<PeerColumn>,
        peer: &Partner,
        index: usize,
        current: &str,
        cx: &Context<Self>,
    ) -> Div {
        let selected = peer.id == current;
        let highlight = cx
            .theme()
            .foreground
            .opacity(theme::opacity::SELECTION_LAYER);
        table
            .row(cx, |field, frame| {
                let side = match field {
                    PeerColumn::Player => {
                        return frame.child(
                            Self::peer_button(peer, Side::All, index, cx)
                                .w_full()
                                .child(person(peer)),
                        );
                    }
                    PeerColumn::Games => {
                        return frame
                            .child(Label::new(compact(Side::All.record(peer).match_count)));
                    }
                    PeerColumn::With => Side::With,
                    PeerColumn::Against => Side::Against,
                };
                let record = side.record(peer);
                if record.match_count == 0 {
                    return frame.pl(space::ITEM_GAP).child(note(MISSING, cx));
                }
                frame
                    .when(selected && self.profile.side == side, |slot| {
                        slot.rounded(theme::border::SMALL_RADIUS).bg(highlight)
                    })
                    .child(
                        Self::peer_button(peer, side, index, cx)
                            .w_full()
                            .px(space::ITEM_GAP)
                            .child(record_pair(record)),
                    )
            })
            .debug_selector(move || format!("peer-row-{index}"))
            .when(selected, |row| row.bg(highlight))
    }

    fn peer_button(peer: &Partner, side: Side, index: usize, cx: &Context<Self>) -> Button {
        let position = peer.position;
        let id = peer.id.clone();
        let key = side.key();
        Button::new(SharedString::from(format!("peer-{key}-{id}")))
            .debug_selector(move || format!("peer-{key}-{index}"))
            .ghost()
            .cursor_pointer()
            .p_0()
            .h(size::PRIMARY_CONTROL)
            .on_click(cx.listener(move |view, _, _, cx| {
                let next =
                    if view.profile.peer.id.as_ref() == Some(&id) && view.profile.side == side {
                        Side::All
                    } else {
                        side
                    };
                view.select_peer(position, id.clone(), next);
                cx.notify();
            }))
    }
}

fn person(peer: &Partner) -> Div {
    let name = peer.name.as_deref().unwrap_or(MISSING);
    hero_identity(peer.hero_id, name).flex_1()
}

fn record_pair(record: Outcomes) -> Div {
    let wins = if record.wins == 1 { "win" } else { "wins" };
    let losses = if record.losses == 1 { "loss" } else { "losses" };
    let reading = |value, unit: &str| {
        Label::new(format!("{} {unit}", compact(value)))
            .line_height(size::PRIMARY_CONTROL * 0.5)
            .text_role(TextRole::Note)
            .truncate()
    };
    div()
        .flex()
        .flex_col()
        .w_full()
        .items_start()
        .child(reading(record.wins, wins).text_color(theme::color::healthy()))
        .child(reading(record.losses, losses).text_color(theme::color::critical()))
}
