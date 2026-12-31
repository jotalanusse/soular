use std::cmp::Reverse;

use crate::library::records::{Partner, Peer};
use crate::table::{Column, Sort, Table};
use crate::theme::{size, space};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::library::players) enum PeerColumn {
    Player,
    With,
    Against,
    Games,
}

impl PeerColumn {
    pub(super) fn table() -> Table<Self> {
        Table::new(
            "peers",
            [
                Column::new(Self::Player, "player", "Player"),
                Column::new(Self::With, "with", "With")
                    .label("Wins with this player")
                    .heading_inset(space::ITEM_GAP)
                    .width(size::PROFILE_RECORD_WIDTH)
                    .descending(),
                Column::new(Self::Against, "against", "Against")
                    .label("Wins against this player")
                    .heading_inset(space::ITEM_GAP)
                    .width(size::PROFILE_RECORD_WIDTH)
                    .descending(),
                Column::new(Self::Games, "games", "Games")
                    .width(size::PLAYER_COUNT_WIDTH)
                    .descending(),
            ],
        )
    }
}

impl Sort<PeerColumn> {
    pub(super) fn order_peers(self, peers: &mut [Peer]) {
        if self.column == PeerColumn::Player {
            sort_names(peers, self, |peer| &peer.partner);
            return;
        }
        let value = |peer: &Peer| {
            let record = match self.column {
                PeerColumn::With => peer.partner.with,
                PeerColumn::Against => peer.partner.against,
                PeerColumn::Games | PeerColumn::Player => return Some(peer.games.len() as u64),
            };
            (record.match_count > 0).then_some(record.wins)
        };
        peers.sort_unstable_by(|a, b| {
            self.compare_optional(value(a), value(b))
                .then_with(|| a.partner.position.cmp(&b.partner.position))
        });
    }
}

impl Default for Sort<PeerColumn> {
    fn default() -> Self {
        Self {
            column: PeerColumn::Games,
            is_descending: true,
        }
    }
}

pub(super) fn sort_names<T, C: Copy>(
    players: &mut [T],
    sort: Sort<C>,
    partner: impl Fn(&T) -> &Partner,
) {
    let key = |player: &T| {
        let peer = partner(player);
        (
            peer.name.as_ref().map(|name| name.to_lowercase()),
            peer.position,
        )
    };
    if sort.is_descending {
        players.sort_by_cached_key(|player| {
            let (name, position) = key(player);
            (Reverse(name), position)
        });
    } else {
        players.sort_by_cached_key(|player| {
            let (name, position) = key(player);
            (name.is_none(), name, position)
        });
    }
}
