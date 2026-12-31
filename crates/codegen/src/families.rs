use std::collections::{BTreeMap, BTreeSet};

use prost_types::FileDescriptorProto;
use soular_definitions::{MessageCatalog, MessageResolution};

use crate::valve_names::{FAMILIES, ID_ENUM_NAME_SUFFIXES, ID_ENUMS_NOT_IN_DEMOS, MARKER_VALUES};
use crate::{CodegenError, ProtoRenderProblem};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MessageRow {
    pub message_id: u32,
    pub family_variant: &'static str,
    pub value_name: String,
    pub type_name: Option<String>,
    pub association: MessageResolution,
    pub candidate_type_names: Vec<String>,
}

pub fn protocol_message_ids(files: &[FileDescriptorProto]) -> Result<Vec<u32>, CodegenError> {
    Ok(message_declarations(files)?
        .into_iter()
        .map(|row| row.message_id)
        .collect())
}

pub(crate) fn message_rows(
    files: &[FileDescriptorProto],
    catalog: &MessageCatalog,
) -> Result<Vec<MessageRow>, CodegenError> {
    let message_names: BTreeSet<&str> = files
        .iter()
        .flat_map(|file| {
            file.message_type
                .iter()
                .map(prost_types::DescriptorProto::name)
        })
        .collect();
    let mut rows = message_declarations(files)?;
    for message_id in catalog.entries.keys() {
        if !rows.iter().any(|row| row.message_id == *message_id) {
            return Err(ProtoRenderProblem::UnexpectedMessageCatalogEntry {
                message_id: *message_id,
            }
            .into());
        }
    }
    for row in &mut rows {
        let entry = catalog.entries.get(&row.message_id).ok_or(
            ProtoRenderProblem::MissingMessageCatalogEntry {
                message_id: row.message_id,
            },
        )?;
        row.type_name = entry.resolved_type_name().map(str::to_owned);
        if let Some(type_name) = &row.type_name
            && !message_names.contains(type_name.as_str())
        {
            return Err(ProtoRenderProblem::MissingMessagePayload {
                message_id: row.message_id,
                type_name: type_name.clone(),
            }
            .into());
        }
        row.association = entry.resolution();
        row.candidate_type_names = entry
            .candidate_type_names()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }
    Ok(rows)
}

fn message_declarations(files: &[FileDescriptorProto]) -> Result<Vec<MessageRow>, CodegenError> {
    check_every_id_enum_is_known(files)?;
    let mut rows_by_message_id = BTreeMap::new();
    for family in &FAMILIES {
        let enum_name = family.enum_name;
        let enumeration = files
            .iter()
            .flat_map(|file| file.enum_type.iter())
            .find(|enumeration| enumeration.name() == enum_name)
            .ok_or(ProtoRenderProblem::MissingMessageIdEnum { enum_name })?;
        for value in &enumeration.value {
            let value_name = value.name();
            if MARKER_VALUES.contains(&value_name) {
                continue;
            }
            let message_id = u32::try_from(value.number()).map_err(|_| {
                ProtoRenderProblem::InvalidMessageId {
                    value_name: value_name.to_owned(),
                    message_id: value.number(),
                }
            })?;
            let row = MessageRow {
                message_id,
                family_variant: family.variant,
                value_name: value_name.to_owned(),
                type_name: None,
                association: MessageResolution::Unresolved,
                candidate_type_names: Vec::new(),
            };
            if let Some(existing) = rows_by_message_id.insert(message_id, row) {
                return Err(ProtoRenderProblem::DuplicateMessageId {
                    message_id,
                    first_value_name: existing.value_name,
                    second_value_name: value_name.to_owned(),
                }
                .into());
            }
        }
    }
    Ok(rows_by_message_id.into_values().collect())
}

fn check_every_id_enum_is_known(files: &[FileDescriptorProto]) -> Result<(), CodegenError> {
    let unknown = files
        .iter()
        .flat_map(|file| file.enum_type.iter())
        .map(prost_types::EnumDescriptorProto::name)
        .find(|enum_name| {
            ID_ENUM_NAME_SUFFIXES
                .iter()
                .any(|suffix| enum_name.ends_with(suffix))
                && !ID_ENUMS_NOT_IN_DEMOS.contains(enum_name)
                && !FAMILIES.iter().any(|family| family.enum_name == *enum_name)
        });
    match unknown {
        Some(enum_name) => Err(CodegenError::from(
            ProtoRenderProblem::UnknownMessageIdEnum {
                enum_name: enum_name.to_owned(),
            },
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use prost_types::{EnumDescriptorProto, EnumValueDescriptorProto};

    use super::*;

    fn id_enum(name: &str, values: &[(&str, i32)]) -> EnumDescriptorProto {
        EnumDescriptorProto {
            name: Some(name.to_owned()),
            value: values
                .iter()
                .map(|(value_name, number)| EnumValueDescriptorProto {
                    name: Some((*value_name).to_owned()),
                    number: Some(*number),
                    ..EnumValueDescriptorProto::default()
                })
                .collect(),
            ..EnumDescriptorProto::default()
        }
    }

    fn file_with_every_family(extra_enum: Option<EnumDescriptorProto>) -> FileDescriptorProto {
        let mut enum_type: Vec<EnumDescriptorProto> = FAMILIES
            .iter()
            .map(|family| id_enum(family.enum_name, &[]))
            .collect();
        enum_type.extend(extra_enum);
        FileDescriptorProto {
            enum_type,
            ..FileDescriptorProto::default()
        }
    }

    #[test]
    fn an_unknown_message_id_enum_is_refused() {
        assert!(protocol_message_ids(&[file_with_every_family(None)]).is_ok());
        let unknown = id_enum("ENewGameEvents", &[]);
        assert!(matches!(
            protocol_message_ids(&[file_with_every_family(Some(unknown))]),
            Err(CodegenError::ProtoRender(ProtoRenderProblem::UnknownMessageIdEnum { enum_name })) if enum_name == "ENewGameEvents"
        ));
    }

    #[test]
    fn declarations_do_not_infer_payloads_from_labels() -> soular_test_support::TestResult {
        let mut file = file_with_every_family(None);
        file.enum_type[0] = id_enum("NET_Messages", &[("net_NewMessage", 2)]);
        assert_eq!(protocol_message_ids(std::slice::from_ref(&file))?, [2]);
        assert!(matches!(
            message_rows(std::slice::from_ref(&file), &MessageCatalog::default()),
            Err(CodegenError::ProtoRender(
                ProtoRenderProblem::MissingMessageCatalogEntry { message_id: 2 }
            ))
        ));
        file.enum_type[0] = id_enum("NET_Messages", &[("net_Invalid", -1)]);
        assert!(matches!(
            protocol_message_ids(&[file]),
            Err(CodegenError::ProtoRender(
                ProtoRenderProblem::InvalidMessageId { message_id: -1, .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn a_message_id_used_twice_names_both_values() {
        let mut file = file_with_every_family(None);
        file.enum_type[0] = id_enum(FAMILIES[0].enum_name, &[("first_value", 2)]);
        file.enum_type[1] = id_enum(FAMILIES[1].enum_name, &[("second_value", 2)]);
        let error = protocol_message_ids(&[file])
            .err()
            .map(|error| error.to_string());
        assert_eq!(
            error.as_deref(),
            Some("message id 2 is used by both first_value and second_value")
        );
    }
}
