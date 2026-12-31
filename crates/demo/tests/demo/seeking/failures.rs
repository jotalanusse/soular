use super::*;

type ExpectedError = fn(&DemoError) -> bool;
type PacketMessages = Vec<(MessageId, Vec<u8>)>;

struct ChangedDemo {
    bytes: Vec<u8>,
    first: FullPacketPosition,
    second: FullPacketPosition,
}

impl ChangedDemo {
    fn with_second_full_packet_body(path: &Path, body: &[u8]) -> TestResult<Self> {
        let [first, second, third] = first_full_packets(path)?;
        let prefix = read_prefix(path, third.offset_bytes)?;
        Ok(Self {
            bytes: with_frame(&prefix, second.offset_bytes, CommandKind::FullPacket, body)?,
            first,
            second,
        })
    }

    fn with_first_packet_containing(
        path: &Path,
        message_id: MessageId,
        change: impl FnOnce(PacketMessages) -> TestResult<Vec<u8>>,
    ) -> TestResult<Self> {
        let [first, second, third] = first_full_packets(path)?;
        let prefix = read_prefix(path, third.offset_bytes)?;
        let (frame, messages) = first_packet_containing(&prefix, message_id)?;
        Ok(Self {
            bytes: with_frame(&prefix, frame.offset_bytes, frame.kind, &change(messages)?)?,
            first,
            second,
        })
    }

    fn frame_reader(&self) -> TestResult<FrameReader<Cursor<Vec<u8>>>> {
        Ok(FrameReader::new(Cursor::new(self.bytes.clone()))?)
    }
}

#[derive(Debug)]
struct SharedBytes {
    bytes: Rc<RefCell<Vec<u8>>>,
    position_bytes: u64,
}

impl Read for SharedBytes {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let bytes = self.bytes.borrow();
        let mut cursor = Cursor::new(bytes.as_slice());
        cursor.set_position(self.position_bytes);
        let read_size_bytes = cursor.read(buffer)?;
        self.position_bytes = cursor.position();
        Ok(read_size_bytes)
    }
}

impl Seek for SharedBytes {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        let bytes = self.bytes.borrow();
        let mut cursor = Cursor::new(bytes.as_slice());
        cursor.set_position(self.position_bytes);
        self.position_bytes = cursor.seek(position)?;
        Ok(self.position_bytes)
    }
}

fn table_corruptions() -> Vec<(&'static str, Vec<u8>, ExpectedError)> {
    let unknown_table = CDemoFullPacket {
        string_table: Some(CDemoStringTables {
            tables: vec![TableT {
                table_name: Some("not a string table".to_owned()),
                ..TableT::default()
            }],
        }),
        ..CDemoFullPacket::default()
    };
    vec![
        (
            "a field tag cut inside its varint",
            vec![0xff, 0xff],
            |error| {
                matches!(
                    error,
                    DemoError::Decode {
                        kind: CommandKind::FullPacket,
                        ..
                    }
                )
            },
        ),
        (
            "a snapshot of an unknown table",
            unknown_table.encode_to_vec(),
            |error| {
                matches!(
                    error,
                    DemoError::StringTable {
                        source: StringTableError::UnknownSnapshotTable { .. },
                        ..
                    }
                )
            },
        ),
    ]
}

fn entity_corruptions() -> Vec<(&'static str, Vec<u8>, ExpectedError)> {
    let bad_message_list = CDemoFullPacket {
        packet: Some(CDemoPacket {
            data: Some(message_past_end()),
        }),
        ..CDemoFullPacket::default()
    };
    let mut corruptions = table_corruptions();
    corruptions.push((
        "a message longer than its packet",
        bad_message_list.encode_to_vec(),
        |error| matches!(error, DemoError::InvalidMessageList { .. }),
    ));
    corruptions
}

fn message_past_end() -> Vec<u8> {
    let mut packet_data = BitWriter::new();
    packet_data
        .write_ubitvar(PACKET_ENTITIES_MESSAGE_ID.0)
        .write_uvarint(64);
    packet_data.into_bytes()
}

fn first_packet_containing(
    prefix: &[u8],
    message_id: MessageId,
) -> TestResult<(Frame, PacketMessages)> {
    let mut frame_reader = FrameReader::new(prefix)?;
    while let Some(frame) = frame_reader.next_frame()? {
        if !matches!(frame.kind, CommandKind::Packet | CommandKind::SignonPacket) {
            continue;
        }
        let packet_data = CDemoPacket::decode(frame_reader.read_body()?)?
            .data
            .unwrap_or_default();
        let mut packet_message_reader = PacketMessageReader::new(&packet_data, frame.tick);
        let mut messages = Vec::new();
        while let Some(message) = packet_message_reader.next_message()? {
            messages.push((message.message_id, message.body.to_vec()));
        }
        if messages
            .iter()
            .any(|(contained_id, _)| *contained_id == message_id)
        {
            return Ok((frame, messages));
        }
    }
    Err(format!("no packet has message {message_id}").into())
}

fn with_body_of_every(
    message_id: MessageId,
    body: &[u8],
    messages: PacketMessages,
) -> TestResult<Vec<u8>> {
    let messages: Vec<_> = messages
        .into_iter()
        .map(|(contained_id, contained_body)| {
            if contained_id == message_id {
                (contained_id, body.to_vec())
            } else {
                (contained_id, contained_body)
            }
        })
        .collect();
    packet_body(&messages)
}

fn is_caused_by(error: &DemoError, is_cause: impl Fn(&DemoError) -> bool) -> bool {
    let (DemoError::SignonTablesUnreadable {
        source: Some(cause),
    }
    | DemoError::EntitiesUnreadable {
        source: Some(cause),
    }) = error
    else {
        return false;
    };
    is_cause(cause)
}

#[test]
fn a_message_reader_that_fails_to_seek_fails_every_read_until_a_later_seek() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let [first, second, third] = first_full_packets(&demo.path)?;
    let bytes = Rc::new(RefCell::new(read_prefix(&demo.path, third.offset_bytes)?));
    let mut reader = MessageReader::new(FrameReader::new(SharedBytes {
        bytes: Rc::clone(&bytes),
        position_bytes: 0,
    })?)?;
    reader.seek(first.tick)?;
    let changed = with_frame(
        &bytes.borrow(),
        second.offset_bytes,
        CommandKind::SyncTick,
        &[],
    )?;
    *bytes.borrow_mut() = changed;

    let error = reader.seek(second.tick).unwrap_err();
    assert!(
        matches!(
            error,
            DemoError::InvalidFullPacketPosition { offset_bytes }
                if offset_bytes == second.offset_bytes
        ),
        "a seek to a full packet that became another frame: {error}"
    );
    assert!(
        matches!(reader.next_header(), Err(DemoError::AfterError)),
        "next_header after the failed seek"
    );
    assert!(
        matches!(reader.next_message(), Err(DemoError::AfterError)),
        "next_message after the failed seek"
    );
    assert!(
        matches!(reader.read_body(), Err(DemoError::AfterError)),
        "read_body after the failed seek"
    );

    reader.seek(first.tick)?;
    let mut straight = MessageReader::new(FrameReader::new(Cursor::new(bytes.borrow().clone()))?)?;
    straight.read_to_end_of(first.tick)?;
    assert_eq!(
        reader.next_header()?,
        straight.next_header()?,
        "the first message after a later seek"
    );
    Ok(())
}

#[test]
fn a_string_table_reader_that_fails_to_seek_fails_every_read_until_a_later_seek() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    for (case, body, is_expected) in table_corruptions() {
        let changed = ChangedDemo::with_second_full_packet_body(&demo.path, &body)?;
        let mut reader = StringTableReader::new(changed.frame_reader()?)?;
        let error = reader.seek(changed.second.tick).unwrap_err();
        assert!(is_expected(&error), "{case}: the seek fails with {error}");
        assert!(
            matches!(reader.next_header(), Err(DemoError::AfterError)),
            "{case}: next_header after the failed seek"
        );
        assert!(
            matches!(reader.next_message(), Err(DemoError::AfterError)),
            "{case}: next_message after the failed seek"
        );

        reader.seek(changed.first.tick)?;
        let mut straight = StringTableReader::new(changed.frame_reader()?)?;
        straight.read_to_end_of(changed.first.tick)?;
        assert_same_tables(
            case,
            changed.first.tick,
            straight.string_tables(),
            reader.string_tables(),
        );
        assert!(
            reader.next_header()?.is_some(),
            "{case}: reading on after a later seek"
        );
    }
    Ok(())
}

#[test]
fn an_entity_reader_that_fails_to_seek_fails_every_read_until_a_later_seek() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    for (case, body, is_expected) in entity_corruptions() {
        let changed = ChangedDemo::with_second_full_packet_body(&demo.path, &body)?;
        let mut reader =
            EntityReader::with_options(changed.frame_reader()?, EntityOptions::default())?;
        let error = reader.seek(changed.second.tick).unwrap_err();
        assert!(is_expected(&error), "{case}: the seek fails with {error}");
        assert!(
            matches!(reader.next_header(), Err(DemoError::AfterError)),
            "{case}: next_header after the failed seek"
        );
        assert!(
            matches!(reader.next_message(), Err(DemoError::AfterError)),
            "{case}: next_message after the failed seek"
        );

        reader.seek(changed.first.tick)?;
        let mut straight =
            EntityReader::with_options(changed.frame_reader()?, EntityOptions::default())?;
        let mut written = HashSet::new();
        read_up_to(&mut straight, changed.first.tick, &mut written)?;
        assert_same_state(case, changed.first.tick, &straight, &reader, &written)?;
        assert!(
            reader.next_header()?.is_some(),
            "{case}: reading on after a later seek"
        );
    }
    Ok(())
}

#[test]
fn a_table_error_in_the_signon_fails_every_later_seek() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let changed = ChangedDemo::with_first_packet_containing(
        &demo.path,
        CREATE_STRING_TABLE_MESSAGE_ID,
        |messages| with_body_of_every(CREATE_STRING_TABLE_MESSAGE_ID, &[0xff, 0xff], messages),
    )?;
    let target = changed.second.tick;
    let is_signon_table_error = |error: &DemoError| {
        matches!(
            error,
            DemoError::StringTable {
                tick: Tick::Signon,
                ..
            }
        )
    };

    let mut reader = StringTableReader::new(changed.frame_reader()?)?;
    let error = reader.seek(target).unwrap_err();
    assert!(
        is_caused_by(&error, is_signon_table_error),
        "a string-table seek that reads the signon: {error}"
    );
    let error = reader.seek(target).unwrap_err();
    assert!(
        matches!(error, DemoError::SignonTablesUnreadable { source: None }),
        "a second string-table seek: {error}"
    );

    let mut reader = StringTableReader::new(changed.frame_reader()?)?;
    let error = first_error(&mut reader)?;
    assert!(is_signon_table_error(&error), "the first error: {error}");
    loop {
        match reader.next_header() {
            Ok(Some(header)) if header.tick != Tick::Signon => break,
            Ok(Some(_)) | Err(DemoError::StringTable { .. }) => {}
            Ok(None) => return Err("the demo ends in the signon".into()),
            Err(error) => return Err(error.into()),
        }
    }
    let error = reader.seek(target).unwrap_err();
    assert!(
        matches!(error, DemoError::SignonTablesUnreadable { source: None }),
        "a string-table seek after reading past the signon: {error}"
    );

    let mut reader = EntityReader::with_options(changed.frame_reader()?, EntityOptions::default())?;
    let error = reader.seek(target).unwrap_err();
    assert!(
        is_caused_by(&error, is_signon_table_error),
        "an entity seek that reads the signon: {error}"
    );
    Ok(())
}

#[test]
fn after_an_input_error_in_the_signon_only_the_message_reader_can_seek() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let changed = ChangedDemo::with_first_packet_containing(
        &demo.path,
        CREATE_STRING_TABLE_MESSAGE_ID,
        |_| {
            Ok(CDemoPacket {
                data: Some(message_past_end()),
            }
            .encode_to_vec())
        },
    )?;
    let target = changed.second.tick;
    let is_signon_input_error = |error: &DemoError| {
        matches!(
            error,
            DemoError::InvalidMessageList {
                tick: Tick::Signon,
                ..
            }
        )
    };

    let mut reader = StringTableReader::new(changed.frame_reader()?)?;
    let error = reader.seek(target).unwrap_err();
    assert!(
        is_caused_by(&error, is_signon_input_error),
        "a string-table seek that reads the signon: {error}"
    );
    let mut reader = StringTableReader::new(changed.frame_reader()?)?;
    let error = first_error(&mut reader)?;
    assert!(is_signon_input_error(&error), "the first error: {error}");
    let error = reader.seek(target).unwrap_err();
    assert!(
        matches!(error, DemoError::SignonTablesUnreadable { source: None }),
        "a string-table seek after the error: {error}"
    );

    let mut reader = EntityReader::with_options(changed.frame_reader()?, EntityOptions::default())?;
    let error = reader.seek(target).unwrap_err();
    assert!(
        is_caused_by(&error, is_signon_input_error),
        "an entity seek that reads the signon: {error}"
    );
    let mut reader = EntityReader::with_options(changed.frame_reader()?, EntityOptions::default())?;
    let error = first_error(&mut reader)?;
    assert!(is_signon_input_error(&error), "the first error: {error}");
    let error = reader.seek(target).unwrap_err();
    assert!(
        matches!(error, DemoError::EntitiesUnreadable { source: None }),
        "an entity seek after the error: {error}"
    );

    let mut reader = MessageReader::new(changed.frame_reader()?)?;
    let error = first_error(&mut reader)?;
    assert!(is_signon_input_error(&error), "the first error: {error}");
    reader.seek(target)?;
    assert!(
        reader.next_header()?.is_some(),
        "the message reader reads on after a seek"
    );
    Ok(())
}

#[test]
fn an_error_in_the_first_entity_data_is_recovered_by_a_seek() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let changed = ChangedDemo::with_first_packet_containing(
        &demo.path,
        PACKET_ENTITIES_MESSAGE_ID,
        |messages| with_body_of_every(PACKET_ENTITIES_MESSAGE_ID, &[0xff, 0xff], messages),
    )?;
    let target = changed.second.tick;

    let mut reader = EntityReader::with_options(changed.frame_reader()?, EntityOptions::default())?;
    let error = first_error(&mut reader)?;
    assert!(
        matches!(error, DemoError::Entity { .. }),
        "the first error: {error}"
    );
    reader.seek(target)?;
    let mut straight = entity_reader(&demo.path, EntityOptions::default())?;
    let mut written = HashSet::new();
    read_up_to(&mut straight, target, &mut written)?;
    assert_same_state("entity data", target, &straight, &reader, &written)?;

    let mut reader = EntityReader::with_options(changed.frame_reader()?, EntityOptions::default())?;
    reader.seek(target)?;
    assert_same_state("entity data", target, &straight, &reader, &written)?;
    Ok(())
}

#[test]
fn a_demo_that_ends_in_the_signon_has_no_tables_to_seek_from() -> TestResult {
    let signon_packet = packet_body(&[(LEGACY_GAME_EVENT_MESSAGE_ID, Vec::new())])?;
    let bytes = synthetic_demo(&[(CommandKind::SignonPacket, Tick::Signon, signon_packet)])?;
    let mut reader = StringTableReader::new(FrameReader::new(Cursor::new(bytes))?)?;
    let error = reader.seek(GameTick(1)).unwrap_err();
    assert!(matches!(error, DemoError::NoSignonTables), "{error}");
    Ok(())
}

#[test]
fn a_demo_without_entity_messages_has_no_entities_to_seek_in() -> TestResult {
    let packet = packet_body(&[(LEGACY_GAME_EVENT_MESSAGE_ID, Vec::new())])?;
    let bytes = synthetic_demo(&[(CommandKind::Packet, Tick::Game(GameTick(1)), packet)])?;
    let mut reader = EntityReader::with_options(
        FrameReader::new(Cursor::new(bytes))?,
        EntityOptions::default(),
    )?;
    let error = reader.seek(GameTick(1)).unwrap_err();
    assert!(matches!(error, DemoError::NoEntities), "{error}");
    Ok(())
}
