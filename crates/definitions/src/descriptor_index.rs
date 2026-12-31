use prost::Message;
use prost_types::{DescriptorProto, FileDescriptorProto};
use serde::{Deserialize, Serialize};

use crate::{DefinitionsError, ExtractedProtoFile, ProtoSetProblem};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoMessageDeclaration {
    pub full_name: String,
    /// Top-level message index followed by nested message indices.
    pub message_indices: Vec<usize>,
}

/// Lists each file's messages with children before their parent, preserving source order.
pub fn descriptor_message_postorder(
    file: &ExtractedProtoFile,
) -> Result<Vec<ProtoMessageDeclaration>, DefinitionsError> {
    let descriptor = FileDescriptorProto::decode(file.descriptor.as_slice()).map_err(|source| {
        ProtoSetProblem::InvalidProtoDescriptor {
            file_name: file.name.clone(),
            source,
        }
    })?;
    if descriptor.name() != file.name {
        return Err(ProtoSetProblem::ProtoPathMismatch {
            path: file.name.clone(),
            file_name: descriptor.name().to_owned(),
        }
        .into());
    }
    let mut declarations = Vec::new();
    visit_messages_postorder(&descriptor, &mut |_, declaration| {
        declarations.push(declaration);
    });
    Ok(declarations)
}

/// Calls `visit` with each message of a file and its declaration, children before their
/// parent, preserving source order.
pub fn visit_messages_postorder<'file>(
    file: &'file FileDescriptorProto,
    visit: &mut impl FnMut(&'file DescriptorProto, ProtoMessageDeclaration),
) {
    for (index, message) in file.message_type.iter().enumerate() {
        visit_message(message, file.package(), &mut vec![index], visit);
    }
}

fn visit_message<'file>(
    message: &'file DescriptorProto,
    parent: &str,
    message_indices: &mut Vec<usize>,
    visit: &mut impl FnMut(&'file DescriptorProto, ProtoMessageDeclaration),
) {
    let full_name = if parent.is_empty() {
        message.name().to_owned()
    } else {
        format!("{parent}.{}", message.name())
    };
    for (index, nested) in message.nested_type.iter().enumerate() {
        message_indices.push(index);
        visit_message(nested, &full_name, message_indices, visit);
        message_indices.pop();
    }
    let declaration = ProtoMessageDeclaration {
        full_name,
        message_indices: message_indices.clone(),
    };
    visit(message, declaration);
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn nested_message_postorder_keeps_package_names_and_source_indices() -> TestResult {
        let file = ExtractedProtoFile {
            name: "nested.proto".to_owned(),
            library: "test.dll".to_owned(),
            descriptor: FileDescriptorProto {
                name: Some("nested.proto".to_owned()),
                package: Some("test".to_owned()),
                message_type: vec![
                    DescriptorProto {
                        name: Some("Outer".to_owned()),
                        nested_type: vec![
                            DescriptorProto {
                                name: Some("First".to_owned()),
                                ..DescriptorProto::default()
                            },
                            DescriptorProto {
                                name: Some("Second".to_owned()),
                                ..DescriptorProto::default()
                            },
                        ],
                        ..DescriptorProto::default()
                    },
                    DescriptorProto {
                        name: Some("Last".to_owned()),
                        ..DescriptorProto::default()
                    },
                ],
                ..FileDescriptorProto::default()
            }
            .encode_to_vec(),
        };
        let declarations = descriptor_message_postorder(&file)?;
        assert_eq!(
            declarations,
            vec![
                ProtoMessageDeclaration {
                    full_name: "test.Outer.First".to_owned(),
                    message_indices: vec![0, 0]
                },
                ProtoMessageDeclaration {
                    full_name: "test.Outer.Second".to_owned(),
                    message_indices: vec![0, 1]
                },
                ProtoMessageDeclaration {
                    full_name: "test.Outer".to_owned(),
                    message_indices: vec![0]
                },
                ProtoMessageDeclaration {
                    full_name: "test.Last".to_owned(),
                    message_indices: vec![1]
                },
            ]
        );
        Ok(())
    }
}
