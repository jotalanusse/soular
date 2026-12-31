use prost::Message;
use prost_types::{
    DescriptorProto, EnumDescriptorProto, EnumOptions, FieldOptions, FileDescriptorProto,
    FileDescriptorSet, MessageOptions,
};

use soular_ids::{Sha256, Sha256Hasher};

/// The Valve files of a set (not `google/…`), sorted by name, with everything that
/// does not change decoding removed: source info, JSON names, extensions and every
/// option except `packed`, `map_entry` and `allow_alias` (file, message, field, enum,
/// service and method options alike). Valve's own annotations (such as
/// `boxed_type`) are options and go too, so sets that differ only in them are equal.
pub fn normalize(descriptor_set: &FileDescriptorSet) -> Vec<FileDescriptorProto> {
    let mut files: Vec<FileDescriptorProto> = descriptor_set
        .file
        .iter()
        .filter(|file| !file.name().starts_with("google/"))
        .map(normalized_file)
        .collect();
    files.sort_by(|left, right| left.name().cmp(right.name()));
    files
}

/// The SHA-256 of a normalized set: equal for sets that decode the same.
pub fn normalized_set_sha256(files: &[FileDescriptorProto]) -> Sha256 {
    let mut hasher = Sha256Hasher::default();
    for file in files {
        hasher.update(&file.encode_to_vec());
    }
    hasher.into_sha256()
}

fn normalized_file(file: &FileDescriptorProto) -> FileDescriptorProto {
    let mut file = file.clone();
    file.source_code_info = None;
    file.options = None;
    file.extension.clear();
    file.dependency
        .retain(|file_name| !file_name.starts_with("google/"));
    file.public_dependency.clear();
    file.weak_dependency.clear();
    for message in &mut file.message_type {
        normalize_message(message);
    }
    for enumeration in &mut file.enum_type {
        normalize_enum(enumeration);
    }
    for service in &mut file.service {
        service.options = None;
        for method in &mut service.method {
            method.options = None;
        }
    }
    file
}

fn normalize_message(message: &mut DescriptorProto) {
    message.options = message
        .options
        .as_ref()
        .and_then(|options| options.map_entry)
        .map(|map_entry| MessageOptions {
            map_entry: Some(map_entry),
            ..MessageOptions::default()
        });
    message.extension.clear();
    message.extension_range.clear();
    for field in &mut message.field {
        field.json_name = None;
        field.options = field
            .options
            .as_ref()
            .and_then(|options| options.packed)
            .map(|packed| FieldOptions {
                packed: Some(packed),
                ..FieldOptions::default()
            });
    }
    for nested in &mut message.nested_type {
        normalize_message(nested);
    }
    for enumeration in &mut message.enum_type {
        normalize_enum(enumeration);
    }
}

fn normalize_enum(enumeration: &mut EnumDescriptorProto) {
    enumeration.options = enumeration
        .options
        .as_ref()
        .and_then(|options| options.allow_alias)
        .map(|allow_alias| EnumOptions {
            allow_alias: Some(allow_alias),
            ..EnumOptions::default()
        });
    for value in &mut enumeration.value {
        value.options = None;
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;
    use crate::compile_set;

    const HEADER: &str = "syntax = \"proto2\";\n\n";

    fn proto_set(name: &str, demo_proto: &str) -> Result<TemporaryDirectory, std::io::Error> {
        let directory = TemporaryDirectory::new(&format!("definitions-{name}"))?;
        std::fs::write(
            directory.path().join("demo.proto"),
            format!("{HEADER}{demo_proto}"),
        )?;
        Ok(directory)
    }

    fn normalized(
        directory: &TemporaryDirectory,
    ) -> Result<Vec<FileDescriptorProto>, protox::Error> {
        Ok(normalize(&compile_set(directory.path())?))
    }

    #[test]
    fn annotations_do_not_change_the_sha256_but_a_field_type_does() -> TestResult {
        let plain = proto_set("plain", "message CMsgKill { optional int32 victim = 1; }\n")?;
        let annotated = proto_set(
            "annotated",
            "import \"google/protobuf/descriptor.proto\";\nextend google.protobuf.FieldOptions { optional string boxed_type = 50000; }\nmessage CMsgKill { optional int32 victim = 1 [(boxed_type) = \"CEntityIndex\"]; }\n",
        )?;
        let retyped = proto_set(
            "retyped",
            "message CMsgKill { optional uint32 victim = 1; }\n",
        )?;
        let plain_sha256 = normalized_set_sha256(&normalized(&plain)?);
        assert_eq!(
            plain_sha256,
            normalized_set_sha256(&normalized(&annotated)?)
        );
        assert_ne!(plain_sha256, normalized_set_sha256(&normalized(&retyped)?));
        Ok(())
    }
}
