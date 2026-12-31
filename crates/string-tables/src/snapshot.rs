use std::sync::Arc;

use soular_protos::{CDemoStringTables, DecodeError, decode};

use soular_ids::RowIndex;

use crate::observer::{
    StringTableObservation, StringTableObserver, StringTableOperation, Unobserved,
};
use crate::{Row, StringTableError, StringTables};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StringTableSnapshot {
    pub tables: Vec<SnapshotTable>,
}

impl StringTableSnapshot {
    pub fn decode(body: &[u8]) -> Result<Self, DecodeError> {
        Ok(Self::from(decode::<CDemoStringTables>(body)?))
    }
}

impl From<CDemoStringTables> for StringTableSnapshot {
    fn from(message: CDemoStringTables) -> Self {
        Self {
            tables: message
                .tables
                .into_iter()
                .map(|protobuf_table| SnapshotTable {
                    name: protobuf_table.table_name.unwrap_or_default(),
                    rows: protobuf_table
                        .items
                        .into_iter()
                        .map(|protobuf_row| SnapshotRow {
                            key: protobuf_row.str,
                            value: protobuf_row.data,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

/// Snapshots identify tables by name, without ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotTable {
    pub name: String,
    /// In row-index order.
    pub rows: Vec<SnapshotRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotRow {
    pub key: Option<String>,
    pub value: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotDifference {
    UnknownTable {
        table_name: String,
    },
    RowCount {
        table_name: String,
        current_row_count: usize,
        snapshot_row_count: usize,
    },
    Key {
        table_name: String,
        row_index: RowIndex,
        current_key: Option<String>,
        snapshot_key: Option<String>,
    },
    Value {
        table_name: String,
        row_index: RowIndex,
        current_size_bytes: Option<usize>,
        snapshot_size_bytes: Option<usize>,
    },
}

impl StringTables {
    /// Replaces only the named tables. If any name is unknown, changes nothing.
    pub fn restore(&mut self, snapshot: &StringTableSnapshot) -> Result<(), StringTableError> {
        self.restore_with_observer(snapshot, &mut Unobserved)
    }

    pub fn restore_with_observer<Observer: StringTableObserver>(
        &mut self,
        snapshot: &StringTableSnapshot,
        observer: &mut Observer,
    ) -> Result<(), StringTableError> {
        if Observer::IS_ENABLED {
            observer.observe(StringTableObservation::Begin {
                operation: StringTableOperation::Restore,
            });
        }
        let result = self.restore_tables(snapshot, observer);
        if Observer::IS_ENABLED {
            observer.observe(StringTableObservation::End {
                result: result.as_ref().copied(),
            });
        }
        result
    }

    fn restore_tables<Observer: StringTableObserver>(
        &mut self,
        snapshot: &StringTableSnapshot,
        observer: &mut Observer,
    ) -> Result<(), StringTableError> {
        if let Some(unknown_table) = snapshot
            .tables
            .iter()
            .find(|snapshot_table| self.table_by_name(&snapshot_table.name).is_none())
        {
            return Err(StringTableError::UnknownSnapshotTable {
                table_name: unknown_table.name.clone(),
            });
        }
        self.changes.clear();
        for (snapshot_table_index, snapshot_table) in snapshot.tables.iter().enumerate() {
            let Some(table) = self
                .tables
                .iter_mut()
                .find(|table| table.table_name == snapshot_table.name)
            else {
                continue;
            };
            table.rows = snapshot_table
                .rows
                .iter()
                .map(|snapshot_row| Row {
                    key: snapshot_row.key.as_deref().map(Arc::from),
                    value: snapshot_row.value.as_deref().map(Arc::from),
                })
                .collect();
            if Observer::IS_ENABLED {
                observer.observe(StringTableObservation::Table {
                    table_id: table.table_id,
                    name: &table.table_name,
                    value_layout: table.value_layout,
                });
                observer.observe(StringTableObservation::RestoredTable {
                    table_id: table.table_id,
                    snapshot_table_index,
                    row_count: table.rows.len(),
                });
                for (row_index, row) in table.indexed_rows() {
                    observer.observe(StringTableObservation::RestoredRow {
                        table_id: table.table_id,
                        snapshot_table_index,
                        row_index,
                        row,
                    });
                }
            }
        }
        Ok(())
    }

    /// Only compares tables present in the snapshot.
    pub fn differences_from(&self, snapshot: &StringTableSnapshot) -> Vec<SnapshotDifference> {
        let mut differences = Vec::new();
        for snapshot_table in &snapshot.tables {
            let table_name = &snapshot_table.name;
            let Some(table) = self.table_by_name(table_name) else {
                differences.push(SnapshotDifference::UnknownTable {
                    table_name: table_name.clone(),
                });
                continue;
            };
            if table.rows().len() != snapshot_table.rows.len() {
                differences.push(SnapshotDifference::RowCount {
                    table_name: table_name.clone(),
                    current_row_count: table.rows().len(),
                    snapshot_row_count: snapshot_table.rows.len(),
                });
            }
            for ((row_index, row), snapshot_row) in table.indexed_rows().zip(&snapshot_table.rows) {
                if row.key() != snapshot_row.key.as_deref() {
                    differences.push(SnapshotDifference::Key {
                        table_name: table_name.clone(),
                        row_index,
                        current_key: row.key().map(str::to_owned),
                        snapshot_key: snapshot_row.key.clone(),
                    });
                }
                if row.value() != snapshot_row.value.as_deref() {
                    differences.push(SnapshotDifference::Value {
                        table_name: table_name.clone(),
                        row_index,
                        current_size_bytes: row.value().map(<[u8]>::len),
                        snapshot_size_bytes: snapshot_row.value.as_ref().map(Vec::len),
                    });
                }
            }
        }
        differences
    }
}
