use std::collections::BTreeMap;

use prost_types::field_descriptor_proto::Label;
use soular_protos::{
    FieldLayout, FieldObservation, FieldObserver, MapValues, MessageFields, ValueRef,
};

use super::reference::{Atom, Counts, Slot, State, map_default};
use super::{Check, Field, Schema};

#[derive(Debug)]
enum Step {
    Field(u32),
    Index(usize),
}

struct CompareFields<'reference, 'bytes> {
    schema: &'reference Schema,
    node: usize,
    expected: &'reference State<'bytes>,
    counts: &'reference mut Counts,
    path: &'reference mut Vec<Step>,
    previous: u32,
    visited: usize,
    error: Option<String>,
}
impl FieldObserver for CompareFields<'_, '_> {
    fn observe(&mut self, layout: &'static FieldLayout, actual: FieldObservation<'_>) {
        if self.error.is_some() {
            return;
        }
        self.path.push(Step::Field(layout.number));
        self.error = (|| {
            if layout.number <= self.previous {
                return Err(failure("unordered or duplicate observation", self.path));
            }
            self.previous = layout.number;
            self.visited += 1;
            let field = self.schema.nodes[self.node]
                .fields
                .get(&layout.number)
                .ok_or_else(|| failure("unexpected observed field", self.path))?;
            if layout.name != field.descriptor.name() {
                return Err(failure("field identity mismatch", self.path));
            }
            let expected = self.expected.fields.get(&layout.number);
            compare_field(self.schema, field, expected, actual, self.counts, self.path)?;
            if let Some(fields) = &mut self.counts.fields {
                fields
                    .entry((self.node, layout.number))
                    .or_default()
                    .checked(expected, field, self.schema);
            }
            Ok(())
        })()
        .err();
        self.path.pop();
    }
}

pub(super) fn compare(
    schema: &Schema,
    node: usize,
    expected: &State<'_>,
    actual: &dyn MessageFields,
    counts: &mut Counts,
) -> Check<()> {
    compare_message(schema, node, expected, actual, counts, &mut Vec::new())
        .map_err(|problem| format!("{}: {problem}", schema.nodes[node].name))
}

fn compare_message(
    schema: &Schema,
    node: usize,
    expected: &State<'_>,
    actual: &dyn MessageFields,
    counts: &mut Counts,
    path: &mut Vec<Step>,
) -> Check<()> {
    if actual.layout().name != schema.nodes[node].name {
        return Err(failure("message identity mismatch", path));
    }
    let mut observer = CompareFields {
        schema,
        node,
        expected,
        counts,
        path,
        previous: 0,
        visited: 0,
        error: None,
    };
    actual.observe_fields(&mut observer);
    if let Some(error) = observer.error {
        return Err(error);
    }
    if observer.visited != schema.nodes[node].fields.len() {
        return Err(failure("missing field observation", path));
    }
    Ok(())
}

fn failure(reason: &str, path: &[Step]) -> String {
    let mut result = reason.to_owned();
    for step in path {
        match step {
            Step::Field(number) => {
                result.push('.');
                result.push_str(&number.to_string());
            }
            Step::Index(index) => {
                result.push('[');
                result.push_str(&index.to_string());
                result.push(']');
            }
        }
    }
    result
}

fn compare_field(
    schema: &Schema,
    field: &Field,
    expected: Option<&Slot<'_>>,
    actual: FieldObservation<'_>,
    counts: &mut Counts,
    path: &mut Vec<Step>,
) -> Check<()> {
    if field.label() == Label::Repeated {
        let expected = match expected {
            Some(Slot::Repeated(values)) => values.as_slice(),
            None => &[],
            _ => return Err(failure("reference repeated state", path)),
        };
        if let Some(child) = field
            .child
            .filter(|child| schema.nodes[*child].is_map_entry)
        {
            let FieldObservation::Map(actual) = actual else {
                return Err(failure("map observation kind", path));
            };
            return compare_map(schema, child, expected, actual, counts, path);
        }
        let FieldObservation::Repeated(actual) = actual else {
            return Err(failure("repeated observation kind", path));
        };
        if actual.len() != expected.len() {
            return Err(failure("repeated length mismatch", path));
        }
        for (index, expected) in expected.iter().enumerate() {
            let actual = actual
                .value(index)
                .ok_or_else(|| failure("missing repeated value", path))?;
            path.push(Step::Index(index));
            let result = compare_slot(schema, field, expected, actual, counts, path);
            path.pop();
            result?;
        }
        return Ok(());
    }
    match (expected, actual) {
        (None, FieldObservation::Absent) if field.label() != Label::Required => Ok(()),
        (Some(expected), FieldObservation::Present(actual)) => {
            compare_slot(schema, field, expected, actual, counts, path)
        }
        _ => Err(failure("presence mismatch", path)),
    }
}

fn compare_slot(
    schema: &Schema,
    field: &Field,
    expected: &Slot<'_>,
    actual: ValueRef<'_>,
    counts: &mut Counts,
    path: &mut Vec<Step>,
) -> Check<()> {
    match (expected, actual) {
        (Slot::Scalar(expected), actual) => compare_atom(expected, actual, counts, path),
        (Slot::Message(expected), ValueRef::Message(actual)) => compare_message(
            schema,
            field.child.ok_or("missing reference child")?,
            expected,
            actual,
            counts,
            path,
        ),
        _ => Err(failure("value kind mismatch", path)),
    }
}

fn compare_atom(
    expected: &Atom<'_>,
    actual: ValueRef<'_>,
    counts: &mut Counts,
    path: &[Step],
) -> Check<()> {
    if Some(expected) != atom(actual).as_ref() {
        return Err(failure("scalar value or kind mismatch", path));
    }
    counts.compared_leaves += 1;
    Ok(())
}

fn atom(value: ValueRef<'_>) -> Option<Atom<'_>> {
    Some(match value {
        ValueRef::Bool(value) => Atom::Bool(value),
        ValueRef::Int32(value) => Atom::Int32(value),
        ValueRef::Int64(value) => Atom::Int64(value),
        ValueRef::Uint32(value) => Atom::Uint32(value),
        ValueRef::Uint64(value) => Atom::Uint64(value),
        ValueRef::Float32Bits(value) => Atom::Float32(value),
        ValueRef::Float64Bits(value) => Atom::Float64(value),
        ValueRef::String(value) => Atom::String(value),
        ValueRef::Bytes(value) => Atom::Bytes(value),
        ValueRef::Message(_) => return None,
    })
}

fn compare_map(
    schema: &Schema,
    entry: usize,
    expected: &[Slot<'_>],
    actual: &dyn MapValues,
    counts: &mut Counts,
    path: &mut Vec<Step>,
) -> Check<()> {
    let entry_node = &schema.nodes[entry];
    let key_field = entry_node
        .fields
        .get(&1)
        .ok_or("missing map key declaration")?;
    let value_field = entry_node
        .fields
        .get(&2)
        .ok_or("missing map value declaration")?;
    let mut entries = BTreeMap::new();
    for expected in expected {
        let Slot::Message(expected) = expected else {
            return Err(failure("reference map entry state", path));
        };
        let key = match expected.fields.get(&1) {
            Some(Slot::Scalar(key)) => key.clone(),
            None => map_default(key_field)?,
            _ => return Err(failure("reference map key state", path)),
        };
        entries.insert(key, expected);
    }
    if entries.len() != actual.len() {
        return Err(failure("map length mismatch", path));
    }
    let entries: Vec<_> = entries.into_iter().collect();
    let mut seen = vec![false; entries.len()];
    let mut error = None;
    actual.observe_entries(&mut |key, value| {
        if error.is_some() {
            return;
        }
        let Some(key) = atom(key) else {
            error = Some(failure("map key kind mismatch", path));
            return;
        };
        let Ok(index) = entries.binary_search_by(|(expected, _)| expected.cmp(&key)) else {
            error = Some(failure("map key mismatch", path));
            return;
        };
        if std::mem::replace(&mut seen[index], true) {
            error = Some(failure("duplicate map key observation", path));
            return;
        }
        let expected = entries[index].1;
        counts.compared_leaves += 1;
        let result = if let Some(expected) = expected.fields.get(&2) {
            compare_slot(schema, value_field, expected, value, counts, path)
        } else if let Some(child) = value_field.child {
            match value {
                ValueRef::Message(value) => {
                    compare_message(schema, child, &State::default(), value, counts, path)
                }
                ValueRef::Bool(_)
                | ValueRef::Int32(_)
                | ValueRef::Int64(_)
                | ValueRef::Uint32(_)
                | ValueRef::Uint64(_)
                | ValueRef::Float32Bits(_)
                | ValueRef::Float64Bits(_)
                | ValueRef::String(_)
                | ValueRef::Bytes(_) => Err(failure("map value kind mismatch", path)),
            }
        } else {
            map_default(value_field)
                .and_then(|expected| compare_atom(&expected, value, counts, path))
        };
        error = result.err();
    });
    if let Some(error) = error {
        return Err(error);
    }
    if seen.iter().any(|seen| !seen) {
        return Err(failure("unobserved map key", path));
    }
    Ok(())
}
