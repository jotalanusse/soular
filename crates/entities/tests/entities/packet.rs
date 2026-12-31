use prost::Message;
use soular_protos::CsvcMsgPacketEntities;
use soular_test_support::{BitWriter, push_uvarint};

const SERIAL_NUMBER_BITS: usize = 17;
const OPERATION_BITS: usize = 2;
const OPERATION_UPDATE: u64 = 0b00;
const OPERATION_LEAVE: u64 = 0b01;
const OPERATION_CREATE: u64 = 0b10;
const OPERATION_DELETE: u64 = 0b11;

#[derive(Debug, Default)]
pub(crate) struct EntityPacket {
    entity_data: BitWriter,
    payload_sizes: Vec<u8>,
    entry_count: i32,
    last_entity_index: i64,
}

impl EntityPacket {
    pub(crate) const SERIAL_NUMBER: u64 = 42;

    pub(crate) fn new() -> Self {
        Self {
            last_entity_index: -1,
            ..Self::default()
        }
    }

    pub(crate) fn create(&mut self, entity_index: u32, fields: &BitWriter) -> &mut Self {
        self.create_of_class(entity_index, 0, fields)
    }

    pub(crate) fn create_of_class(
        &mut self,
        entity_index: u32,
        class_id: u64,
        fields: &BitWriter,
    ) -> &mut Self {
        self.entry_header(entity_index, OPERATION_CREATE);
        self.entity_data
            .write_bits(class_id, 1)
            .write_bits(Self::SERIAL_NUMBER, SERIAL_NUMBER_BITS)
            .write_uvarint(0);
        self.payload(fields);
        self
    }

    pub(crate) fn update(&mut self, entity_index: u32, fields: &BitWriter) -> &mut Self {
        self.entry_header(entity_index, OPERATION_UPDATE);
        self.payload(fields);
        self
    }

    pub(crate) fn leave(&mut self, entity_index: u32) -> &mut Self {
        self.entry_header(entity_index, OPERATION_LEAVE);
        self
    }

    pub(crate) fn delete(&mut self, entity_index: u32) -> &mut Self {
        self.entry_header(entity_index, OPERATION_DELETE);
        self
    }

    pub(crate) fn body(&self) -> Vec<u8> {
        CsvcMsgPacketEntities {
            updated_entries: Some(self.entry_count),
            legacy_is_delta: Some(true),
            entity_data: Some(self.entity_data.as_bytes().to_vec()),
            serialized_entities: Some(self.payload_sizes.clone()),
            ..CsvcMsgPacketEntities::default()
        }
        .encode_to_vec()
    }

    pub(crate) fn non_delta_body(&self) -> Vec<u8> {
        CsvcMsgPacketEntities {
            updated_entries: Some(self.entry_count),
            legacy_is_delta: Some(false),
            entity_data: Some(self.entity_data.as_bytes().to_vec()),
            serialized_entities: Some(self.payload_sizes.clone()),
            ..CsvcMsgPacketEntities::default()
        }
        .encode_to_vec()
    }

    pub(crate) fn body_without_payload_sizes(&self) -> Vec<u8> {
        CsvcMsgPacketEntities {
            updated_entries: Some(self.entry_count),
            legacy_is_delta: Some(true),
            entity_data: Some(self.entity_data.as_bytes().to_vec()),
            ..CsvcMsgPacketEntities::default()
        }
        .encode_to_vec()
    }

    fn entry_header(&mut self, entity_index: u32, operation: u64) {
        let delta = i64::from(entity_index) - self.last_entity_index - 1;
        self.entity_data
            .write_ubitvar(u32::try_from(delta).unwrap_or(u32::MAX))
            .write_bits(operation, OPERATION_BITS);
        self.last_entity_index = i64::from(entity_index);
        self.entry_count += 1;
    }

    fn payload(&mut self, fields: &BitWriter) {
        self.entity_data.append_writer(fields);
        push_uvarint(
            &mut self.payload_sizes,
            u64::try_from(fields.size_bits()).unwrap_or(u64::MAX),
        );
    }
}
