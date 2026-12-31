use std::collections::BTreeSet;

use serde::Deserialize;
use soular_corpus::{Corpus, DemoSelection};
use soular_demo::entities::EntityOptions;

use crate::support::{CorpusDemo, TestResult, entity_reader, try_in_parallel};

const FIELDS_CHANGED_WITHOUT_UPDATES_FILE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../entities/data/fields-changed-without-updates.toml"
));

#[derive(Debug, Deserialize)]
struct FieldsChangedWithoutUpdatesFile {
    field: Vec<NamedField>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct NamedField {
    class_name: String,
    field_name: String,
}

fn resolved_fields(demo: &CorpusDemo, fields: &[NamedField]) -> TestResult<BTreeSet<NamedField>> {
    let mut reader = entity_reader(&demo.path, EntityOptions::default())?;
    while reader.entities().is_none() {
        if reader.next_header()?.is_none() {
            return Err(format!("{}: no entities", demo.file_name()).into());
        }
    }
    let schema = reader.entities().ok_or("no entities")?.schema();
    Ok(fields
        .iter()
        .filter(|field| {
            schema
                .field_key(&field.class_name, &field.field_name)
                .is_ok()
        })
        .cloned()
        .collect())
}

#[test]
fn the_complete_corpus_contains_every_field_changed_without_updates() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let demos = corpus.present_demos(DemoSelection::All)?;
    if demos.len() != corpus.manifest().demos.len() {
        return Ok(());
    }
    let fields =
        toml::from_str::<FieldsChangedWithoutUpdatesFile>(FIELDS_CHANGED_WITHOUT_UPDATES_FILE)?
            .field;
    let resolved: BTreeSet<NamedField> =
        try_in_parallel(&demos, |demo| resolved_fields(demo, &fields))?
            .into_iter()
            .flatten()
            .collect();
    let unresolved: Vec<&NamedField> = fields
        .iter()
        .filter(|field| !resolved.contains(*field))
        .collect();
    assert!(
        unresolved.is_empty(),
        "fields-changed-without-updates.toml names fields no corpus demo has: {unresolved:?}"
    );
    Ok(())
}
