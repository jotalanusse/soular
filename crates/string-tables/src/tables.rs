use std::fmt;

use soular_bitstream::BITS_PER_BYTE;
use soular_ids::{MessageId, TableId};
use soular_protos::{
    CLEAR_ALL_STRING_TABLES_MESSAGE_ID, CREATE_STRING_TABLE_MESSAGE_ID, CsvcMsgUpdateStringTable,
    MessageFields, ProtoSet, UPDATE_STRING_TABLE_MESSAGE_ID, decode,
};

use crate::create::CreateTable;
use crate::entries::{self, EntryApplication, EntryBuffers, EntryFailure};
use crate::error::{EntryLocation, EntryProblem, StringTableLimitKind};
use crate::observer::{
    StringTableBitSpan, StringTableBufferId, StringTableObservation, StringTableObserver,
    StringTableOperation, StringTableSpanKind, Unobserved, encoded_buffer,
};
use crate::table::{RowChange, StringTable};
use crate::{StringTableError, StringTableLimits};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringTableMessage {
    Create,
    Update,
    ClearAll,
}

impl StringTableMessage {
    pub fn from_message_id(message_id: MessageId) -> Option<Self> {
        match message_id {
            CREATE_STRING_TABLE_MESSAGE_ID => Some(Self::Create),
            UPDATE_STRING_TABLE_MESSAGE_ID => Some(Self::Update),
            CLEAR_ALL_STRING_TABLES_MESSAGE_ID => Some(Self::ClearAll),
            _ => None,
        }
    }
}

impl fmt::Display for StringTableMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Create => "svc_CreateStringTable",
            Self::Update => "svc_UpdateStringTable",
            Self::ClearAll => "svc_ClearAllStringTables",
        })
    }
}

/// A failed message may partly change tables. Later `apply` calls fail until `clear`
/// or replacement with a known-good copy.
#[derive(Debug, Clone)]
pub struct StringTables {
    proto_set: ProtoSet,
    pub(crate) tables: Vec<StringTable>,
    pub(crate) changes: Vec<RowChange>,
    limits: StringTableLimits,
    entry_buffers: EntryBuffers,
    has_failed: bool,
}

impl StringTables {
    pub fn new(proto_set: ProtoSet) -> Self {
        Self::with_limits(proto_set, StringTableLimits::default())
    }

    pub fn with_limits(proto_set: ProtoSet, limits: StringTableLimits) -> Self {
        Self {
            proto_set,
            limits,
            tables: Vec::new(),
            changes: Vec::new(),
            entry_buffers: EntryBuffers::default(),
            has_failed: false,
        }
    }

    /// In wire order, for the last applied message.
    pub fn changes(&self) -> &[RowChange] {
        &self.changes
    }

    /// In table-id order.
    pub fn iter(&self) -> std::slice::Iter<'_, StringTable> {
        self.tables.iter()
    }

    pub fn len(&self) -> usize {
        self.tables.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    pub fn table(&self, table_id: TableId) -> Option<&StringTable> {
        self.tables.get(table_id.as_usize())
    }

    pub fn table_by_name(&self, table_name: &str) -> Option<&StringTable> {
        self.tables
            .iter()
            .find(|table| table.table_name == table_name)
    }

    pub fn apply(
        &mut self,
        message: StringTableMessage,
        body: &[u8],
    ) -> Result<(), StringTableError> {
        self.apply_with_observer(message, body, &mut Unobserved)
    }

    pub fn apply_with_observer<Observer: StringTableObserver>(
        &mut self,
        message: StringTableMessage,
        body: &[u8],
        observer: &mut Observer,
    ) -> Result<(), StringTableError> {
        if Observer::IS_ENABLED {
            observer.observe(StringTableObservation::Begin {
                operation: StringTableOperation::Message(message),
            });
        }
        let applied = if self.has_failed {
            Err(StringTableError::AfterError)
        } else {
            match message {
                StringTableMessage::Create => self.create(body, observer),
                StringTableMessage::Update => self.update(body, observer),
                StringTableMessage::ClearAll => {
                    self.clear();
                    Ok(())
                }
            }
        };
        self.has_failed = applied.is_err();
        if Observer::IS_ENABLED {
            observer.observe(StringTableObservation::End {
                result: applied.as_ref().copied(),
            });
        }
        applied
    }

    /// Restarts table ids at zero and clears any earlier failure.
    pub fn clear(&mut self) {
        self.has_failed = false;
        self.tables.clear();
        self.changes.clear();
    }

    fn create<Observer: StringTableObserver>(
        &mut self,
        body: &[u8],
        observer: &mut Observer,
    ) -> Result<(), StringTableError> {
        self.changes.clear();
        let message = CreateTable::decode(self.proto_set, body).map_err(|source| {
            StringTableError::Decode {
                message: StringTableMessage::Create,
                source,
            }
        })?;
        if self.table_by_name(&message.name).is_some() {
            return Err(StringTableError::DuplicateTable {
                table_name: message.name,
            });
        }
        if self.tables.len() >= self.limits.max_tables {
            return Err(StringTableError::LimitExceeded {
                kind: StringTableLimitKind::Tables,
                value: self.tables.len() + 1,
                limit: self.limits.max_tables,
            });
        }
        let table_id = TableId::from_position(self.tables.len()).ok_or_else(|| {
            StringTableError::LimitExceeded {
                kind: StringTableLimitKind::Tables,
                value: self.tables.len() + 1,
                limit: TableId::COUNT,
            }
        })?;
        let value_layout = message
            .value_layout(&self.limits)
            .map_err(|problem| entry_error(&message.name, problem.into()))?;
        let table_name = message.name;
        let entry_count = entry_count(message.entry_count)
            .map_err(|problem| entry_error(&table_name, problem.into()))?;
        let encoded = message.data.as_slice();
        if Observer::IS_ENABLED {
            encoded_buffer(observer, message.layout, body, encoded);
            observer.observe(StringTableObservation::Table {
                table_id,
                name: &table_name,
                value_layout,
            });
        }
        let mut decompressed = Vec::new();
        let entry_data = if message.is_compressed {
            let source = StringTableBitSpan {
                buffer: StringTableBufferId::Encoded,
                start_bits: 0,
                end_bits: encoded.len() * BITS_PER_BYTE,
            };
            if Observer::IS_ENABLED {
                observer.observe(StringTableObservation::Span {
                    span: source,
                    row: None,
                    kind: StringTableSpanKind::Compressed,
                });
            }
            let bytes = entries::decompress(
                encoded,
                self.limits.max_table_data_size_bytes,
                StringTableLimitKind::TableDataSize,
                &mut decompressed,
            )
            .map_err(|problem| entry_error(&table_name, problem.into()))?;
            if Observer::IS_ENABLED {
                observer.observe(StringTableObservation::Decompressed {
                    buffer: StringTableBufferId::Entries,
                    bytes,
                    encoded,
                    source,
                });
            }
            bytes
        } else {
            encoded
        };
        let mut table = StringTable {
            table_id,
            table_name,
            value_layout,
            rows: Vec::new(),
        };
        entries::apply_entries(
            &mut table,
            entry_data,
            entry_count,
            EntryApplication {
                limits: &self.limits,
                buffers: &mut self.entry_buffers,
                changes: &mut self.changes,
                observer,
                buffer: if message.is_compressed {
                    StringTableBufferId::Entries
                } else {
                    StringTableBufferId::Encoded
                },
            },
        )
        .map_err(|failure| entry_error(&table.table_name, failure))?;
        self.tables.push(table);
        Ok(())
    }

    fn update<Observer: StringTableObserver>(
        &mut self,
        body: &[u8],
        observer: &mut Observer,
    ) -> Result<(), StringTableError> {
        self.changes.clear();
        let message = decode::<CsvcMsgUpdateStringTable>(body).map_err(|source| {
            StringTableError::Decode {
                message: StringTableMessage::Update,
                source,
            }
        })?;
        let raw_table_id = message.table_id.unwrap_or_default();
        let table_id = u32::try_from(raw_table_id)
            .map(TableId)
            .map_err(|_| StringTableError::TableIdOutOfRange { raw_table_id })?;
        let Some(table) = self.tables.get_mut(table_id.as_usize()) else {
            return Err(StringTableError::UnknownTable { table_id });
        };
        let entry_count = entry_count(message.num_changed_entries)
            .map_err(|problem| entry_error(&table.table_name, problem.into()))?;
        if Observer::IS_ENABLED {
            encoded_buffer(
                observer,
                message.layout(),
                body,
                message.string_data.as_deref().unwrap_or_default(),
            );
            observer.observe(StringTableObservation::Table {
                table_id,
                name: &table.table_name,
                value_layout: table.value_layout,
            });
        }
        entries::apply_entries(
            table,
            message.string_data.as_deref().unwrap_or_default(),
            entry_count,
            EntryApplication {
                limits: &self.limits,
                buffers: &mut self.entry_buffers,
                changes: &mut self.changes,
                observer,
                buffer: StringTableBufferId::Encoded,
            },
        )
        .map_err(|failure| entry_error(&table.table_name, failure))
    }
}

impl<'tables> IntoIterator for &'tables StringTables {
    type Item = &'tables StringTable;
    type IntoIter = std::slice::Iter<'tables, StringTable>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

fn entry_count(declared_entry_count: Option<i32>) -> Result<u32, EntryProblem> {
    let entry_count = declared_entry_count.unwrap_or_default();
    u32::try_from(entry_count).map_err(|_| EntryProblem::InvalidEntryCount { entry_count })
}

fn entry_error(table_name: &str, failure: EntryFailure) -> StringTableError {
    StringTableError::Entry {
        location: EntryLocation {
            table_name: table_name.to_owned(),
            row_index: failure.row_index,
        },
        source: failure.problem,
    }
}
