use super::*;

#[derive(Debug, Clone, Copy)]
enum FuzzedSchema {
    Flat,
    Nested,
    Polymorphic,
}

impl FuzzedSchema {
    fn entities(self, mode: DecodeMode) -> Result<Entities, EntityError> {
        let schema = match self {
            Self::Flat => flat_schema()?,
            Self::Nested => nested_schema()?,
            Self::Polymorphic => polymorphic_schema()?,
        };
        entities_for(
            schema,
            EntityOptions {
                mode,
                ..EntityOptions::default()
            },
        )
    }

    fn created_values(self) -> BitWriter {
        match self {
            Self::Flat => first_field_values(),
            Self::Nested => {
                let mut health = BitWriter::new();
                health
                    .write_code(PLUS_ONE)
                    .write_code(FINISH)
                    .write_signed_varint(7);
                health
            }
            Self::Polymorphic => shape_b_values(),
        }
    }
}

fn decode_mode() -> impl Strategy<Value = DecodeMode> {
    prop_oneof![Just(DecodeMode::Lenient), Just(DecodeMode::Strict)]
}

fn fuzzed_schema() -> impl Strategy<Value = FuzzedSchema> {
    prop_oneof![
        Just(FuzzedSchema::Flat),
        Just(FuzzedSchema::Nested),
        Just(FuzzedSchema::Polymorphic)
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    #[test]
    fn random_entity_data_never_panics(
        entry_count in 0_i32..40,
        entity_data in vec(any::<u8>(), 0..256),
        payload_sizes_bits in vec(any::<u16>(), 0..40),
        mode in decode_mode(),
        schema in fuzzed_schema(),
    ) {
        let mut entities = schema.entities(mode).unwrap();
        let _ = entities.apply(&random_packet(entry_count, entity_data, &payload_sizes_bits));
    }

    #[test]
    fn random_entity_data_after_a_create_never_panics(
        entry_count in 0_i32..8,
        entity_data in vec(any::<u8>(), 0..128),
        payload_sizes_bits in vec(0_u16..1024, 0..8),
        mode in decode_mode(),
        schema in fuzzed_schema(),
    ) {
        let mut entities = schema.entities(mode).unwrap();
        entities.apply(&EntityPacket::new().create(5, &schema.created_values()).body()).unwrap();
        let _ = entities.apply(&random_packet(entry_count, entity_data, &payload_sizes_bits));
    }

    #[test]
    fn random_field_data_in_an_update_never_panics(
        field_data in vec(any::<u8>(), 1..64),
        mode in decode_mode(),
        schema in fuzzed_schema(),
    ) {
        let mut entities = schema.entities(mode).unwrap();
        entities.apply(&EntityPacket::new().create(5, &schema.created_values()).body()).unwrap();
        let mut fields = BitWriter::new();
        for byte in field_data {
            fields.write_bits(u64::from(byte), 8);
        }
        let _ = entities.apply(&EntityPacket::new().update(5, &fields).body());
    }
}
