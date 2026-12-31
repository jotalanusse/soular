mod compare;
mod controls;
mod corpus;
mod evidence;
mod reference;
mod report;
mod sweep;

use std::collections::BTreeMap;

use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorSet};

use soular_definitions::{ExtractedProtoSet, GameData, workspace_stores};
use soular_protos::ProtoSet;

type Check<T> = Result<T, String>;

struct Field {
    descriptor: FieldDescriptorProto,
    child: Option<usize>,
    enum_values: Vec<i32>,
}

impl Field {
    fn kind(&self) -> Type {
        self.descriptor.r#type()
    }

    fn label(&self) -> Label {
        self.descriptor.label()
    }
}

struct Node {
    name: String,
    fields: BTreeMap<u32, Field>,
    is_map_entry: bool,
}

struct Schema {
    nodes: Vec<Node>,
    names: BTreeMap<String, usize>,
}

impl Schema {
    fn new(descriptors: &FileDescriptorSet) -> Check<Self> {
        let mut declarations = BTreeMap::new();
        let mut enumerations = BTreeMap::new();
        for file in &descriptors.file {
            if file.name().starts_with("google/") {
                continue;
            }
            if !matches!(file.syntax(), "" | "proto2") {
                return Err(format!("unqualified protobuf syntax in {}", file.name()));
            }
            let prefix = file.package();
            for enumeration in &file.enum_type {
                let name = qualified(prefix, enumeration.name());
                enumerations.insert(
                    name,
                    enumeration
                        .value
                        .iter()
                        .map(prost_types::EnumValueDescriptorProto::number)
                        .collect::<Vec<_>>(),
                );
            }
            for message in &file.message_type {
                collect_declarations(prefix, message, &mut declarations)?;
            }
        }
        for (name, declaration) in &declarations {
            for enumeration in &declaration.enum_type {
                enumerations.insert(
                    qualified(name, enumeration.name()),
                    enumeration
                        .value
                        .iter()
                        .map(prost_types::EnumValueDescriptorProto::number)
                        .collect::<Vec<_>>(),
                );
            }
        }
        let names: BTreeMap<_, _> = declarations
            .keys()
            .enumerate()
            .map(|(index, name)| (name.clone(), index))
            .collect();
        let mut nodes = Vec::with_capacity(declarations.len());
        for (name, declaration) in declarations {
            let mut fields = BTreeMap::new();
            for descriptor in &declaration.field {
                let child = if matches!(descriptor.r#type(), Type::Group | Type::Message) {
                    Some(
                        *names
                            .get(descriptor.type_name().trim_start_matches('.'))
                            .ok_or("missing child descriptor")?,
                    )
                } else {
                    None
                };
                let number =
                    u32::try_from(descriptor.number()).map_err(|_| "invalid field number")?;
                let enum_values = if descriptor.r#type() == Type::Enum {
                    enumerations
                        .get(descriptor.type_name().trim_start_matches('.'))
                        .ok_or("missing enum descriptor")?
                        .clone()
                } else {
                    Vec::new()
                };
                if fields
                    .insert(
                        number,
                        Field {
                            descriptor: descriptor.clone(),
                            child,
                            enum_values,
                        },
                    )
                    .is_some()
                {
                    return Err("duplicate source field number".to_owned());
                }
            }
            nodes.push(Node {
                name,
                fields,
                is_map_entry: declaration
                    .options
                    .as_ref()
                    .is_some_and(prost_types::MessageOptions::map_entry),
            });
        }
        Ok(Self { nodes, names })
    }

    fn node(&self, name: &str) -> Check<usize> {
        self.names
            .get(name)
            .copied()
            .ok_or_else(|| format!("missing source message {name}"))
    }
}

fn collect_declarations<'source>(
    prefix: &str,
    message: &'source DescriptorProto,
    declarations: &mut BTreeMap<String, &'source DescriptorProto>,
) -> Check<()> {
    let name = qualified(prefix, message.name());
    if declarations.insert(name.clone(), message).is_some() {
        return Err("duplicate source message".to_owned());
    }
    for child in &message.nested_type {
        collect_declarations(&name, child, declarations)?;
    }
    Ok(())
}

fn qualified(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

fn imported_schemas() -> Result<Vec<(ProtoSet, Schema)>, Box<dyn std::error::Error + Send + Sync>> {
    let data = GameData::from_directory(workspace_stores().root())?;
    ProtoSet::ALL
        .into_iter()
        .map(|set| {
            let descriptors =
                ExtractedProtoSet::from_store(&data.store, &set.sha256())?.descriptor_set()?;
            Ok((set, Schema::new(&descriptors)?))
        })
        .collect()
}
