use crate::PlayerSlot;

/// Assigned in table-creation order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct TableId(pub u32);

/// In `userinfo`, the row index is the player slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct RowIndex(pub u32);

impl From<PlayerSlot> for RowIndex {
    fn from(slot: PlayerSlot) -> Self {
        Self(slot.0)
    }
}

impl From<RowIndex> for PlayerSlot {
    fn from(row_index: RowIndex) -> Self {
        Self(row_index.0)
    }
}

display_as_number! {
    RowIndex,
    TableId,
}

position_id! {
    RowIndex,
    TableId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_past_the_id_range_is_no_id() {
        assert_eq!(
            TableId::from_position(TableId::COUNT - 1),
            Some(TableId(u32::MAX))
        );
        assert_eq!(TableId::from_position(TableId::COUNT), None);
        assert_eq!(RowIndex::from_position(RowIndex::COUNT), None);
        assert_eq!(PlayerSlot::from_position(PlayerSlot::COUNT), None);
        assert_eq!(RowIndex::from_position(7).map(RowIndex::as_usize), Some(7));
    }
}
