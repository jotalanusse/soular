use super::*;

#[test]
fn entity_messages_after_new_schema_frames_use_the_new_schema() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let mut bytes = signon_prefix(&demo.path)?;
    let mut signon = FrameReader::new(Cursor::new(bytes.clone()))?;
    let (mut send_tables, mut class_info) = (None, None);
    while let Some(frame) = signon.next_frame()? {
        if frame.kind == CommandKind::SendTables {
            send_tables = Some(signon.read_body()?.to_vec());
        } else if frame.kind == CommandKind::ClassInfo {
            class_info = Some(signon.read_body()?.to_vec());
        }
    }
    let send_tables = send_tables.ok_or("the signon has no send tables")?;
    let mut class_info =
        CDemoClassInfo::decode(class_info.ok_or("the signon has no class info")?.as_slice())?;
    let signon_class_count = class_info.classes.len();
    let last_class_id = class_info
        .classes
        .iter()
        .filter_map(|class| class.class_id)
        .max()
        .ok_or("the class info has no class ids")?;
    class_info
        .classes
        .retain(|class| class.class_id != Some(last_class_id));

    let entities = packet_body(&[(
        PACKET_ENTITIES_MESSAGE_ID,
        packet_entities_body(0, &[], &[])?,
    )])?;
    push_frame(
        &mut bytes,
        CommandKind::Packet,
        Tick::Game(GameTick(1)),
        &entities,
    )?;
    push_frame(
        &mut bytes,
        CommandKind::SendTables,
        Tick::Game(GameTick(2)),
        &send_tables,
    )?;
    push_frame(
        &mut bytes,
        CommandKind::ClassInfo,
        Tick::Game(GameTick(2)),
        &class_info.encode_to_vec(),
    )?;
    push_frame(
        &mut bytes,
        CommandKind::Packet,
        Tick::Game(GameTick(3)),
        &entities,
    )?;

    let mut reader = EntityReader::with_options(
        FrameReader::new(Cursor::new(bytes))?,
        EntityOptions::default(),
    )?;
    reader.read_to_end_of(GameTick(1))?;
    let signon_schema = Arc::clone(reader.schema().ok_or("no schema at tick 1")?);
    assert_eq!(
        signon_schema.classes().len(),
        signon_class_count,
        "the signon's classes"
    );
    reader.read_to_end_of(GameTick(3))?;
    let later_schema = reader.schema().ok_or("no schema at tick 3")?;
    assert!(
        !Arc::ptr_eq(&signon_schema, later_schema),
        "the second class info builds a new schema"
    );
    assert_eq!(
        later_schema.classes().len(),
        signon_class_count - 1,
        "the second class info's classes"
    );
    Ok(())
}
