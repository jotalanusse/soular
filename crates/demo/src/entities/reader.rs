use std::io::{Read, Seek};
use std::sync::Arc;

use soular_container::FrameReader;
use soular_entities::{Changes, Entities, EntityOptions, Schema, ServerSettings};
use soular_ids::{GameTick, Tick};
use soular_protos::{PACKET_ENTITIES_MESSAGE_ID, ProtoSet, SERVER_INFO_MESSAGE_ID};
use soular_string_tables::{RowChange, StringTables};

use crate::DemoError;
use crate::entities::schema_messages::entities_from_schema_frames;
use crate::info::decode_server_info;
use crate::messages::{
    DemoMessage, LegacyEventList, MessageHeader, MessageReader, MessageSource, PacketMessageReader,
};
use crate::tables::{StringTableOptions, StringTableReader};

/// The settings of an [`EntityReader`]: its entities' and those of the string tables beneath.
/// An [`EntityOptions`] converts into it with default string-table settings.
#[derive(Debug, Clone, Default)]
pub struct EntityReaderOptions {
    pub string_tables: StringTableOptions,
    pub entities: EntityOptions,
}

impl From<EntityOptions> for EntityReaderOptions {
    fn from(entities: EntityOptions) -> Self {
        Self {
            entities,
            ..Self::default()
        }
    }
}

/// State reflects the last returned message; the schema is built at the first entity message.
/// An entity error poisons later entity messages until a seek; other messages still pass through.
/// A seek starts from that schema and the tables of the signon, so an error before the schema is
/// built cannot be recovered: every later seek fails with [`DemoError::EntitiesUnreadable`] or
/// [`DemoError::SignonTablesUnreadable`].
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use soular_demo::Demo;
/// use soular_demo::entities::EntityOptions;
///
/// let mut reader = Demo::open("match.dem")?.into_entity_reader(EntityOptions::default());
/// let mut health_key = None;
/// while reader.next_header()?.is_some() {
///     let Some(entities) = reader.entities() else {
///         continue;
///     };
///     let key = if let Some(key) = &health_key {
///         key
///     } else {
///         health_key.insert(entities.schema().field_key("CCitadelPlayerPawn", "m_iHealth")?)
///     };
///     for change in reader.entity_changes() {
///         if let Some(value) = entities
///             .get(change.entity_index())
///             .and_then(|entity| entity.value(key))
///         {
///             println!("{}: {value:?}", change.entity_index());
///         }
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct EntityReader<R> {
    string_table_reader: StringTableReader<R>,
    options: EntityOptions,
    server_settings: Option<ServerSettings>,
    tick_interval_seconds: Option<f32>,
    entities: Option<Entities>,
    schema_frame_count: usize,
    was_last_message_an_entity_message: bool,
}

impl<R: Read> EntityReader<R> {
    /// Requires `frame_reader` at the first frame; see [`MessageReader::new`].
    pub fn with_options(
        frame_reader: FrameReader<R>,
        options: impl Into<EntityReaderOptions>,
    ) -> Result<Self, DemoError> {
        let options = options.into();
        Ok(Self::from_string_table_reader(
            StringTableReader::from_message_reader(
                MessageReader::new(frame_reader)?,
                options.string_tables,
            ),
            options.entities,
        ))
    }

    pub fn from_string_table_reader(
        string_table_reader: StringTableReader<R>,
        options: EntityOptions,
    ) -> Self {
        Self {
            string_table_reader,
            options,
            server_settings: None,
            tick_interval_seconds: None,
            entities: None,
            schema_frame_count: 0,
            was_last_message_an_entity_message: false,
        }
    }

    pub fn frame_reader(&self) -> &FrameReader<R> {
        self.string_table_reader.frame_reader()
    }

    pub fn message_reader(&self) -> &MessageReader<R> {
        self.string_table_reader.message_reader()
    }

    /// Continues at the same message position without retaining or updating entities and tables.
    pub fn into_message_reader(self) -> MessageReader<R> {
        self.string_table_reader.into_message_reader()
    }

    pub fn tick_interval_seconds(&self) -> Option<f32> {
        self.tick_interval_seconds
    }

    pub fn string_table_reader(&self) -> &StringTableReader<R> {
        &self.string_table_reader
    }

    pub fn string_tables(&self) -> &StringTables {
        self.string_table_reader.string_tables()
    }

    /// Empty when the last returned message did not change string tables.
    pub fn row_changes(&self) -> &[RowChange] {
        self.string_table_reader.row_changes()
    }

    /// `None` until the first entity message.
    pub fn entities(&self) -> Option<&Entities> {
        self.entities.as_ref()
    }

    /// `None` until the first entity message.
    pub fn schema(&self) -> Option<&Arc<Schema>> {
        self.entities.as_ref().map(Entities::schema)
    }

    /// Empty for a non-entity message, unlike [`Entities::changes`], which retains the last entity changes.
    pub fn entity_changes(&self) -> Changes<'_> {
        match &self.entities {
            Some(entities) if self.was_last_message_an_entity_message => entities.changes(),
            _ => Changes::default(),
        }
    }

    pub fn next_message(&mut self) -> Result<Option<DemoMessage<'_>>, DemoError> {
        let Some(header) = self.next_header()? else {
            return Ok(None);
        };
        let body = self.string_table_reader.read_body()?;
        Ok(Some(DemoMessage {
            tick: header.tick,
            command_kind: header.command_kind,
            message_id: header.message_id,
            body,
        }))
    }

    pub fn next_header(&mut self) -> Result<Option<MessageHeader>, DemoError> {
        self.was_last_message_an_entity_message = false;
        let Some(header) = self.string_table_reader.next_header()? else {
            return Ok(None);
        };
        self.apply_header(header)?;
        Ok(Some(header))
    }

    pub fn next_header_up_to(
        &mut self,
        last_tick: Tick,
    ) -> Result<Option<MessageHeader>, DemoError> {
        self.was_last_message_an_entity_message = false;
        let Some(header) = self.string_table_reader.next_header_up_to(last_tick)? else {
            return Ok(None);
        };
        self.apply_header(header)?;
        Ok(Some(header))
    }

    pub fn read_body(&mut self) -> Result<&[u8], DemoError> {
        self.string_table_reader.read_body()
    }

    fn apply_header(&mut self, header: MessageHeader) -> Result<(), DemoError> {
        self.update_instance_baselines();
        match header.message_id {
            SERVER_INFO_MESSAGE_ID => {
                let proto_set = self.string_table_reader.proto_set();
                let decoded = decode_server_info(
                    proto_set,
                    header.tick,
                    self.string_table_reader.read_body()?,
                )?;
                self.server_settings = Some(decoded.settings);
                self.tick_interval_seconds = decoded.info.tick_interval_seconds;
            }
            PACKET_ENTITIES_MESSAGE_ID => {
                self.prepare_entities(header.tick)?;
                let body = self.string_table_reader.read_body()?;
                if let Some(entities) = &mut self.entities {
                    entities.apply(body).map_err(|source| DemoError::Entity {
                        tick: header.tick,
                        source,
                    })?;
                    self.was_last_message_an_entity_message = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn prepare_entities(&mut self, tick: Tick) -> Result<(), DemoError> {
        let schema_frames = self.string_table_reader.message_reader().schema_frames();
        if self.entities.is_some() && schema_frames.schema_frame_count == self.schema_frame_count {
            return Ok(());
        }
        let entities = entities_from_schema_frames(
            &self.options,
            schema_frames.send_tables.as_deref(),
            schema_frames.class_info.as_deref(),
            self.server_settings.as_ref(),
            self.string_table_reader.string_tables(),
            tick,
        )?;
        self.schema_frame_count = schema_frames.schema_frame_count;
        self.entities = Some(entities);
        Ok(())
    }

    fn update_instance_baselines(&mut self) {
        let Some(entities) = &mut self.entities else {
            return;
        };
        let string_tables = self.string_table_reader.string_tables();
        let row_changes = self.string_table_reader.row_changes();
        for (class_id, baseline) in string_tables.instance_baseline_changes(row_changes) {
            entities.set_instance_baseline(class_id, baseline.map(Arc::from));
        }
    }
}

impl<R: Read + Seek> EntityReader<R> {
    /// Moves to the end of `tick` and clears changes. Restores visible entities only;
    /// full packets omit dormant entities. A seek that fails leaves the reader failed until a
    /// later seek succeeds.
    pub fn seek(&mut self, tick: GameTick) -> Result<(), DemoError> {
        let result = self.move_to_end_of(tick);
        self.was_last_message_an_entity_message = false;
        self.string_table_reader.fail_on_error(result)
    }

    fn move_to_end_of(&mut self, tick: GameTick) -> Result<(), DemoError> {
        while self.entities.is_none() {
            match self.next_header() {
                Ok(None) => return Err(DemoError::NoEntities),
                Err(error) if self.entities.is_none() => {
                    return Err(DemoError::EntitiesUnreadable {
                        source: error.into_cause(),
                    });
                }
                Ok(Some(_)) | Err(_) => {}
            }
        }
        let restored = self.string_table_reader.restore_at(tick)?;
        let full_packet_tick = restored.tick;
        let packet_data = restored.packet_data;
        if let Some(entities) = &mut self.entities {
            entities.clear();
            set_every_instance_baseline(entities, self.string_table_reader.string_tables());
            let mut packet_message_reader =
                PacketMessageReader::new(&packet_data, full_packet_tick);
            while let Some(message) = packet_message_reader.next_message()? {
                if message.message_id == PACKET_ENTITIES_MESSAGE_ID {
                    entities
                        .apply(message.body)
                        .map_err(|source| DemoError::Entity {
                            tick: full_packet_tick,
                            source,
                        })?;
                }
            }
        }
        self.read_to_end_of(tick)
    }
}

impl<R: Read> MessageSource for EntityReader<R> {
    type Input = R;

    #[inline]
    fn next_message(&mut self) -> Result<Option<DemoMessage<'_>>, DemoError> {
        self.next_message()
    }

    fn seek(&mut self, tick: GameTick) -> Result<(), DemoError>
    where
        R: Seek,
    {
        self.seek(tick)
    }

    #[inline]
    fn frame_reader(&self) -> &FrameReader<R> {
        self.frame_reader()
    }

    #[inline]
    fn proto_set(&self) -> ProtoSet {
        self.message_reader().proto_set()
    }

    #[inline]
    fn legacy_event_list(&self) -> &LegacyEventList {
        self.message_reader().legacy_event_list()
    }

    #[inline]
    fn next_header(&mut self) -> Result<Option<MessageHeader>, DemoError> {
        self.next_header()
    }

    #[inline]
    fn next_header_up_to(&mut self, last_tick: Tick) -> Result<Option<MessageHeader>, DemoError> {
        self.next_header_up_to(last_tick)
    }

    #[inline]
    fn read_body(&mut self) -> Result<&[u8], DemoError> {
        self.read_body()
    }
}

fn set_every_instance_baseline(entities: &mut Entities, string_tables: &StringTables) {
    let schema = Arc::clone(entities.schema());
    for class in schema.classes() {
        entities.set_instance_baseline(class.class_id, None);
    }
    for (class_id, baseline) in string_tables.instance_baselines() {
        entities.set_instance_baseline(class_id, Some(Arc::from(baseline)));
    }
}
