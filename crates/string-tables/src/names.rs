use soular_ids::{ClassId, RowIndex, TableId};

use crate::{Row, RowChange, StringTables};

const ENTITY_NAMES_TABLE_NAME: &str = "EntityNames";
const COMBAT_LOG_NAMES_TABLE_NAME: &str = "CombatLogNames";
const INSTANCE_BASELINE_TABLE_NAME: &str = "instancebaseline";

/// A row of the instance baseline table whose key is a class id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanceBaselineRow<'tables> {
    pub class_id: ClassId,
    pub table_id: TableId,
    pub row_index: RowIndex,
    pub value: &'tables [u8],
}

/// A change of an instance baseline row whose key is a class id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanceBaselineRowChange<'tables> {
    pub class_id: ClassId,
    pub table_id: TableId,
    pub row_index: RowIndex,
    /// `None` when the changed row has no value.
    pub value: Option<&'tables [u8]>,
}

impl StringTables {
    pub fn entity_name(&self, row_index: RowIndex) -> Option<&str> {
        self.key_at(ENTITY_NAMES_TABLE_NAME, row_index)
    }

    pub fn combat_log_name(&self, row_index: RowIndex) -> Option<&str> {
        self.key_at(COMBAT_LOG_NAMES_TABLE_NAME, row_index)
    }

    /// Skips rows whose key is not a class id.
    pub fn instance_baselines(&self) -> impl Iterator<Item = (ClassId, &[u8])> {
        self.instance_baseline_rows()
            .map(|row| (row.class_id, row.value))
    }

    pub fn instance_baseline_rows(&self) -> impl Iterator<Item = InstanceBaselineRow<'_>> {
        self.table_by_name(INSTANCE_BASELINE_TABLE_NAME)
            .into_iter()
            .flat_map(|table| {
                table.indexed_rows().filter_map(move |(row_index, row)| {
                    Some(InstanceBaselineRow {
                        class_id: class_id_of(row)?,
                        table_id: table.id(),
                        row_index,
                        value: row.value()?,
                    })
                })
            })
    }

    /// Skips other tables and non-class keys; a missing row value yields `None`.
    pub fn instance_baseline_changes<'tables>(
        &'tables self,
        changes: &'tables [RowChange],
    ) -> impl Iterator<Item = (ClassId, Option<&'tables [u8]>)> {
        self.instance_baseline_row_changes(changes)
            .map(|change| (change.class_id, change.value))
    }

    pub fn instance_baseline_row_changes<'tables>(
        &'tables self,
        changes: &'tables [RowChange],
    ) -> impl Iterator<Item = InstanceBaselineRowChange<'tables>> {
        changes.iter().filter_map(|change| {
            let is_baseline = self
                .table(change.table_id)
                .is_some_and(|table| table.name() == INSTANCE_BASELINE_TABLE_NAME);
            let class_id = class_id_of(&change.current)?;
            is_baseline.then(|| InstanceBaselineRowChange {
                class_id,
                table_id: change.table_id,
                row_index: change.row_index,
                value: change.current.value(),
            })
        })
    }

    fn key_at(&self, table_name: &str, row_index: RowIndex) -> Option<&str> {
        self.table_by_name(table_name)?.row(row_index)?.key()
    }
}

fn class_id_of(row: &Row) -> Option<ClassId> {
    row.key()?.parse().ok().map(ClassId)
}
