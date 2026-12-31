use soular_codegen::rust_identifier;
use soular_definitions::ScalarType;
use soular_entities::StoragePosition;

use crate::catalog::Catalog;
use crate::model::{Location, Value};

pub(crate) enum Place<'place> {
    Row,
    Literal(&'place Location),
}

impl Place<'_> {
    fn word_index(&self) -> String {
        match self {
            Self::Row => "location.position.word_index".to_owned(),
            Self::Literal(location) => location.position.word_index.to_string(),
        }
    }

    fn blob_index(&self) -> String {
        match self {
            Self::Row => "location.position.blob_index".to_owned(),
            Self::Literal(location) => location.position.blob_index.to_string(),
        }
    }

    fn vector_index(&self) -> String {
        match self {
            Self::Row => "location.position.vector_index".to_owned(),
            Self::Literal(location) => location.position.vector_index.to_string(),
        }
    }

    fn position(&self) -> String {
        match self {
            Self::Row => "location.position".to_owned(),
            Self::Literal(location) => position_literal(location.position),
        }
    }

    fn presence_word_index(&self) -> String {
        match self {
            Self::Row => "location.presence_word_index".to_owned(),
            Self::Literal(location) => location.presence_word_index.to_string(),
        }
    }
}

pub(crate) struct Reads<'catalog> {
    pub(crate) catalog: &'catalog Catalog,
    pub(crate) schema: &'catalog str,
}

impl Reads<'_> {
    pub(crate) fn rust_type(&self, value: &Value) -> String {
        let schema = self.schema;
        match value {
            Value::Bool => "bool".to_owned(),
            Value::Integer(scalar) => scalar.rust_name().to_owned(),
            Value::Float => "f32".to_owned(),
            Value::Math(math) => format!("crate::{}", math.name()),
            Value::Enum { type_id, .. }
            | Value::IntegerWrapper { type_id, .. }
            | Value::FloatWrapper { type_id, .. } => self.catalog.type_path(*type_id).to_owned(),
            Value::Number { number_id, .. } => {
                format!("numbers::{}", self.catalog.numbers.get(number_id.0).1)
            }
            Value::Handle { family } => {
                format!("crate::CHandle<{schema}, family::{family}>")
            }
            Value::StrongHandle { kind } => {
                format!("crate::CStrongHandle<kinds::{}>", rust_identifier(kind))
            }
            Value::StringToken => "soular_ids::StringToken".to_owned(),
            Value::Color => "crate::Color".to_owned(),
            Value::String => "crate::ValveString<'e>".to_owned(),
            Value::Bytes => "&'e [u8]".to_owned(),
            Value::Struct {
                nested_id,
                is_pointer,
            } => {
                let view = self.nested_type(nested_id.0);
                if *is_pointer {
                    format!("Option<{view}>")
                } else {
                    view
                }
            }
            Value::Array { element, .. } => {
                format!("crate::Array<'e, {}>", self.rust_type(&element.value))
            }
            Value::Vector { element, .. } => {
                format!("crate::Elements<'e, {}>", self.rust_type(&element.value))
            }
            Value::StructVector { nested_id, .. } => {
                format!("crate::Elements<'e, {}>", self.nested_type(nested_id.0))
            }
        }
    }

    fn nested_type(&self, nested_id: usize) -> String {
        format!(
            "{}<'e, {}>",
            self.catalog.nested.get(nested_id).1,
            self.schema
        )
    }

    pub(crate) fn expression(&self, value: &Value, cursor: &str, place: &Place<'_>) -> String {
        let word = || format!("{cursor}.word({})", place.word_index());
        match value {
            Value::Bool => format!("{} != 0", word()),
            Value::Integer(scalar) => {
                format!("crate::from_word::<{}>({})", scalar.rust_name(), word())
            }
            Value::Float => format!("{cursor}.float({})", place.word_index()),
            Value::Math(math) => format!(
                "crate::{}::from_floats({cursor}.floats::<{}>({}))",
                math.name(),
                math.float_count(),
                place.word_index()
            ),
            Value::Enum { type_id, scalar } | Value::IntegerWrapper { type_id, scalar } => format!(
                "{}(crate::from_word::<{}>({}))",
                self.catalog.type_path(*type_id),
                scalar.rust_name(),
                word()
            ),
            Value::FloatWrapper { type_id, scalar } => {
                let float = format!("{cursor}.float({})", place.word_index());
                let float = if *scalar == ScalarType::Float32 {
                    float
                } else {
                    format!("{}::from({float})", scalar.rust_name())
                };
                format!("{}({float})", self.catalog.type_path(*type_id))
            }
            Value::Number { number_id, scalar } => format!(
                "numbers::{}(crate::from_word::<{}>({}))",
                self.catalog.numbers.get(number_id.0).1,
                scalar.rust_name(),
                word()
            ),
            Value::Handle { .. } => format!(
                "crate::CHandle::new(soular_ids::EntityHandle(crate::from_word::<u32>({})))",
                word()
            ),
            Value::StrongHandle { .. } => format!("crate::CStrongHandle::new({})", word()),
            Value::StringToken => format!(
                "soular_ids::StringToken(crate::from_word::<u32>({}))",
                word()
            ),
            Value::Color => format!("crate::Color(crate::from_word::<u32>({}))", word()),
            Value::String => format!("crate::ValveString({cursor}.blob({}))", place.blob_index()),
            Value::Bytes => format!("{cursor}.blob({})", place.blob_index()),
            Value::Struct {
                nested_id,
                is_pointer,
            } => {
                let view = self.catalog.nested.get(nested_id.0).1;
                let construct = format!("{view}::at({cursor}.at({}))", place.position());
                if *is_pointer {
                    format!(
                        "({cursor}.word({}) != 0).then(|| {construct})",
                        place.presence_word_index()
                    )
                } else {
                    construct
                }
            }
            Value::Array {
                element,
                element_count,
                stride,
            } => format!(
                "crate::Array::new({cursor}, {}, {}, {element_count}, |cursor| {})",
                place.position(),
                position_literal(*stride),
                self.expression(&element.value, "cursor", &Place::Literal(&element.location))
            ),
            Value::Vector { element, stride } => format!(
                "crate::Elements::new({cursor}, {}, {}, |cursor| {})",
                place.vector_index(),
                position_literal(*stride),
                self.expression(&element.value, "cursor", &Place::Literal(&element.location))
            ),
            Value::StructVector { nested_id, stride } => format!(
                "crate::Elements::new({cursor}, {}, {}, {}::at)",
                place.vector_index(),
                position_literal(*stride),
                self.catalog.nested.get(nested_id.0).1
            ),
        }
    }
}

pub(crate) fn position_literal(position: StoragePosition) -> String {
    format!(
        "soular_entities::StoragePosition::new({}, {}, {})",
        position.word_index, position.blob_index, position.vector_index
    )
}
