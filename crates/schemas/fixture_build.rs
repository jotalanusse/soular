use std::path::{Path, PathBuf};

use soular_codegen::{TypeSetSource, render_type_sets, write_generated_rust, write_if_changed};
use soular_definitions::{
    ClassTypes, DataKind, EnumType, EnumValue, FieldType, FieldTypeFlags, FieldTypes, GameData,
    GameDataStore, ProtoSetBundle, ScalarType, SchemaBundle, StoredSendTables, TypeSet,
    VersionEntry, VersionTable, WrapperType,
};
use soular_ids::{DepotManifestId, GameVersion};
use soular_schemas_codegen::{ViewsOptions, generate_views};

const FIXTURE_VERSIONS: [GameVersion; 2] = [GameVersion(99_901), GameVersion(99_902)];
const FIXTURE_DIRECTORY: &str = "tests/schemas/fixture";
const BASE_CLASS: &str = "CContractBase";
const BASE_FIELD: &str = "m_bFlag";

pub(crate) fn generate(output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed={FIXTURE_DIRECTORY}");
    let root = output.join("accessor-fixture");
    if root.exists() {
        std::fs::remove_dir_all(&root)?;
    }
    let store = GameDataStore::new(&root);
    let proto_set = ProtoSetBundle::default().write_to_store(&store)?;
    let stored_types = contract_types().write_to_store(&store)?;
    let aliases = store.write(DataKind::Aliases, b"[]\n")?;
    let mut versions = VersionTable::default();
    for game_version in FIXTURE_VERSIONS {
        let path = PathBuf::from(format!(
            "{FIXTURE_DIRECTORY}/{game_version}/send-tables.json"
        ));
        let schema = StoredSendTables::from_json(&path, &std::fs::read_to_string(&path)?)?;
        let bundle = SchemaBundle {
            send_tables_sha256: schema.write_to_store(&store)?.sha256,
            field_types_sha256: contract_fields(&schema).write_to_store(&store)?.sha256,
        }
        .write_to_store(&store)?;
        versions.write_entry(
            store.stores().root(),
            game_version,
            VersionEntry {
                proto_set_sha256: proto_set.sha256,
                proto_source_sha256: proto_set.sha256,
                message_catalog_sha256: proto_set.sha256,
                message_sources_sha256: Vec::new(),
                field_path_source_sha256: proto_set.sha256,
                type_set_sha256: stored_types.sha256,
                schema_bundle_sha256: bundle.sha256,
                aliases_sha256: aliases.sha256,
                library_manifest_id: DepotManifestId::new(std::num::NonZeroU64::MIN),
            },
        )?;
    }
    let views = generate_views(
        store.stores().root(),
        ViewsOptions {
            should_generate_verify_tables: true,
            types_path: "crate::fixture_types",
        },
    )?;
    write_generated_rust(&output.join("fixture-views.rs"), &views.code)?;
    write_if_changed(&output.join("fixture-tables.bin"), &views.tables)?;
    write_if_changed(
        &output.join("fixture-verify.bin"),
        views.verify.as_deref().ok_or("no fixture verify tables")?,
    )?;
    let game_data = GameData::from_directory(store.stores().root())?;
    let mut sets = Vec::new();
    for module in game_data.type_sets {
        let type_set = TypeSet::from_store(&game_data.store, &module.sha256)?;
        sets.push(TypeSetSource { module, type_set });
    }
    let types = render_type_sets("crate::fixture_types::generated", &sets)?;
    write_generated_rust(
        &output.join("fixture-types.rs"),
        &format!(
            "pub mod generated {{ {} }}\n{}",
            types.shared_source, types.sets_source,
        ),
    )?;
    Ok(())
}

fn contract_types() -> TypeSet {
    TypeSet {
        enums: vec![EnumType {
            name: "CMsgLaneColor".to_owned(),
            integer_type: ScalarType::Uint16,
            values: vec![EnumValue {
                name: "Invalid".to_owned(),
                value: 65535,
            }],
        }],
        wrappers: vec![
            WrapperType {
                name: "GameTick_t".to_owned(),
                value_type: ScalarType::Int32,
            },
            WrapperType {
                name: "GameTime_t".to_owned(),
                value_type: ScalarType::Float32,
            },
        ],
    }
}

fn contract_fields(schema: &StoredSendTables) -> FieldTypes {
    let mut classes = vec![ClassTypes {
        class_name: BASE_CLASS.to_owned(),
        parent_class_names: Vec::new(),
        fields: vec![field_type(BASE_FIELD, "bool")],
    }];
    classes.extend(schema.serializers.iter().map(|serializer| {
        let has_base = serializer
            .fields
            .iter()
            .any(|field| field.name == BASE_FIELD);
        ClassTypes {
            class_name: serializer.name.clone(),
            parent_class_names: has_base
                .then(|| BASE_CLASS.to_owned())
                .into_iter()
                .collect(),
            fields: serializer
                .fields
                .iter()
                .filter(|field| field.name != BASE_FIELD)
                .map(|field| match field.name.as_str() {
                    "m_index" => FieldType {
                        builtin_underlying_type: Some("int32".to_owned()),
                        ..field_type(&field.name, &field.field_type)
                    },
                    _ => field_type(&field.name, &field.field_type),
                })
                .collect(),
        }
    }));
    classes.sort_by(|first, second| first.class_name.cmp(&second.class_name));
    FieldTypes(classes)
}

fn field_type(name: &str, declared: &str) -> FieldType {
    FieldType {
        field_name: name.to_owned(),
        network_name: None,
        type_name: Some(declared.to_owned()),
        raw_type: Some(declared.to_owned()),
        encoded_type: Some(declared.to_owned()),
        nested_class_name: None,
        type_override: None,
        builtin_underlying_type: None,
        fixed_array_length: 0,
        flags: FieldTypeFlags::default(),
    }
}
