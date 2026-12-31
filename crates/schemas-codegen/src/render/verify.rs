use soular_definitions::{Emitter, ScalarType};
use soular_entities::StoragePosition;

use super::names::decimal;
use crate::catalog::Catalog;
use crate::collect::{ModuleLayout, narrow};
use crate::model::{ClassLayout, Element, Location, Value};
use crate::{GeneratedNumber, SchemasCodegenError};

const NO_ROW: u32 = u32::MAX;
const FIELD_LEAF: u32 = 0;
const FIELD_STRUCT: u32 = 1;
const FIELD_FIXED_ARRAY: u32 = 2;
const FIELD_VECTOR: u32 = 3;
const FIELD_STRUCT_VECTOR: u32 = 4;
const READ_BOOL: u32 = 0;
const READ_INTEGER: u32 = 1;
const READ_FLOAT: u32 = 2;
const READ_FLOATS: u32 = 3;
const READ_BYTES: u32 = 4;

const FORMAT: [(&str, u32, &str); 11] = [
    ("NO_ROW", NO_ROW, "The row of a class with no serializer."),
    ("FIELD_LEAF", FIELD_LEAF, "A value; its read follows."),
    (
        "FIELD_STRUCT",
        FIELD_STRUCT,
        "A nested struct; its nested view index follows.",
    ),
    (
        "FIELD_FIXED_ARRAY",
        FIELD_FIXED_ARRAY,
        "A fixed array; its element count, stride and element leaf follow.",
    ),
    (
        "FIELD_VECTOR",
        FIELD_VECTOR,
        "A vector of values; its stride and element leaf follow.",
    ),
    (
        "FIELD_STRUCT_VECTOR",
        FIELD_STRUCT_VECTOR,
        "A vector of structs; its stride and nested view index follow.",
    ),
    ("READ_BOOL", READ_BOOL, "A boolean."),
    (
        "READ_INTEGER",
        READ_INTEGER,
        "An integer; its width in bits, whether it is signed and whether it wraps (0 or 1) follow.",
    ),
    ("READ_FLOAT", READ_FLOAT, "A float."),
    (
        "READ_FLOATS",
        READ_FLOATS,
        "Several floats; their count follows.",
    ),
    ("READ_BYTES", READ_BYTES, "A string or bytes."),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrapping {
    Allowed,
    Forbidden,
}

#[derive(Debug, Default)]
struct Words(Vec<u8>);

impl Words {
    fn word(&mut self, word: u32) {
        self.0.extend_from_slice(&word.to_le_bytes());
    }

    fn count(&mut self, value: usize) -> Result<(), SchemasCodegenError> {
        self.word(narrow(value, GeneratedNumber::VerifyCount)?);
        Ok(())
    }

    fn location(&mut self, location: &Location) {
        self.position(location.position);
        self.word(location.presence_word_index);
    }

    fn position(&mut self, position: StoragePosition) {
        self.word(position.word_index);
        self.word(position.blob_index);
        self.word(position.vector_index);
    }

    fn field(&mut self, field_name: &str, value: &Value) -> Result<(), SchemasCodegenError> {
        match value {
            Value::Struct { nested_id, .. } => {
                self.word(FIELD_STRUCT);
                self.count(nested_id.0)?;
            }
            Value::Array {
                element,
                element_count,
                stride,
            } => {
                self.word(FIELD_FIXED_ARRAY);
                self.word(*element_count);
                self.position(*stride);
                self.leaf(field_name, element)?;
            }
            Value::Vector { element, stride } => {
                self.word(FIELD_VECTOR);
                self.position(*stride);
                self.leaf(field_name, element)?;
            }
            Value::StructVector { nested_id, stride } => {
                self.word(FIELD_STRUCT_VECTOR);
                self.position(*stride);
                self.count(nested_id.0)?;
            }
            Value::Bool
            | Value::Integer(_)
            | Value::Float
            | Value::Math(_)
            | Value::Enum { .. }
            | Value::IntegerWrapper { .. }
            | Value::FloatWrapper { .. }
            | Value::Number { .. }
            | Value::Handle { .. }
            | Value::StrongHandle { .. }
            | Value::StringToken
            | Value::Color
            | Value::String
            | Value::Bytes => {
                self.word(FIELD_LEAF);
                self.read(field_name, value)?;
            }
        }
        Ok(())
    }

    fn leaf(&mut self, field_name: &str, element: &Element) -> Result<(), SchemasCodegenError> {
        self.location(&element.location);
        self.read(field_name, &element.value)
    }

    fn read(&mut self, field_name: &str, value: &Value) -> Result<(), SchemasCodegenError> {
        let integer = |words: &mut Self, scalar: ScalarType, wrapping: Wrapping| {
            words.word(READ_INTEGER);
            words.word(scalar.width_bits());
            words.word(u32::from(scalar.is_signed_integer()));
            words.word(u32::from(wrapping == Wrapping::Allowed));
        };
        match value {
            Value::Bool => self.word(READ_BOOL),
            Value::Integer(scalar)
            | Value::IntegerWrapper { scalar, .. }
            | Value::Number { scalar, .. } => integer(self, *scalar, Wrapping::Forbidden),
            Value::Enum { scalar, .. } => integer(self, *scalar, Wrapping::Allowed),
            Value::Handle { .. } | Value::StringToken | Value::Color => {
                integer(self, ScalarType::Uint32, Wrapping::Forbidden);
            }
            Value::StrongHandle { .. } => integer(self, ScalarType::Uint64, Wrapping::Forbidden),
            Value::Float | Value::FloatWrapper { .. } => self.word(READ_FLOAT),
            Value::Math(math) => {
                self.word(READ_FLOATS);
                self.word(math.float_count());
            }
            Value::String | Value::Bytes => self.word(READ_BYTES),
            Value::Struct { .. }
            | Value::Array { .. }
            | Value::Vector { .. }
            | Value::StructVector { .. } => {
                return Err(SchemasCodegenError::UnsupportedElement {
                    field_name: field_name.to_owned(),
                });
            }
        }
        Ok(())
    }
}

pub(crate) fn render_verify_format(code: &mut Emitter) {
    code.line(
        "/// The tags of `verify.bin`, which the `verify` feature reads.
#[cfg(feature = \"verify\")]
pub(crate) mod verify_format {",
    );
    for (name, value, doc) in FORMAT {
        let value = decimal(value);
        code.line(format_args!(
            "    /// {doc}
    pub(crate) const {name}: u32 = {value};"
        ));
    }
    code.line("}");
}

pub(crate) fn verify_data(
    catalog: &Catalog,
    modules: &[(&ModuleLayout, &[u32])],
) -> Result<Vec<u8>, SchemasCodegenError> {
    let mut words = Words::default();
    words.count(catalog.nested.len())?;
    for (_, nested, _) in catalog.nested.iter() {
        words.count(nested.fields.len())?;
        for field in &nested.fields {
            words.location(&field.location);
            words.field(&field.name.name, &field.value)?;
        }
    }
    words.count(modules.len())?;
    for (module, rows) in modules {
        let mut classes: Vec<Option<(u32, &ClassLayout)>> = vec![None; module.class_count];
        for (class, row) in module.classes.iter().zip(*rows) {
            classes[class.class_id as usize] = Some((*row, class));
        }
        words.count(classes.len())?;
        for class in classes {
            let Some((row, class)) = class else {
                words.word(NO_ROW);
                words.word(0);
                continue;
            };
            words.word(row);
            words.count(class.fields.len())?;
            for field in &class.fields {
                words.word(field.column);
                words.field(&field.name, &field.value)?;
            }
        }
    }
    Ok(words.0)
}
