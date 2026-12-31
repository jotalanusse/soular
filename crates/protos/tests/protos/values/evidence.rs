use prost_types::field_descriptor_proto::{Label, Type};
use serde::Serialize;

use super::reference::{Atom, Slot};

#[derive(Default, Clone, Serialize)]
pub(super) struct FieldEvidence {
    pub wire_occurrences: u64,
    pub present_value_checks: u64,
    pub absent_optional_checks: u64,
    pub empty_container_checks: u64,
    pub nonzero_scalar_words: u64,
    pub nonempty_payloads: u64,
    pub has_scalar_word_variation: bool,
    pub has_repeated_length_variation: bool,
    pub has_payload_size_variation: bool,
    #[serde(skip)]
    first_scalar: Option<u64>,
    #[serde(skip)]
    first_repeated_length: Option<usize>,
    #[serde(skip)]
    first_payload_size_bytes: Option<usize>,
}

impl FieldEvidence {
    pub(super) fn checked(
        &mut self,
        slot: Option<&Slot<'_>>,
        field: &super::Field,
        schema: &super::Schema,
    ) {
        if field.label() == Label::Repeated {
            let values = match slot {
                Some(Slot::Repeated(values)) => values.as_slice(),
                _ => &[],
            };
            if !field
                .child
                .is_some_and(|child| schema.nodes[child].is_map_entry)
            {
                variation(
                    &mut self.first_repeated_length,
                    &mut self.has_repeated_length_variation,
                    values.len(),
                );
            }
            if values.is_empty() {
                self.empty_container_checks += 1;
            } else {
                self.present_value_checks += 1;
                for value in values {
                    self.value(value);
                }
            }
        } else if let Some(slot) = slot {
            self.present_value_checks += 1;
            self.value(slot);
        } else {
            self.absent_optional_checks += 1;
        }
    }

    pub(super) fn merge(&mut self, other: &Self) {
        self.wire_occurrences += other.wire_occurrences;
        self.present_value_checks += other.present_value_checks;
        self.absent_optional_checks += other.absent_optional_checks;
        self.empty_container_checks += other.empty_container_checks;
        self.nonzero_scalar_words += other.nonzero_scalar_words;
        self.nonempty_payloads += other.nonempty_payloads;
        self.has_scalar_word_variation |= other.has_scalar_word_variation;
        self.has_repeated_length_variation |= other.has_repeated_length_variation;
        self.has_payload_size_variation |= other.has_payload_size_variation;
        if let Some(value) = other.first_scalar {
            variation(
                &mut self.first_scalar,
                &mut self.has_scalar_word_variation,
                value,
            );
        }
        if let Some(value) = other.first_repeated_length {
            variation(
                &mut self.first_repeated_length,
                &mut self.has_repeated_length_variation,
                value,
            );
        }
        if let Some(value) = other.first_payload_size_bytes {
            variation(
                &mut self.first_payload_size_bytes,
                &mut self.has_payload_size_variation,
                value,
            );
        }
    }

    fn value(&mut self, slot: &Slot<'_>) {
        let Slot::Scalar(atom) = slot else {
            return;
        };
        let word = match atom {
            Atom::Bool(value) => u64::from(*value),
            Atom::Int32(value) => u64::from(value.cast_unsigned()),
            Atom::Int64(value) => value.cast_unsigned(),
            Atom::Uint32(value) | Atom::Float32(value) => u64::from(*value),
            Atom::Uint64(value) | Atom::Float64(value) => *value,
            Atom::Bytes(bytes) => {
                self.payload(bytes.len());
                return;
            }
            Atom::String(text) => {
                self.payload(text.len());
                return;
            }
        };
        self.nonzero_scalar_words += u64::from(word != 0);
        variation(
            &mut self.first_scalar,
            &mut self.has_scalar_word_variation,
            word,
        );
    }

    fn payload(&mut self, size_bytes: usize) {
        self.nonempty_payloads += u64::from(size_bytes != 0);
        variation(
            &mut self.first_payload_size_bytes,
            &mut self.has_payload_size_variation,
            size_bytes,
        );
    }
}

fn variation<T: Copy + Eq>(first: &mut Option<T>, varied: &mut bool, value: T) {
    if let Some(first) = first {
        *varied |= *first != value;
    } else {
        *first = Some(value);
    }
}

#[test]
fn variation_uses_distinct_units_and_never_serializes_values() -> soular_test_support::TestResult {
    let mut evidence = FieldEvidence::default();
    evidence.value(&Slot::Scalar(Atom::Float32(0)));
    evidence.value(&Slot::Scalar(Atom::Float32(0)));
    assert!(!evidence.has_scalar_word_variation);
    let mut next = FieldEvidence::default();
    next.value(&Slot::Scalar(Atom::Float32(0x8000_0000)));
    next.value(&Slot::Scalar(Atom::Bytes(&[17, 29])));
    evidence.merge(&next);
    assert!(evidence.has_scalar_word_variation);
    assert!(!evidence.has_payload_size_variation);
    assert_eq!(evidence.nonzero_scalar_words, 1);
    let encoded = serde_json::to_value(&evidence)?;
    assert!(encoded.get("first_scalar").is_none());
    assert!(encoded.get("first_payload_size_bytes").is_none());
    assert_eq!(encoded["has_payload_size_variation"], false);
    Ok(())
}

#[test]
fn absent_fields_and_duplicate_map_entries_do_not_invent_value_variation() {
    let field = super::Field {
        descriptor: prost_types::FieldDescriptorProto {
            label: Some(Label::Repeated.into()),
            r#type: Some(Type::Message.into()),
            ..Default::default()
        },
        child: Some(0),
        enum_values: Vec::new(),
    };
    let schema = super::Schema {
        nodes: vec![super::Node {
            name: "Entry".to_owned(),
            fields: std::collections::BTreeMap::new(),
            is_map_entry: true,
        }],
        names: std::collections::BTreeMap::new(),
    };
    let mut evidence = FieldEvidence::default();
    for entry_count in [1, 2] {
        let entries = Slot::Repeated(
            (0..entry_count)
                .map(|_| Slot::Message(Box::default()))
                .collect(),
        );
        evidence.checked(Some(&entries), &field, &schema);
    }
    assert!(!evidence.has_repeated_length_variation);
    assert_eq!(evidence.present_value_checks, 2);
    let optional = super::Field {
        descriptor: prost_types::FieldDescriptorProto {
            label: Some(Label::Optional.into()),
            r#type: Some(Type::Int32.into()),
            ..Default::default()
        },
        child: None,
        enum_values: Vec::new(),
    };
    let mut absent = FieldEvidence::default();
    absent.checked(None, &optional, &schema);
    absent.checked(None, &optional, &schema);
    assert_eq!(absent.absent_optional_checks, 2);
    assert_eq!(absent.present_value_checks, 0);
    assert!(!absent.has_scalar_word_variation);
}
