use std::path::Path;

use prost::Message as _;

use soular_definitions::{
    ALIASES_FILE_NAME, CLASS_INFO_FILE_NAME, ClassTypes, CoordinateSettings, DataKind,
    FIELD_TYPES_FILE_NAME, FieldTypes, GameDataStore, QuantizedFloatAlias, SEND_TABLES_FILE_NAME,
    SchemaBundle, SerializerReference, StoredFile, StoredSendTables, StoredSerializer,
    StoredSerializerField, VersionEntry, canonical_json,
};

use crate::error::{FileError, SchemaImportError, SchemaMessage, XtaskError};
use crate::files::read_bytes;
use crate::schema_messages::{ClassInfo, FlattenedSerializer, SendTables, SerializerField};

pub(crate) struct SchemaOutcome {
    pub(crate) schema: StoredFile,
    pub(crate) aliases: StoredFile,
    pub(crate) has_coordinate_settings: bool,
}

impl SchemaOutcome {
    pub(crate) fn from_store(
        store: &GameDataStore,
        entry: &VersionEntry,
    ) -> Result<Self, XtaskError> {
        let schema = SchemaBundle::from_store(store, &entry.schema_bundle_sha256)?;
        let send_tables = StoredSendTables::from_store(store, &schema.send_tables_sha256)?;
        Ok(Self {
            schema: StoredFile {
                sha256: entry.schema_bundle_sha256,
                is_new: false,
            },
            aliases: StoredFile {
                sha256: entry.aliases_sha256,
                is_new: false,
            },
            has_coordinate_settings: send_tables.coordinate_settings.is_some(),
        })
    }
}

pub(crate) struct ReadSchema {
    pub(crate) schema: StoredSendTables,
    pub(crate) aliases: Vec<QuantizedFloatAlias>,
}

struct Symbols<'message> {
    path: &'message Path,
    symbols: &'message [String],
}

impl Symbols<'_> {
    fn optional(&self, index: Option<i32>) -> Result<Option<String>, SchemaImportError> {
        index
            .map(|index| {
                usize::try_from(index)
                    .ok()
                    .and_then(|position| self.symbols.get(position))
                    .cloned()
                    .ok_or_else(|| SchemaImportError::UnknownSchemaSymbol {
                        path: self.path.to_path_buf(),
                        index,
                    })
            })
            .transpose()
    }

    fn required(&self, index: Option<i32>) -> Result<String, SchemaImportError> {
        self.optional(index)?
            .ok_or_else(|| SchemaImportError::MissingSchemaSymbol {
                path: self.path.to_path_buf(),
            })
    }
}

pub(crate) fn import_schema(
    built: &Path,
    store: &GameDataStore,
) -> Result<SchemaOutcome, XtaskError> {
    let read = read_built_schema(built)?;
    let field_types_path = built.join(FIELD_TYPES_FILE_NAME);
    let classes: Vec<ClassTypes> = serde_json::from_slice(&read_bytes(&field_types_path)?)
        .map_err(|source| FileError::InvalidJson {
            path: field_types_path,
            source,
        })?;
    let has_coordinate_settings = read.schema.coordinate_settings.is_some();
    let send_tables = read.schema.write_to_store(store)?;
    let field_types = FieldTypes(classes).write_to_store(store)?;
    let schema = SchemaBundle {
        send_tables_sha256: send_tables.sha256,
        field_types_sha256: field_types.sha256,
    }
    .write_to_store(store)?;
    let aliases = store.write(DataKind::Aliases, canonical_json(&read.aliases)?.as_bytes())?;
    Ok(SchemaOutcome {
        schema,
        aliases,
        has_coordinate_settings,
    })
}

pub(crate) fn schema_from_bodies(
    path: &Path,
    send_tables: &[u8],
    class_info: &[u8],
) -> Result<StoredSendTables, XtaskError> {
    let invalid = |message: SchemaMessage| {
        move |source| SchemaImportError::InvalidSchemaMessage {
            path: path.to_path_buf(),
            message,
            source,
        }
    };
    let send_tables =
        SendTables::decode(send_tables).map_err(invalid(SchemaMessage::SendTables))?;
    let flattened = FlattenedSerializer::decode_length_delimited(
        send_tables.data.unwrap_or_default().as_slice(),
    )
    .map_err(invalid(SchemaMessage::FlattenedSerializer))?;
    let class_info = ClassInfo::decode(class_info).map_err(invalid(SchemaMessage::ClassInfo))?;
    let symbols = Symbols {
        path,
        symbols: &flattened.symbols,
    };
    let mut serializers = Vec::with_capacity(flattened.serializers.len());
    for serializer in &flattened.serializers {
        let fields = serializer
            .fields_index
            .iter()
            .map(|field_index| {
                let field = usize::try_from(*field_index)
                    .ok()
                    .and_then(|position| flattened.fields.get(position))
                    .ok_or_else(|| SchemaImportError::UnknownSchemaField {
                        path: path.to_path_buf(),
                        index: *field_index,
                    })?;
                schema_field(&symbols, field)
            })
            .collect::<Result<_, XtaskError>>()?;
        serializers.push(StoredSerializer {
            name: symbols.required(serializer.serializer_name_sym)?,
            version: serializer.serializer_version.unwrap_or_default(),
            fields,
        });
    }
    let coordinate_settings = flattened
        .coord_size_params
        .map(|parameters| CoordinateSettings {
            coordinate_integer_bits: parameters.coord_integer_bits.unwrap_or_default(),
            coordinate_fractional_bits: parameters.coord_fractional_bits.unwrap_or_default(),
            multiplayer_integer_bits: parameters.coord_integer_bits_mp.unwrap_or_default(),
            multiplayer_fractional_bits: parameters.coord_fractional_bits_mp.unwrap_or_default(),
            normal_fractional_bits: parameters.normal_fractional_bits.unwrap_or_default(),
            angle_bits: parameters.angle_bits.unwrap_or_default(),
        });
    Ok(StoredSendTables::new(
        coordinate_settings,
        class_names(path, class_info)?,
        serializers,
    ))
}

fn read_built_schema(built: &Path) -> Result<ReadSchema, XtaskError> {
    let send_tables = read_bytes(&built.join(SEND_TABLES_FILE_NAME))?;
    let class_info = read_bytes(&built.join(CLASS_INFO_FILE_NAME))?;
    let aliases_path = built.join(ALIASES_FILE_NAME);
    let aliases = serde_json::from_slice(&read_bytes(&aliases_path)?).map_err(|source| {
        FileError::InvalidJson {
            path: aliases_path,
            source,
        }
    })?;
    Ok(ReadSchema {
        schema: schema_from_bodies(built, &send_tables, &class_info)?,
        aliases,
    })
}

fn schema_field(
    symbols: &Symbols<'_>,
    field: &SerializerField,
) -> Result<StoredSerializerField, XtaskError> {
    let serializer = symbols
        .optional(field.field_serializer_name_sym)?
        .map(|name| SerializerReference {
            name,
            version: field.field_serializer_version.unwrap_or_default(),
        });
    let polymorphic_types = field
        .polymorphic_types
        .iter()
        .map(|polymorphic| {
            Ok(SerializerReference {
                name: symbols.required(polymorphic.polymorphic_field_serializer_name_sym)?,
                version: polymorphic
                    .polymorphic_field_serializer_version
                    .unwrap_or_default(),
            })
        })
        .collect::<Result<_, XtaskError>>()?;
    Ok(StoredSerializerField {
        name: symbols.required(field.var_name_sym)?,
        send_node: symbols
            .optional(field.send_node_sym)?
            .filter(|node| !node.is_empty()),
        field_type: symbols.required(field.var_type_sym)?,
        serializer,
        encoder: symbols.optional(field.var_encoder_sym)?,
        width_bits: field.bit_count,
        low: field.low_value,
        high: field.high_value,
        encode_flags: field.encode_flags,
        value_serializer: symbols.optional(field.var_serializer_sym)?,
        polymorphic_types,
        signed_enum: field
            .var_enum_info
            .as_ref()
            .and_then(|info| info.is_signed_enum),
    })
}

fn class_names(path: &Path, class_info: ClassInfo) -> Result<Vec<String>, SchemaImportError> {
    let mut classes: Vec<(i32, String)> = class_info
        .classes
        .into_iter()
        .map(|class| {
            (
                class.class_id.unwrap_or(-1),
                class.network_name.unwrap_or_default(),
            )
        })
        .collect();
    classes.sort_by_key(|(class_id, _)| *class_id);
    let ids_are_dense = classes
        .iter()
        .enumerate()
        .all(|(position, (class_id, _))| usize::try_from(*class_id).ok() == Some(position));
    if !ids_are_dense {
        return Err(SchemaImportError::InvalidClassIds {
            path: path.to_path_buf(),
        });
    }
    Ok(classes.into_iter().map(|(_, name)| name).collect())
}

#[cfg(test)]
mod tests {
    use soular_corpus::{Corpus, DemoSelection, try_in_parallel};
    use soular_definitions::VersionTable;
    use soular_ids::{GameVersion, Sha256};
    use soular_test_support::TestResult;

    use soular_demo::Demo;
    use soular_protos::{CsvcMsgServerInfo, SERVER_INFO_MESSAGE_ID, decode};

    use super::*;
    use crate::paths::workspace_stores;

    struct StoredSchema {
        sha256: Sha256,
        schema: StoredSendTables,
        aliases: Vec<QuantizedFloatAlias>,
    }

    fn stored_schema(game_version: GameVersion) -> TestResult<StoredSchema> {
        let store = GameDataStore::new(workspace_stores().root());
        let entry = VersionTable::from_directory(store.stores().root())?
            .get(game_version)
            .cloned()
            .ok_or("the version has no schema")?;
        let bundle = SchemaBundle::from_store(&store, &entry.schema_bundle_sha256)?;
        Ok(StoredSchema {
            schema: StoredSendTables::from_store(&store, &bundle.send_tables_sha256)?,
            sha256: bundle.send_tables_sha256,
            aliases: store.read_json(DataKind::Aliases, &entry.aliases_sha256)?,
        })
    }

    fn read_replay(path: &Path) -> TestResult<ReadSchema> {
        let demo = Demo::open(path)?;
        let mut reader = demo.into_message_reader();
        let mut server_info = None;
        loop {
            let frames = reader.schema_frames();
            if server_info.is_some() && frames.send_tables.is_some() && frames.class_info.is_some()
            {
                break;
            }
            let message = reader
                .next_message()?
                .ok_or("the demo ends before its schema")?;
            if message.message_id == SERVER_INFO_MESSAGE_ID && server_info.is_none() {
                server_info = Some(message.body.to_vec());
            }
        }
        let frames = reader.schema_frames();
        let (Some(send_tables), Some(class_info), Some(server_info)) =
            (&frames.send_tables, &frames.class_info, &server_info)
        else {
            return Err("the demo has no schema".into());
        };
        let schema = schema_from_bodies(path, send_tables, class_info)?;
        let server_info: CsvcMsgServerInfo = decode(server_info)?;
        let mut aliases: Vec<QuantizedFloatAlias> = server_info
            .game_session_config
            .unwrap_or_default()
            .quantized_float_encoder_aliases
            .into_iter()
            .map(|alias| QuantizedFloatAlias {
                name: alias.name.unwrap_or_default(),
                width_bits: alias.bit_count.unwrap_or_default(),
                encode_flags: alias.encode_flags.unwrap_or_default(),
                low: alias.min_value.unwrap_or_default(),
                high: alias.max_value.unwrap_or_default(),
                is_range_checked: alias.validate.unwrap_or_default(),
            })
            .collect();
        aliases.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(ReadSchema { schema, aliases })
    }

    fn aliases_agree(carried: &[QuantizedFloatAlias], stored: &[QuantizedFloatAlias]) -> bool {
        carried.iter().all(|alias| stored.contains(alias))
    }

    #[test]
    fn a_required_symbol_without_an_index_is_a_missing_symbol() {
        let path = Path::new("send_tables.binpb");
        let symbols = Symbols {
            path,
            symbols: &["m_iHealth".to_owned()],
        };
        assert_eq!(symbols.required(Some(0)).ok().as_deref(), Some("m_iHealth"));
        let result = symbols.required(None);
        assert!(
            matches!(&result, Err(SchemaImportError::MissingSchemaSymbol { path: found }) if found == path),
            "{result:?}"
        );
    }

    #[test]
    fn every_corpus_replay_equals_the_stored_schema_of_its_version() -> TestResult {
        let corpus = Corpus::open_workspace()?;
        try_in_parallel(
            &corpus.present_demos(DemoSelection::All)?,
            |demo| -> TestResult {
                let stored = stored_schema(demo.manifest_entry.game_version)?;
                let replay = read_replay(&demo.path)?;
                assert_eq!(
                    replay.schema.sha256()?,
                    stored.sha256,
                    "{}",
                    demo.path.display()
                );
                assert_eq!(replay.schema, stored.schema, "{}", demo.path.display());
                assert!(
                    aliases_agree(&replay.aliases, &stored.aliases),
                    "{}",
                    demo.path.display()
                );
                Ok(())
            },
        )?;
        Ok(())
    }

    #[test]
    fn a_changed_field_or_alias_no_longer_matches_the_stored_schema() -> TestResult {
        let corpus = Corpus::open_workspace()?;
        let Some(demo) = corpus.newest_tracked_demo()? else {
            return Ok(());
        };
        let stored = stored_schema(demo.manifest_entry.game_version)?;
        let mut replay = read_replay(&demo.path)?;
        replay.aliases[0].width_bits += 1;
        assert!(!aliases_agree(&replay.aliases, &stored.aliases));
        let field = replay
            .schema
            .serializers
            .iter_mut()
            .flat_map(|serializer| serializer.fields.iter_mut())
            .find(|field| field.width_bits.is_some())
            .ok_or("no field has a width")?;
        field.width_bits = field.width_bits.map(|width_bits| width_bits + 1);
        assert_ne!(replay.schema.sha256()?, stored.sha256);
        assert_ne!(replay.schema, stored.schema);
        Ok(())
    }
}
