use super::*;

const ENTITY_OPERATION_BITS: usize = 2;
const ENTITY_CREATE_OPERATION: u64 = 0b10;
const ENTITY_SERIAL_NUMBER_BITS: usize = 17;

struct LateBaselineDemo {
    bytes: Vec<u8>,
    class_id: ClassId,
}

impl LateBaselineDemo {
    const FIRST_FULL_PACKET_TICK: GameTick = GameTick(100);
    const CREATE_TICK: GameTick = GameTick(150);
    const LAST_FULL_PACKET_TICK: GameTick = GameTick(200);
    const ENTITY_INDEX_DELTA: u32 = 1;
    const SERIAL_NUMBER: u64 = 1;

    fn new(path: &Path) -> TestResult<Self> {
        let mut bytes = signon_prefix(path)?;

        let mut signon = StringTableReader::new(FrameReader::new(Cursor::new(bytes.clone()))?)?;
        while signon.next_header_up_to(Tick::Signon)?.is_some() {}
        let signon_baselines: Vec<ItemsT> = signon
            .string_tables()
            .table_by_name(INSTANCE_BASELINE_TABLE_NAME)
            .ok_or("the signon has no instance baselines")?
            .rows()
            .iter()
            .map(|row| ItemsT {
                str: row.key().map(str::to_owned),
                data: row.value().map(<[u8]>::to_vec),
            })
            .collect();
        let has_signon_baseline = |class_id: ClassId| {
            signon_baselines
                .iter()
                .any(|row| row.str.as_deref() == Some(class_id.0.to_string().as_str()))
        };

        let opened = Demo::open(path)?;
        let max_classes = opened
            .info()
            .server_info
            .as_ref()
            .and_then(|server_info| server_info.max_classes)
            .ok_or("no max_classes in the server info")?;
        let mut first_entities = opened.into_entity_reader(EntityOptions::default());
        while first_entities.entities().is_none() {
            first_entities
                .next_header()?
                .ok_or("the demo has no entity message")?;
        }
        let schema = first_entities.schema().ok_or("no schema")?;
        let class_id = schema
            .classes()
            .iter()
            .map(|class| class.class_id)
            .find(|class_id| !has_signon_baseline(*class_id))
            .ok_or("every class has a signon baseline")?;
        let class_count = schema.classes().len().max(max_classes);
        let class_id_bits = usize::try_from(class_count.bit_width())?;

        let mut baseline = BitWriter::new();
        baseline.write_code(FINISH);
        let mut late_baselines = signon_baselines.clone();
        late_baselines.push(ItemsT {
            str: Some(class_id.0.to_string()),
            data: Some(baseline.into_bytes()),
        });
        let last_full_packet = CDemoFullPacket {
            string_table: Some(CDemoStringTables {
                tables: vec![TableT {
                    table_name: Some(INSTANCE_BASELINE_TABLE_NAME.to_owned()),
                    items: late_baselines,
                    ..TableT::default()
                }],
            }),
            ..CDemoFullPacket::default()
        };

        let mut entity_data = BitWriter::new();
        entity_data
            .write_ubitvar(Self::ENTITY_INDEX_DELTA)
            .write_bits(ENTITY_CREATE_OPERATION, ENTITY_OPERATION_BITS)
            .write_bits(u64::from(class_id.0), class_id_bits)
            .write_bits(Self::SERIAL_NUMBER, ENTITY_SERIAL_NUMBER_BITS)
            .write_uvarint(0)
            .write_code(FINISH);
        let mut payload_sizes = BitWriter::new();
        payload_sizes.write_uvarint(u64::try_from(FINISH.len())?);
        let create =
            packet_entities_body(1, &entity_data.into_bytes(), &payload_sizes.into_bytes())?;

        push_frame(
            &mut bytes,
            CommandKind::Packet,
            Tick::Game(GameTick(1)),
            &packet_body(&[(
                PACKET_ENTITIES_MESSAGE_ID,
                packet_entities_body(0, &[], &[])?,
            )])?,
        )?;
        push_frame(
            &mut bytes,
            CommandKind::FullPacket,
            Tick::Game(Self::FIRST_FULL_PACKET_TICK),
            &CDemoFullPacket::default().encode_to_vec(),
        )?;
        push_frame(
            &mut bytes,
            CommandKind::Packet,
            Tick::Game(Self::CREATE_TICK),
            &packet_body(&[(PACKET_ENTITIES_MESSAGE_ID, create)])?,
        )?;
        push_frame(
            &mut bytes,
            CommandKind::FullPacket,
            Tick::Game(Self::LAST_FULL_PACKET_TICK),
            &last_full_packet.encode_to_vec(),
        )?;
        Ok(Self { bytes, class_id })
    }

    fn entity_reader(&self) -> TestResult<EntityReader<Cursor<Vec<u8>>>> {
        Ok(EntityReader::with_options(
            FrameReader::new(Cursor::new(self.bytes.clone()))?,
            EntityOptions::default(),
        )?)
    }

    fn is_missing_baseline(&self, error: &DemoError) -> bool {
        matches!(
            error,
            DemoError::Entity {
                tick: Tick::Game(tick),
                source: EntityError::MissingBaseline { location },
            } if *tick == Self::CREATE_TICK && location.class_id == self.class_id
        )
    }
}

#[test]
fn a_backward_seek_keeps_only_the_baselines_of_the_restored_tables() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let late_baseline = LateBaselineDemo::new(&demo.path)?;

    let mut straight = late_baseline.entity_reader()?;
    let error = first_error(&mut straight)?;
    assert!(
        late_baseline.is_missing_baseline(&error),
        "a straight read creates the class before its baseline: {error}"
    );

    let mut sought = late_baseline.entity_reader()?;
    sought.seek(LateBaselineDemo::LAST_FULL_PACKET_TICK)?;
    sought.seek(LateBaselineDemo::FIRST_FULL_PACKET_TICK)?;
    let create = sought.next_header();
    assert!(
        create
            .as_ref()
            .is_err_and(|error| late_baseline.is_missing_baseline(error)),
        "after a backward seek past the baseline: {create:?}"
    );
    Ok(())
}
