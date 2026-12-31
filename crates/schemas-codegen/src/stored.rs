use std::collections::{BTreeMap, BTreeSet};

use soular_definitions::{
    ClassTypes, DataKind, FieldTypes, GameData, QuantizedFloatAlias, SchemaBundle,
    StoredSendTables, TypeSet,
};
use soular_ids::Sha256;

use crate::SchemasCodegenError;

pub(crate) struct StoredViewsData {
    pub(crate) type_sets: BTreeMap<Sha256, TypeSet>,
    pub(crate) schemas: BTreeMap<Sha256, StoredSchema>,
    pub(crate) aliases: BTreeMap<Sha256, Vec<QuantizedFloatAlias>>,
}

impl StoredViewsData {
    pub(crate) fn read(game_data: &GameData) -> Result<Self, SchemasCodegenError> {
        let store = &game_data.store;
        let type_sets = crate::map_in_parallel(&game_data.type_sets, |module| {
            Ok((module.sha256, TypeSet::from_store(store, &module.sha256)?))
        })
        .into_iter()
        .collect::<Result<_, SchemasCodegenError>>()?;
        let schemas = crate::map_in_parallel(&game_data.schemas, |module| {
            let bundle = SchemaBundle::from_store(store, &module.sha256)?;
            let send_tables = StoredSendTables::from_store(store, &bundle.send_tables_sha256)?;
            let referenced_type_names = referenced_type_names(&send_tables);
            let schema = StoredSchema {
                send_tables,
                field_types: FieldTypes::from_store(store, &bundle.field_types_sha256)?.0,
                referenced_type_names,
            };
            Ok((module.sha256, schema))
        })
        .into_iter()
        .collect::<Result<_, SchemasCodegenError>>()?;
        let mut aliases = BTreeMap::new();
        for entry in game_data.versions.entries().values() {
            if let std::collections::btree_map::Entry::Vacant(vacant) =
                aliases.entry(entry.aliases_sha256)
            {
                vacant.insert(store.read_json(DataKind::Aliases, &entry.aliases_sha256)?);
            }
        }
        Ok(Self {
            type_sets,
            schemas,
            aliases,
        })
    }
}

pub(crate) struct StoredSchema {
    pub(crate) send_tables: StoredSendTables,
    pub(crate) field_types: Vec<ClassTypes>,
    pub(crate) referenced_type_names: BTreeSet<String>,
}

fn referenced_type_names(stored: &StoredSendTables) -> BTreeSet<String> {
    stored
        .serializers
        .iter()
        .flat_map(|serializer| &serializer.fields)
        .flat_map(|field| {
            field
                .field_type
                .split(|character: char| {
                    !(character.is_ascii_alphanumeric() || character == '_' || character == ':')
                })
                .map(|name| name.trim_matches(':'))
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}
