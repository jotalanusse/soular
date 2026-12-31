use std::collections::{BTreeMap, BTreeSet, HashMap};

use soular_definitions::Emitter;

use crate::collect::narrow;
use crate::model::Location;
use crate::{GeneratedNumber, SchemasCodegenError};

const TABLE_WORD_SIZE_BYTES: usize = 4;
const LOCATION_SIZE_BYTES: usize = 4 * TABLE_WORD_SIZE_BYTES;
const CLASS_ID_SIZE_BYTES: usize = 2;
const FAMILY_ENTRY_SIZE_BYTES: usize = 2 * TABLE_WORD_SIZE_BYTES;

#[derive(Debug, Default)]
pub(crate) struct TablesBuilder {
    bytes: Vec<u8>,
    rows: HashMap<Vec<Location>, u32>,
    is_closed_for_rows: bool,
}

impl TablesBuilder {
    pub(crate) fn row(&mut self, row: &[Location]) -> Result<u32, SchemasCodegenError> {
        debug_assert!(!self.is_closed_for_rows, "rows come before family tables");
        if let Some(start) = self.rows.get(row) {
            return Ok(*start);
        }
        let start = narrow(
            self.bytes.len() / LOCATION_SIZE_BYTES,
            GeneratedNumber::RowPosition,
        )?;
        for location in row {
            for word in [
                location.position.word_index,
                location.position.blob_index,
                location.position.vector_index,
                location.presence_word_index,
            ] {
                self.bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        self.rows.insert(row.to_vec(), start);
        Ok(start)
    }

    pub(crate) fn family_table(
        &mut self,
        family_count: usize,
        members: &BTreeMap<u32, &BTreeSet<u32>>,
    ) -> Result<u32, SchemasCodegenError> {
        self.is_closed_for_rows = true;
        let table_start = self.bytes.len();
        let mut lists_start = table_start + family_count * FAMILY_ENTRY_SIZE_BYTES;
        let mut lists = Vec::new();
        for family_index in 0..family_count {
            let family_index = narrow(family_index, GeneratedNumber::FamilyIndex)?;
            let class_ids = members.get(&family_index);
            let class_count = class_ids.map_or(0, |class_ids| class_ids.len());
            self.bytes.extend_from_slice(
                &narrow(lists_start, GeneratedNumber::TablesPosition)?.to_le_bytes(),
            );
            self.bytes.extend_from_slice(
                &narrow(class_count, GeneratedNumber::FamilySize)?.to_le_bytes(),
            );
            for class_id in class_ids.into_iter().flat_map(|class_ids| class_ids.iter()) {
                let class_id = u16::try_from(*class_id).map_err(|_| {
                    SchemasCodegenError::NumberOutOfRange {
                        kind: GeneratedNumber::ClassId,
                        value: *class_id as usize,
                    }
                })?;
                lists.extend_from_slice(&class_id.to_le_bytes());
            }
            lists_start += class_count * CLASS_ID_SIZE_BYTES;
        }
        self.bytes.extend_from_slice(&lists);
        narrow(table_start, GeneratedNumber::TablesPosition)
    }

    pub(crate) fn render_layout(code: &mut Emitter) {
        code.line(format_args!(
            "pub(crate) const TABLE_WORD_SIZE_BYTES: u32 = {TABLE_WORD_SIZE_BYTES};
pub(crate) const LOCATION_SIZE_BYTES: u32 = {LOCATION_SIZE_BYTES};
pub(crate) const CLASS_ID_SIZE_BYTES: u32 = {CLASS_ID_SIZE_BYTES};
pub(crate) const FAMILY_ENTRY_SIZE_BYTES: u32 = {FAMILY_ENTRY_SIZE_BYTES};"
        ));
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub(crate) fn row_count(&self) -> usize {
        self.rows.len()
    }
}

#[cfg(test)]
mod tests {
    use soular_entities::StoragePosition;

    use super::*;

    fn location(word_index: u32) -> Location {
        Location {
            position: StoragePosition::new(word_index, 0, 0),
            presence_word_index: 0,
        }
    }

    #[test]
    fn identical_rows_are_stored_once() -> Result<(), SchemasCodegenError> {
        let mut tables = TablesBuilder::default();
        assert_eq!(tables.row(&[location(3), location(4)])?, 0);
        assert_eq!(tables.row(&[location(5)])?, 2);
        assert_eq!(tables.row(&[location(3), location(4)])?, 0);
        assert_eq!(tables.row_count(), 2);
        assert_eq!(tables.into_bytes().len(), 3 * LOCATION_SIZE_BYTES);
        Ok(())
    }

    #[test]
    fn a_family_table_points_at_sorted_class_ids() -> Result<(), SchemasCodegenError> {
        let mut tables = TablesBuilder::default();
        tables.row(&[location(1)])?;
        let members = BTreeSet::from([2, 7]);
        let start = tables.family_table(2, &BTreeMap::from([(1, &members)]))?;
        let bytes = tables.into_bytes();
        let word = |offset: usize| {
            u32::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ])
        };
        let start = start as usize;
        assert_eq!(word(start + 4), 0);
        assert_eq!(word(start + 12), 2);
        let list = word(start + 8) as usize;
        assert_eq!(&bytes[list..list + 4], &[2, 0, 7, 0]);
        Ok(())
    }
}
