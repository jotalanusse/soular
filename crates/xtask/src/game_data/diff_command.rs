use std::collections::BTreeMap;
use std::io::Write;

use soular_definitions::{
    ClassTypes, DataKind, DefinitionsError, GameDataStore, ProtoSetBundle, QuantizedFloatAlias,
    SchemaBundle, StoredSendTables, TypeSet,
};
use soular_ids::{GameVersion, Sha256};

use crate::error::XtaskError;
use crate::files::write_line;

use super::version_entry;

pub(crate) fn diff(
    store: &GameDataStore,
    earlier: GameVersion,
    later: GameVersion,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let before = version_entry(store, earlier)?;
    let after = version_entry(store, later)?;
    write_line(output, &format!("game version {earlier} → {later}"))?;
    let mut lines = Vec::new();
    diff_proto_sets(
        store,
        &before.proto_set_sha256,
        &after.proto_set_sha256,
        &mut lines,
    )?;
    diff_type_sets(
        store,
        &before.type_set_sha256,
        &after.type_set_sha256,
        &mut lines,
    )?;
    diff_schemas(
        store,
        &before.schema_bundle_sha256,
        &after.schema_bundle_sha256,
        &mut lines,
    )?;
    if before.aliases_sha256 == after.aliases_sha256 {
        lines.push("aliases: same".to_owned());
    } else {
        let read = |sha256| -> Result<Vec<QuantizedFloatAlias>, DefinitionsError> {
            store.read_json(DataKind::Aliases, sha256)
        };
        let names = |aliases: &[QuantizedFloatAlias]| -> BTreeMap<String, String> {
            aliases
                .iter()
                .map(|alias| (alias.name.clone(), format!("{alias:?}")))
                .collect()
        };
        lines.push("aliases: changed".to_owned());
        changes(
            "alias",
            &names(&read(&before.aliases_sha256)?),
            &names(&read(&after.aliases_sha256)?),
            &mut lines,
        );
    }
    if before.library_manifest_id == after.library_manifest_id {
        lines.push("depot manifest: same".to_owned());
    } else {
        lines.push(format!(
            "depot manifest: {} → {}",
            before.library_manifest_id, after.library_manifest_id
        ));
    }
    for line in lines {
        write_line(output, &line)?;
    }
    Ok(())
}

fn diff_proto_sets(
    store: &GameDataStore,
    before: &Sha256,
    after: &Sha256,
    lines: &mut Vec<String>,
) -> Result<(), XtaskError> {
    if before == after {
        lines.push("proto set: same".to_owned());
        return Ok(());
    }
    let files = |sha256| -> Result<BTreeMap<String, String>, XtaskError> {
        Ok(ProtoSetBundle::from_store(store, sha256)?
            .files
            .into_iter()
            .map(|(path, reference)| (path, reference.descriptor_sha256.to_string()))
            .collect())
    };
    lines.push("proto set: changed".to_owned());
    changes("file", &files(before)?, &files(after)?, lines);
    Ok(())
}

fn diff_type_sets(
    store: &GameDataStore,
    before: &Sha256,
    after: &Sha256,
    lines: &mut Vec<String>,
) -> Result<(), XtaskError> {
    if before == after {
        lines.push("type set: same".to_owned());
        return Ok(());
    }
    let types = |sha256| -> Result<BTreeMap<String, String>, XtaskError> {
        let type_set = TypeSet::from_store(store, sha256)?;
        let mut types: BTreeMap<String, String> = type_set
            .enums
            .iter()
            .map(|enum_type| (enum_type.name.clone(), format!("{enum_type:?}")))
            .collect();
        types.extend(
            type_set
                .wrappers
                .iter()
                .map(|wrapper| (wrapper.name.clone(), format!("{wrapper:?}"))),
        );
        Ok(types)
    };
    lines.push("type set: changed".to_owned());
    changes("type", &types(before)?, &types(after)?, lines);
    Ok(())
}

fn diff_schemas(
    store: &GameDataStore,
    before: &Sha256,
    after: &Sha256,
    lines: &mut Vec<String>,
) -> Result<(), XtaskError> {
    if before == after {
        lines.push("schema: same".to_owned());
        return Ok(());
    }
    lines.push("schema: changed".to_owned());
    let before = SchemaBundle::from_store(store, before)?;
    let after = SchemaBundle::from_store(store, after)?;
    if before.send_tables_sha256 == after.send_tables_sha256 {
        lines.push("  send tables: same".to_owned());
    } else {
        let serializers = |sha256| -> Result<BTreeMap<String, String>, XtaskError> {
            Ok(StoredSendTables::from_store(store, sha256)?
                .serializers
                .iter()
                .map(|serializer| {
                    (
                        format!("{} version {}", serializer.name, serializer.version),
                        format!("{:?}", serializer.fields),
                    )
                })
                .collect())
        };
        let classes = |sha256| -> Result<BTreeMap<String, String>, XtaskError> {
            Ok(StoredSendTables::from_store(store, sha256)?
                .classes
                .iter()
                .enumerate()
                .map(|(class_id, name)| (name.clone(), format!("class id {class_id}")))
                .collect())
        };
        lines.push("  send tables: changed".to_owned());
        changes(
            "class",
            &classes(&before.send_tables_sha256)?,
            &classes(&after.send_tables_sha256)?,
            lines,
        );
        changes(
            "serializer",
            &serializers(&before.send_tables_sha256)?,
            &serializers(&after.send_tables_sha256)?,
            lines,
        );
    }
    if before.field_types_sha256 == after.field_types_sha256 {
        lines.push("  field types: same".to_owned());
    } else {
        let fields = |sha256| -> Result<BTreeMap<String, String>, XtaskError> {
            let classes: Vec<ClassTypes> = store.read_json(DataKind::FieldTypes, sha256)?;
            let mut fields = BTreeMap::new();
            for class in &classes {
                fields.insert(
                    class.class_name.clone(),
                    format!("bases {:?}", class.parent_class_names),
                );
                for field in &class.fields {
                    fields.insert(
                        format!("{}::{}", class.class_name, field.field_name),
                        format!("{field:?}"),
                    );
                }
            }
            Ok(fields)
        };
        lines.push("  field types: changed".to_owned());
        changes(
            "field type",
            &fields(&before.field_types_sha256)?,
            &fields(&after.field_types_sha256)?,
            lines,
        );
    }
    Ok(())
}

fn changes(
    noun: &str,
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
    lines: &mut Vec<String>,
) {
    for (name, value) in before {
        match after.get(name) {
            None => lines.push(format!("    removed {noun} {name}")),
            Some(later) if later != value => lines.push(format!("    changed {noun} {name}")),
            Some(_) => {}
        }
    }
    for name in after.keys().filter(|name| !before.contains_key(*name)) {
        lines.push(format!("    added {noun} {name}"));
    }
}
