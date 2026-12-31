use std::sync::Arc;

use soular_ids::{RowIndex, TableId};

/// Rows are immutable and cheap to clone; clones remain valid after table changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub(crate) key: Option<Arc<str>>,
    pub(crate) value: Option<Arc<[u8]>>,
}

impl Row {
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    pub fn value(&self) -> Option<&[u8]> {
        self.value.as_deref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueLayout {
    Fixed {
        size_bits: u32,
    },
    Variable {
        size_encoding: ValueSizeEncoding,
        may_be_compressed: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueSizeEncoding {
    Ubitvar,
    SeventeenBits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringTable {
    pub(crate) table_id: TableId,
    pub(crate) table_name: String,
    pub(crate) value_layout: ValueLayout,
    pub(crate) rows: Vec<Row>,
}

impl StringTable {
    pub fn id(&self) -> TableId {
        self.table_id
    }

    pub fn name(&self) -> &str {
        &self.table_name
    }

    pub fn value_layout(&self) -> ValueLayout {
        self.value_layout
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn row(&self, row_index: RowIndex) -> Option<&Row> {
        self.rows.get(row_index.as_usize())
    }

    /// Stops at the first row past the last row index.
    pub fn indexed_rows(&self) -> impl Iterator<Item = (RowIndex, &Row)> {
        (0..).map_while(RowIndex::from_position).zip(&self.rows)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowChange {
    pub table_id: TableId,
    pub row_index: RowIndex,
    /// `None` when the write created the row.
    pub previous: Option<Row>,
    pub current: Row,
}

impl RowChange {
    pub fn kind(&self) -> RowChangeKind {
        if self.previous.is_some() {
            RowChangeKind::Updated
        } else {
            RowChangeKind::Created
        }
    }

    pub fn is_unchanged(&self) -> bool {
        self.previous.as_ref() == Some(&self.current)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChangeKind {
    Created,
    Updated,
}

impl RowChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
        }
    }
}
