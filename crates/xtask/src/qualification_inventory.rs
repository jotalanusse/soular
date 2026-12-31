use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use prost::Message;
use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto};
use serde::Serialize;
use soular_ids::{GameVersion, Sha256};

use soular_definitions::{
    ClassTypes, CoordinateSettings, DataKind, DefinitionsError, FieldTypes, GameData,
    GameDataStore, MessageCatalog, MessageCatalogEntry, MessageResolution, NamedKind,
    NativeFieldPathCodebook, ProtoMessageDeclaration, ProtoSetBundle, ProtoSetProblem,
    ProtoSourceBundle, QuantizedFloatAlias, SchemaBundle, StoredSendTables, StoredSerializerField,
    TypeSet, VersionEntry, visit_messages_postorder,
};

#[derive(Debug, Serialize)]
pub(crate) struct QualificationInventory<'data> {
    schema_version: u32,
    claim: &'static str,
    versions: &'data BTreeMap<GameVersion, VersionEntry>,
    proto_sets: BTreeMap<Sha256, ProtoSetBundle>,
    proto_sources: BTreeMap<Sha256, ProtoSourceBundle>,
    protobuf_files: BTreeMap<Sha256, ProtoFile>,
    message_catalogs: BTreeMap<Sha256, BTreeMap<u32, Association>>,
    field_path_sources: BTreeMap<Sha256, NativeFieldPathCodebook>,
    schemas: BTreeMap<Sha256, SchemaBundle>,
    send_tables: BTreeMap<Sha256, SendTables>,
    field_types: BTreeMap<Sha256, Vec<ClassTypes>>,
    type_sets: BTreeMap<Sha256, TypeSet>,
    aliases: BTreeMap<Sha256, Vec<Alias>>,
}

impl<'data> QualificationInventory<'data> {
    pub(crate) fn build(data: &'data GameData) -> Result<Self, DefinitionsError> {
        let mut inventory = Self {
            schema_version: 1,
            claim: "declarations_and_source_facts_only",
            versions: data.versions.entries(),
            proto_sets: BTreeMap::new(),
            proto_sources: BTreeMap::new(),
            protobuf_files: BTreeMap::new(),
            message_catalogs: BTreeMap::new(),
            field_path_sources: BTreeMap::new(),
            schemas: BTreeMap::new(),
            send_tables: BTreeMap::new(),
            field_types: BTreeMap::new(),
            type_sets: BTreeMap::new(),
            aliases: BTreeMap::new(),
        };
        for version in data.versions.entries().values() {
            inventory.add_proto_data(&data.store, version)?;
            inventory.add_entity_data(&data.store, version)?;
        }
        Ok(inventory)
    }

    fn add_proto_data(
        &mut self,
        store: &GameDataStore,
        version: &VersionEntry,
    ) -> Result<(), DefinitionsError> {
        if let Entry::Vacant(entry) = self.proto_sets.entry(version.proto_set_sha256) {
            let bundle = ProtoSetBundle::from_store(store, entry.key())?;
            for (name, reference) in &bundle.files {
                add_descriptor(
                    store,
                    &mut self.protobuf_files,
                    name,
                    reference.descriptor_sha256,
                )?;
            }
            entry.insert(bundle);
        }
        let hash = version.proto_source_sha256;
        if let Entry::Vacant(entry) = self.proto_sources.entry(hash) {
            let source = ProtoSourceBundle::from_store(store, &hash)?;
            for descriptor in source
                .libraries
                .iter()
                .flat_map(|library| &library.descriptors)
            {
                add_descriptor(
                    store,
                    &mut self.protobuf_files,
                    &descriptor.file_name,
                    descriptor.descriptor_sha256,
                )?;
            }
            entry.insert(source);
        }
        populate(
            &mut self.message_catalogs,
            version.message_catalog_sha256,
            |hash| {
                let catalog: MessageCatalog = store.read_json(DataKind::MessageCatalog, hash)?;
                Ok(catalog
                    .entries
                    .into_iter()
                    .map(|(id, entry)| {
                        let resolution = entry.resolution();
                        (id, Association { resolution, entry })
                    })
                    .collect())
            },
        )?;
        populate(
            &mut self.field_path_sources,
            version.field_path_source_sha256,
            |hash| store.read_json(DataKind::FieldPathSource, hash),
        )?;
        Ok(())
    }

    fn add_entity_data(
        &mut self,
        store: &GameDataStore,
        version: &VersionEntry,
    ) -> Result<(), DefinitionsError> {
        if let Entry::Vacant(entry) = self.schemas.entry(version.schema_bundle_sha256) {
            let schema = SchemaBundle::from_store(store, entry.key())?;
            populate(&mut self.send_tables, schema.send_tables_sha256, |hash| {
                Ok(StoredSendTables::from_store(store, hash)?.into())
            })?;
            populate(&mut self.field_types, schema.field_types_sha256, |hash| {
                Ok(FieldTypes::from_store(store, hash)?.0)
            })?;
            entry.insert(schema);
        }
        populate(&mut self.type_sets, version.type_set_sha256, |hash| {
            TypeSet::from_store(store, hash)
        })?;
        populate(&mut self.aliases, version.aliases_sha256, |hash| {
            let aliases: Vec<QuantizedFloatAlias> = store.read_json(DataKind::Aliases, hash)?;
            Ok(aliases.into_iter().map(Alias::from).collect())
        })
    }
}

#[derive(Debug, Serialize)]
struct Association {
    resolution: MessageResolution,
    #[serde(flatten)]
    entry: MessageCatalogEntry,
}

#[derive(Debug, Serialize)]
struct ProtoFile {
    name: String,
    package: String,
    syntax: String,
    messages: Vec<ProtoMessage>,
}

#[derive(Debug, Serialize)]
struct ProtoMessage {
    full_name: String,
    message_indices: Vec<usize>,
    is_map_entry: bool,
    oneofs: Vec<String>,
    fields: Vec<ProtoField>,
}

impl ProtoMessage {
    fn new(message: &DescriptorProto, declaration: ProtoMessageDeclaration) -> Self {
        Self {
            full_name: declaration.full_name,
            message_indices: declaration.message_indices,
            is_map_entry: message
                .options
                .as_ref()
                .is_some_and(prost_types::MessageOptions::map_entry),
            oneofs: message
                .oneof_decl
                .iter()
                .map(|oneof| oneof.name().to_owned())
                .collect(),
            fields: message.field.iter().map(ProtoField::from).collect(),
        }
    }
}

#[derive(Debug, Serialize)]
struct ProtoField {
    number: i32,
    name: String,
    kind: &'static str,
    label: &'static str,
    type_name: Option<String>,
    default_value: Option<String>,
    oneof_index: Option<i32>,
    is_packed: bool,
}

impl From<&FieldDescriptorProto> for ProtoField {
    fn from(field: &FieldDescriptorProto) -> Self {
        Self {
            number: field.number(),
            name: field.name().to_owned(),
            kind: field.r#type().as_str_name(),
            label: field.label().as_str_name(),
            type_name: field.type_name.clone(),
            default_value: field.default_value.clone(),
            oneof_index: field.oneof_index,
            is_packed: field
                .options
                .as_ref()
                .is_some_and(prost_types::FieldOptions::packed),
        }
    }
}

#[derive(Debug, Serialize)]
struct SendTables {
    coordinate_settings: Option<CoordinateSettings>,
    classes: Vec<String>,
    serializers: Vec<Serializer>,
}

impl From<StoredSendTables> for SendTables {
    fn from(tables: StoredSendTables) -> Self {
        Self {
            coordinate_settings: tables.coordinate_settings,
            classes: tables.classes,
            serializers: tables
                .serializers
                .into_iter()
                .map(|serializer| Serializer {
                    name: serializer.name,
                    version: serializer.version,
                    fields: serializer
                        .fields
                        .into_iter()
                        .map(SerializerField::from)
                        .collect(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize)]
struct Serializer {
    name: String,
    version: i32,
    fields: Vec<SerializerField>,
}

#[derive(Debug, Serialize)]
struct SerializerField {
    #[serde(flatten)]
    field: StoredSerializerField,
    low_word: Option<u32>,
    high_word: Option<u32>,
}

impl From<StoredSerializerField> for SerializerField {
    fn from(mut field: StoredSerializerField) -> Self {
        Self {
            low_word: field.low.take().map(f32::to_bits),
            high_word: field.high.take().map(f32::to_bits),
            field,
        }
    }
}

#[derive(Debug, Serialize)]
struct Alias {
    name: String,
    width_bits: i32,
    encode_flags: i32,
    low_word: u32,
    high_word: u32,
    is_range_checked: bool,
}

impl From<QuantizedFloatAlias> for Alias {
    fn from(alias: QuantizedFloatAlias) -> Self {
        Self {
            name: alias.name,
            width_bits: alias.width_bits,
            encode_flags: alias.encode_flags,
            low_word: alias.low.to_bits(),
            high_word: alias.high.to_bits(),
            is_range_checked: alias.is_range_checked,
        }
    }
}

fn populate<Value>(
    artifacts: &mut BTreeMap<Sha256, Value>,
    hash: Sha256,
    read: impl FnOnce(&Sha256) -> Result<Value, DefinitionsError>,
) -> Result<(), DefinitionsError> {
    if let Entry::Vacant(entry) = artifacts.entry(hash) {
        entry.insert(read(&hash)?);
    }
    Ok(())
}

fn add_descriptor(
    store: &GameDataStore,
    files: &mut BTreeMap<Sha256, ProtoFile>,
    name: &str,
    hash: Sha256,
) -> Result<(), DefinitionsError> {
    populate(files, hash, |hash| {
        let bytes = store.read_named(
            NamedKind::ProtoDescriptor,
            &NamedKind::proto_descriptor_name(name),
            hash,
        )?;
        let descriptor = FileDescriptorProto::decode(bytes.as_slice()).map_err(|source| {
            ProtoSetProblem::InvalidProtoDescriptor {
                file_name: name.to_owned(),
                source,
            }
        })?;
        let mut messages = Vec::new();
        visit_messages_postorder(&descriptor, &mut |message, declaration| {
            messages.push(ProtoMessage::new(message, declaration));
        });
        Ok(ProtoFile {
            name: descriptor.name().to_owned(),
            package: descriptor.package().to_owned(),
            syntax: descriptor.syntax().to_owned(),
            messages,
        })
    })?;
    if let Some(file) = files.get(&hash)
        && file.name != name
    {
        return Err(ProtoSetProblem::ProtoPathMismatch {
            path: name.to_owned(),
            file_name: file.name.clone(),
        }
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use prost_types::MessageOptions;
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;

    #[test]
    fn descriptor_inventory_preserves_nested_identity_and_refuses_inconsistent_names() -> TestResult
    {
        let scratch = TemporaryDirectory::new("qualification-declarations")?;
        let store = GameDataStore::new(scratch.path());
        let descriptor = FileDescriptorProto {
            name: Some("inventory.proto".to_owned()),
            package: Some("fixture".to_owned()),
            message_type: vec![DescriptorProto {
                name: Some("Outer".to_owned()),
                nested_type: vec![DescriptorProto {
                    name: Some("Entries".to_owned()),
                    options: Some(MessageOptions {
                        map_entry: Some(true),
                        ..MessageOptions::default()
                    }),
                    field: vec![FieldDescriptorProto {
                        name: Some("key".to_owned()),
                        number: Some(1),
                        r#type: Some(prost_types::field_descriptor_proto::Type::Int32 as i32),
                        ..FieldDescriptorProto::default()
                    }],
                    ..DescriptorProto::default()
                }],
                ..DescriptorProto::default()
            }],
            ..FileDescriptorProto::default()
        };
        let descriptor = store.write_named(
            NamedKind::ProtoDescriptor,
            &NamedKind::proto_descriptor_name("inventory.proto"),
            &descriptor.encode_to_vec(),
        )?;
        let mut inventory = BTreeMap::new();
        for _ in 0..2 {
            add_descriptor(&store, &mut inventory, "inventory.proto", descriptor.sha256)?;
        }
        assert_eq!(inventory.len(), 1);
        let file = inventory
            .get(&descriptor.sha256)
            .ok_or("missing descriptor")?;
        let [entry, outer] = file.messages.as_slice() else {
            return Err("expected nested and outer declarations".into());
        };
        assert_eq!(entry.full_name, "fixture.Outer.Entries");
        assert_eq!(entry.message_indices, [0, 0]);
        assert!(entry.is_map_entry);
        assert_eq!(entry.fields[0].kind, "TYPE_INT32");
        assert_eq!(outer.full_name, "fixture.Outer");
        assert!(matches!(
            add_descriptor(&store, &mut inventory, "unrelated.proto", descriptor.sha256),
            Err(DefinitionsError::ProtoSet(
                ProtoSetProblem::ProtoPathMismatch { .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn quantization_aliases_report_ieee_words_without_float_conversion() -> TestResult {
        let alias = Alias::from(QuantizedFloatAlias {
            name: "fixture".to_owned(),
            width_bits: 11,
            encode_flags: 2,
            low: -0.0,
            high: f32::from_bits(0x7fc1_2345),
            is_range_checked: true,
        });
        let value = serde_json::to_value(alias)?;
        assert_eq!(value["low_word"], 0x8000_0000_u32);
        assert_eq!(value["high_word"], 0x7fc1_2345_u32);
        Ok(())
    }
}
