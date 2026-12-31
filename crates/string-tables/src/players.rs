use soular_ids::{PlayerSlot, RowIndex, SteamId, UserId};
use soular_protos::{CMsgPlayerInfo, decode};

use crate::error::EntryLocation;
use crate::{Row, RowChange, StringTableError, StringTables};

const USER_INFO_TABLE_NAME: &str = "userinfo";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub player_slot: PlayerSlot,
    pub name: String,
    /// `None` for bots and Source TV.
    pub steam_id: Option<SteamId>,
    pub user_id: Option<UserId>,
    pub is_bot: bool,
    pub is_source_tv: bool,
}

impl StringTables {
    pub fn player(&self, player_slot: PlayerSlot) -> Result<Option<Player>, StringTableError> {
        let Some(row) = self
            .table_by_name(USER_INFO_TABLE_NAME)
            .and_then(|table| table.row(RowIndex::from(player_slot)))
        else {
            return Ok(None);
        };
        decode_player(player_slot, row)
    }

    pub fn players(&self) -> Result<Vec<Player>, StringTableError> {
        let Some(table) = self.table_by_name(USER_INFO_TABLE_NAME) else {
            return Ok(Vec::new());
        };
        let mut players = Vec::new();
        for (row_index, row) in table.indexed_rows() {
            if let Some(player) = decode_player(PlayerSlot::from(row_index), row)? {
                players.push(player);
            }
        }
        Ok(players)
    }

    /// Omits emptied rows; rejects invalid player info in written rows.
    pub fn player_changes(&self, changes: &[RowChange]) -> Result<Vec<Player>, StringTableError> {
        let Some(table) = self.table_by_name(USER_INFO_TABLE_NAME) else {
            return Ok(Vec::new());
        };
        let mut players = Vec::new();
        for change in changes
            .iter()
            .filter(|change| change.table_id == table.id())
        {
            let player_slot = PlayerSlot::from(change.row_index);
            if let Some(player) = decode_player(player_slot, &change.current)? {
                players.push(player);
            }
        }
        Ok(players)
    }
}

fn decode_player(player_slot: PlayerSlot, row: &Row) -> Result<Option<Player>, StringTableError> {
    let Some(value) = row.value().filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let player_info =
        decode::<CMsgPlayerInfo>(value).map_err(|source| StringTableError::DecodeValue {
            location: EntryLocation {
                table_name: USER_INFO_TABLE_NAME.to_owned(),
                row_index: Some(RowIndex::from(player_slot)),
            },
            type_name: "CMsgPlayerInfo",
            source,
        })?;
    Ok(Some(Player {
        player_slot,
        name: player_info.name.unwrap_or_default(),
        steam_id: player_info
            .steamid
            .filter(|steam_id| *steam_id != 0)
            .map(SteamId),
        user_id: player_info.userid.map(UserId),
        is_bot: player_info.fakeplayer.unwrap_or_default(),
        is_source_tv: player_info.ishltv.unwrap_or_default(),
    }))
}
