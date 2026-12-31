#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use prost::Message;
use prost_types::FieldDescriptorProto;
use prost_types::field_descriptor_proto::Label;
use serde::{Deserialize, Serialize};

use soular_protobuf::{WireFields, WireLimitKind, WireProblem, WireValue};

use crate::ExtractedProtoFile;

const MAX_DESCRIPTOR_DEPTH: usize = 64;
const NAME_FIELD: u32 = 1;
const FILE_PACKAGE_FIELD: u32 = 2;
const FILE_MESSAGE_TYPE_FIELD: u32 = 4;
const FILE_ENUM_TYPE_FIELD: u32 = 5;
const FILE_SERVICE_FIELD: u32 = 6;
const FILE_EXTENSION_FIELD: u32 = 7;
const FILE_OPTIONS_FIELD: u32 = 8;
const MESSAGE_FIELD_FIELD: u32 = 2;
const MESSAGE_NESTED_TYPE_FIELD: u32 = 3;
const MESSAGE_ENUM_TYPE_FIELD: u32 = 4;
const MESSAGE_EXTENSION_FIELD: u32 = 6;
const MESSAGE_OPTIONS_FIELD: u32 = 7;
const MESSAGE_ONEOF_DECL_FIELD: u32 = 8;
const FIELD_OPTIONS_FIELD: u32 = 8;
const ENUM_VALUE_FIELD: u32 = 2;
const ENUM_OPTIONS_FIELD: u32 = 3;
const ENUM_VALUE_OPTIONS_FIELD: u32 = 3;
const SERVICE_METHOD_FIELD: u32 = 2;
const SERVICE_OPTIONS_FIELD: u32 = 3;
const METHOD_OPTIONS_FIELD: u32 = 4;
const ONEOF_OPTIONS_FIELD: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DescriptorOptions {
    pub containers: Vec<DescriptorOptionContainer>,
    pub extensions: Vec<ProtoExtension>,
}

impl DescriptorOptions {
    pub fn from_files(files: &[ExtractedProtoFile]) -> Result<Self, DescriptorOptionsError> {
        let mut options = Self::default();
        for file in files {
            walk_node(
                &mut options,
                Node::File,
                &file.name,
                "",
                &file.descriptor,
                0,
            )?;
        }
        let mut extensions = BTreeMap::new();
        for extension in &options.extensions {
            let key = (extension.extendee.as_str(), extension.number);
            if let Some(previous) = extensions.insert(key, extension)
                && previous != extension
            {
                return Err(DescriptorOptionsError {
                    file_name: extension.file_name.clone(),
                    declaration_name: extension.name.clone(),
                    problem: DescriptorOptionsProblem::DuplicateExtension {
                        extendee: extension.extendee.clone(),
                        number: extension.number,
                    },
                });
            }
        }
        Ok(options)
    }

    pub fn extension(&self, extendee: &str, number: u32) -> Option<&ProtoExtension> {
        self.extensions
            .iter()
            .find(|extension| extension.extendee == extendee && extension.number == number)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DescriptorOptionContainer {
    pub file_name: String,
    pub declaration_name: String,
    pub scope: DescriptorOptionScope,
    /// The original options body, including unknown fields and their encoding.
    pub raw: Vec<u8>,
    /// An unsupported wire form remains in `raw` when indexing fails.
    pub options: Result<Vec<DescriptorOption>, DescriptorOptionsProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DescriptorOption {
    pub number: u32,
    pub value: DescriptorOptionValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DescriptorOptionValue {
    Varint(u64),
    Fixed64(u64),
    LengthDelimited(Vec<u8>),
    Fixed32(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DescriptorOptionScope {
    File,
    Message,
    Field,
    ExtensionField,
    Enum,
    EnumValue,
    Service,
    Method,
    Oneof,
}

impl DescriptorOptionScope {
    pub fn extendee(self) -> &'static str {
        match self {
            Self::File => ".google.protobuf.FileOptions",
            Self::Message => ".google.protobuf.MessageOptions",
            Self::Field | Self::ExtensionField => ".google.protobuf.FieldOptions",
            Self::Enum => ".google.protobuf.EnumOptions",
            Self::EnumValue => ".google.protobuf.EnumValueOptions",
            Self::Service => ".google.protobuf.ServiceOptions",
            Self::Method => ".google.protobuf.MethodOptions",
            Self::Oneof => ".google.protobuf.OneofOptions",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoExtension {
    pub file_name: String,
    pub name: String,
    pub extendee: String,
    pub number: u32,
    pub field_type: i32,
    pub type_name: Option<String>,
    pub is_repeated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot index descriptor options for {declaration_name} in {file_name}: {problem}")]
pub struct DescriptorOptionsError {
    pub file_name: String,
    pub declaration_name: String,
    pub problem: DescriptorOptionsProblem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum DescriptorOptionsProblem {
    #[error("invalid protobuf wire data at byte {position_bytes}")]
    InvalidWire {
        position_bytes: usize,
        source: WireProblem,
    },
    #[error("group option {number} is not indexed")]
    UnsupportedGroup { number: u32 },
    #[error("the declaration name is missing or invalid UTF-8")]
    InvalidName,
    #[error("the extension declaration is invalid")]
    InvalidExtension,
    #[error("extension {number} of {extendee} has contradictory declarations")]
    DuplicateExtension { extendee: String, number: u32 },
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: WireLimitKind,
        value: usize,
        limit: usize,
    },
}

#[derive(Debug, Clone, Copy)]
enum Node {
    File,
    Message,
    Field,
    ExtensionField,
    Enum,
    EnumValue,
    Service,
    Method,
    Oneof,
}

impl Node {
    fn scope(self) -> DescriptorOptionScope {
        match self {
            Self::File => DescriptorOptionScope::File,
            Self::Message => DescriptorOptionScope::Message,
            Self::Field => DescriptorOptionScope::Field,
            Self::ExtensionField => DescriptorOptionScope::ExtensionField,
            Self::Enum => DescriptorOptionScope::Enum,
            Self::EnumValue => DescriptorOptionScope::EnumValue,
            Self::Service => DescriptorOptionScope::Service,
            Self::Method => DescriptorOptionScope::Method,
            Self::Oneof => DescriptorOptionScope::Oneof,
        }
    }

    fn options_number(self) -> u32 {
        match self {
            Self::File => FILE_OPTIONS_FIELD,
            Self::Message => MESSAGE_OPTIONS_FIELD,
            Self::Field | Self::ExtensionField => FIELD_OPTIONS_FIELD,
            Self::Enum => ENUM_OPTIONS_FIELD,
            Self::EnumValue => ENUM_VALUE_OPTIONS_FIELD,
            Self::Service => SERVICE_OPTIONS_FIELD,
            Self::Method => METHOD_OPTIONS_FIELD,
            Self::Oneof => ONEOF_OPTIONS_FIELD,
        }
    }

    fn child(self, number: u32) -> Option<Self> {
        match (self, number) {
            (Self::File, FILE_MESSAGE_TYPE_FIELD) | (Self::Message, MESSAGE_NESTED_TYPE_FIELD) => {
                Some(Self::Message)
            }
            (Self::File, FILE_ENUM_TYPE_FIELD) | (Self::Message, MESSAGE_ENUM_TYPE_FIELD) => {
                Some(Self::Enum)
            }
            (Self::File, FILE_SERVICE_FIELD) => Some(Self::Service),
            (Self::File, FILE_EXTENSION_FIELD) | (Self::Message, MESSAGE_EXTENSION_FIELD) => {
                Some(Self::ExtensionField)
            }
            (Self::Message, MESSAGE_FIELD_FIELD) => Some(Self::Field),
            (Self::Message, MESSAGE_ONEOF_DECL_FIELD) => Some(Self::Oneof),
            (Self::Enum, ENUM_VALUE_FIELD) => Some(Self::EnumValue),
            (Self::Service, SERVICE_METHOD_FIELD) => Some(Self::Method),
            (
                Self::File
                | Self::Message
                | Self::Field
                | Self::ExtensionField
                | Self::Enum
                | Self::EnumValue
                | Self::Service
                | Self::Method
                | Self::Oneof,
                _,
            ) => None,
        }
    }
}

fn walk_node(
    options: &mut DescriptorOptions,
    node: Node,
    file_name: &str,
    parent: &str,
    bytes: &[u8],
    depth: usize,
) -> Result<(), DescriptorOptionsError> {
    let problem = |problem| DescriptorOptionsError {
        file_name: file_name.to_owned(),
        declaration_name: parent.to_owned(),
        problem,
    };
    if depth > MAX_DESCRIPTOR_DEPTH {
        return Err(problem(DescriptorOptionsProblem::LimitExceeded {
            kind: WireLimitKind::NestingDepth,
            value: depth,
            limit: MAX_DESCRIPTOR_DEPTH,
        }));
    }
    let name = declaration_name(bytes).map_err(problem)?;
    let full_name = if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}.{name}")
    };
    if let Node::ExtensionField = node {
        options
            .extensions
            .push(extension(file_name, &full_name, bytes).map_err(problem)?);
    }
    let child_parent = if let Node::File = node {
        package_name(bytes).map_err(problem)?.unwrap_or_default()
    } else {
        full_name.as_str()
    };
    for field in WireFields::new(bytes) {
        let field = field.map_err(|error| {
            problem(DescriptorOptionsProblem::InvalidWire {
                position_bytes: error.position_bytes,
                source: error.source,
            })
        })?;
        let WireValue::LengthDelimited(range) = field.value else {
            continue;
        };
        let body = &bytes[range];
        if field.number == node.options_number() {
            options.containers.push(DescriptorOptionContainer {
                file_name: file_name.to_owned(),
                declaration_name: full_name.clone(),
                scope: node.scope(),
                raw: body.to_vec(),
                options: option_fields(body),
            });
        } else if let Some(child) = node.child(field.number) {
            walk_node(options, child, file_name, child_parent, body, depth + 1)?;
        }
    }
    Ok(())
}

fn declaration_name(bytes: &[u8]) -> Result<&str, DescriptorOptionsProblem> {
    text_field(bytes, NAME_FIELD)?.ok_or(DescriptorOptionsProblem::InvalidName)
}

fn package_name(bytes: &[u8]) -> Result<Option<&str>, DescriptorOptionsProblem> {
    text_field(bytes, FILE_PACKAGE_FIELD)
}

fn text_field(bytes: &[u8], number: u32) -> Result<Option<&str>, DescriptorOptionsProblem> {
    let mut text = None;
    for field in WireFields::new(bytes) {
        let field = field.map_err(|error| DescriptorOptionsProblem::InvalidWire {
            position_bytes: error.position_bytes,
            source: error.source,
        })?;
        if field.number == number
            && let WireValue::LengthDelimited(range) = field.value
        {
            text = Some(
                std::str::from_utf8(&bytes[range])
                    .map_err(|_| DescriptorOptionsProblem::InvalidName)?,
            );
        }
    }
    Ok(text)
}

fn extension(
    file_name: &str,
    full_name: &str,
    bytes: &[u8],
) -> Result<ProtoExtension, DescriptorOptionsProblem> {
    let field = FieldDescriptorProto::decode(bytes)
        .map_err(|_| DescriptorOptionsProblem::InvalidExtension)?;
    let is_repeated = field.label() == Label::Repeated;
    let number = field
        .number
        .and_then(|number| u32::try_from(number).ok())
        .filter(|number| *number > 0)
        .ok_or(DescriptorOptionsProblem::InvalidExtension)?;
    let extendee = field
        .extendee
        .filter(|name| !name.is_empty())
        .ok_or(DescriptorOptionsProblem::InvalidExtension)?;
    Ok(ProtoExtension {
        file_name: file_name.to_owned(),
        name: full_name.to_owned(),
        extendee,
        number,
        field_type: field
            .r#type
            .ok_or(DescriptorOptionsProblem::InvalidExtension)?,
        type_name: field.type_name,
        is_repeated,
    })
}

fn option_fields(bytes: &[u8]) -> Result<Vec<DescriptorOption>, DescriptorOptionsProblem> {
    WireFields::new(bytes)
        .map(|field| {
            let field = field.map_err(|error| DescriptorOptionsProblem::InvalidWire {
                position_bytes: error.position_bytes,
                source: error.source,
            })?;
            let value = match field.value {
                WireValue::Varint(value) => DescriptorOptionValue::Varint(value),
                WireValue::Fixed64(value) => DescriptorOptionValue::Fixed64(value),
                WireValue::LengthDelimited(range) => {
                    DescriptorOptionValue::LengthDelimited(bytes[range].to_vec())
                }
                WireValue::Fixed32(value) => DescriptorOptionValue::Fixed32(value),
                WireValue::Group(_) => {
                    return Err(DescriptorOptionsProblem::UnsupportedGroup {
                        number: field.number,
                    });
                }
            };
            Ok(DescriptorOption {
                number: field.number,
                value,
            })
        })
        .collect()
}
