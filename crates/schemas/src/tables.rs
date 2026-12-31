use soular_entities::StoragePosition;
use soular_ids::ClassId;

use crate::{
    CLASS_ID_SIZE_BYTES, FAMILY_ENTRY_SIZE_BYTES, LOCATION_SIZE_BYTES, TABLE_WORD_SIZE_BYTES,
};

#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    pub position: StoragePosition,
    /// The presence word of a nested struct; not read for other fields.
    pub presence_word_index: u32,
}

/// The location in column `column` of the row that starts at location `row` of the
/// views' tables `tables`: what an accessor reads, evaluated when the accessor is
/// compiled.
#[doc(hidden)]
pub const fn location(tables: &[u8], row: u32, column: u32) -> Location {
    let offset_bytes = (row + column) * LOCATION_SIZE_BYTES;
    Location {
        position: StoragePosition::new(
            word_at(tables, offset_bytes),
            word_at(tables, offset_bytes + TABLE_WORD_SIZE_BYTES),
            word_at(tables, offset_bytes + 2 * TABLE_WORD_SIZE_BYTES),
        ),
        presence_word_index: word_at(tables, offset_bytes + 3 * TABLE_WORD_SIZE_BYTES),
    }
}

/// Whether a class belongs to a family, from a schema's family table in the views'
/// tables `tables`: one pair of words (offset, count) per family index, pointing at
/// the family's class ids, sorted, two bytes each.
#[doc(hidden)]
pub fn is_family_member(
    tables: &[u8],
    family_table: u32,
    family_index: u32,
    class_id: ClassId,
) -> bool {
    let entry_offset_bytes = family_table + family_index * FAMILY_ENTRY_SIZE_BYTES;
    let (Some(list_offset_bytes), Some(class_count)) = (
        runtime_word(tables, entry_offset_bytes),
        runtime_word(tables, entry_offset_bytes + TABLE_WORD_SIZE_BYTES),
    ) else {
        return false;
    };
    let Ok(class_id) = u16::try_from(class_id.0) else {
        return false;
    };
    let list_start_bytes = list_offset_bytes as usize;
    let list_end_bytes = list_start_bytes + (class_count * CLASS_ID_SIZE_BYTES) as usize;
    let Some(list) = tables.get(list_start_bytes..list_end_bytes) else {
        return false;
    };
    let (members, _) = list.as_chunks::<{ CLASS_ID_SIZE_BYTES as usize }>();
    members
        .binary_search_by(|member| u16::from_le_bytes(*member).cmp(&class_id))
        .is_ok()
}

const fn word_at(tables: &[u8], offset_bytes: u32) -> u32 {
    let position_bytes = offset_bytes as usize;
    u32::from_le_bytes([
        tables[position_bytes],
        tables[position_bytes + 1],
        tables[position_bytes + 2],
        tables[position_bytes + 3],
    ])
}

fn runtime_word(tables: &[u8], offset_bytes: u32) -> Option<u32> {
    let position_bytes = offset_bytes as usize;
    let bytes = tables.get(position_bytes..position_bytes + TABLE_WORD_SIZE_BYTES as usize)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}
