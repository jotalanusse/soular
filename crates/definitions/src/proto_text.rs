use std::fmt::Write as _;

use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{
    DescriptorProto, EnumDescriptorProto, FieldDescriptorProto, FileDescriptorProto,
    ServiceDescriptorProto,
};

use crate::Emitter;

const INDENT: &str = "\t";

pub const MAX_FIELD_NUMBER: i32 = 536_870_911;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProtoSyntax {
    Proto2,
    Proto3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldPlace {
    Message,
    OneofMember,
}

pub(crate) fn render_proto_file(file: &FileDescriptorProto) -> String {
    let mut emitter = Emitter::default();
    let syntax = if file.syntax().is_empty() {
        "proto2"
    } else {
        file.syntax()
    };
    emitter.line(format_args!("syntax = \"{syntax}\";"));
    if !file.package().is_empty() {
        emitter.line(format_args!("package {};", file.package()));
    }
    if !file.dependency.is_empty() {
        emitter.line("");
    }
    for (index, dependency) in file.dependency.iter().enumerate() {
        let is_public = file
            .public_dependency
            .iter()
            .any(|public| usize::try_from(*public).ok() == Some(index));
        let modifier = if is_public { "public " } else { "" };
        emitter.line(format_args!("import {modifier}\"{dependency}\";"));
    }
    let syntax = if syntax == "proto3" {
        ProtoSyntax::Proto3
    } else {
        ProtoSyntax::Proto2
    };
    for enumeration in &file.enum_type {
        emitter.line("");
        render_enum(enumeration, 0, &mut emitter);
    }
    for message in &file.message_type {
        emitter.line("");
        render_message(&mut emitter, message, 0, syntax);
    }
    render_extensions(&mut emitter, &file.extension, 0, syntax);
    for service in &file.service {
        emitter.line("");
        render_service(service, &mut emitter);
    }
    emitter.into_string()
}

fn render_message(
    emitter: &mut Emitter,
    message: &DescriptorProto,
    depth: usize,
    syntax: ProtoSyntax,
) {
    let indent = INDENT.repeat(depth);
    let inner = INDENT.repeat(depth + 1);
    emitter.line(format_args!("{indent}message {} {{", message.name()));
    let map_entries: Vec<&DescriptorProto> = message
        .nested_type
        .iter()
        .filter(|nested| map_entry_fields(nested).is_some())
        .collect();
    for enumeration in &message.enum_type {
        render_enum(enumeration, depth + 1, emitter);
    }
    for nested in &message.nested_type {
        if map_entry_fields(nested).is_none() {
            render_message(emitter, nested, depth + 1, syntax);
        }
    }
    let mut rendered_oneofs = Vec::new();
    for field in &message.field {
        let real_oneof = field
            .oneof_index
            .filter(|_| !field.proto3_optional())
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| Some((index, message.oneof_decl.get(index)?)));
        match real_oneof {
            Some((index, oneof)) => {
                if rendered_oneofs.contains(&index) {
                    continue;
                }
                rendered_oneofs.push(index);
                emitter.line(format_args!("{inner}oneof {} {{", oneof.name()));
                for member in message.field.iter().filter(|member| {
                    !member.proto3_optional()
                        && member
                            .oneof_index
                            .and_then(|value| usize::try_from(value).ok())
                            == Some(index)
                }) {
                    emitter.line(format_args!(
                        "{}{};",
                        INDENT.repeat(depth + 2),
                        field_declaration(member, &map_entries, FieldPlace::OneofMember, syntax)
                    ));
                }
                emitter.line(format_args!("{inner}}}"));
            }
            None => {
                emitter.line(format_args!(
                    "{inner}{};",
                    field_declaration(field, &map_entries, FieldPlace::Message, syntax)
                ));
            }
        }
    }
    for range in &message.extension_range {
        let end = range.end().saturating_sub(1);
        let end = if end >= MAX_FIELD_NUMBER {
            "max".to_owned()
        } else {
            end.to_string()
        };
        emitter.line(format_args!(
            "{inner}extensions {} to {end};",
            range.start()
        ));
    }
    for range in &message.reserved_range {
        let end = range.end().saturating_sub(1);
        if end == range.start() {
            emitter.line(format_args!("{inner}reserved {};", range.start()));
        } else {
            emitter.line(format_args!("{inner}reserved {} to {end};", range.start()));
        }
    }
    for name in &message.reserved_name {
        emitter.line(format_args!("{inner}reserved \"{name}\";"));
    }
    render_extensions(emitter, &message.extension, depth + 1, syntax);
    emitter.line(format_args!("{indent}}}"));
}

fn render_extensions(
    emitter: &mut Emitter,
    extensions: &[FieldDescriptorProto],
    depth: usize,
    syntax: ProtoSyntax,
) {
    let mut extendees: Vec<&str> = Vec::new();
    for extension in extensions {
        if !extendees.contains(&extension.extendee()) {
            extendees.push(extension.extendee());
        }
    }
    let indent = INDENT.repeat(depth);
    for extendee in extendees {
        emitter.line(format_args!("\n{indent}extend {extendee} {{"));
        for extension in extensions
            .iter()
            .filter(|field| field.extendee() == extendee)
        {
            emitter.line(format_args!(
                "{}{};",
                INDENT.repeat(depth + 1),
                field_declaration(extension, &[], FieldPlace::Message, syntax)
            ));
        }
        emitter.line(format_args!("{indent}}}"));
    }
}

fn field_declaration(
    field: &FieldDescriptorProto,
    map_entries: &[&DescriptorProto],
    place: FieldPlace,
    syntax: ProtoSyntax,
) -> String {
    let map_fields = map_entries
        .iter()
        .filter(|entry| {
            field.label() == Label::Repeated
                && field.type_name().ends_with(&format!(".{}", entry.name()))
        })
        .find_map(|entry| map_entry_fields(entry));
    let mut declaration = if let Some((key, value)) = map_fields {
        format!(
            "map<{}, {}> {} = {}",
            field_type(key),
            field_type(value),
            field.name(),
            field.number()
        )
    } else {
        let label = match field.label() {
            Label::Required => "required ",
            Label::Repeated => "repeated ",
            Label::Optional if syntax == ProtoSyntax::Proto2 || field.proto3_optional() => {
                "optional "
            }
            Label::Optional => "",
        };
        let label = match place {
            FieldPlace::Message => label,
            FieldPlace::OneofMember => "",
        };
        format!(
            "{label}{} {} = {}",
            field_type(field),
            field.name(),
            field.number()
        )
    };
    let mut options = Vec::new();
    if let Some(default) = &field.default_value {
        options.push(format!("default = {}", default_literal(field, default)));
    }
    if let Some(packed) = field.options.as_ref().and_then(|options| options.packed) {
        options.push(format!("packed = {packed}"));
    }
    if !options.is_empty() {
        let _ = write!(declaration, " [{}]", options.join(", "));
    }
    declaration
}

fn field_type(field: &FieldDescriptorProto) -> String {
    match field.r#type() {
        Type::Message | Type::Enum | Type::Group => field.type_name().to_owned(),
        Type::Double => "double".to_owned(),
        Type::Float => "float".to_owned(),
        Type::Int64 => "int64".to_owned(),
        Type::Uint64 => "uint64".to_owned(),
        Type::Int32 => "int32".to_owned(),
        Type::Fixed64 => "fixed64".to_owned(),
        Type::Fixed32 => "fixed32".to_owned(),
        Type::Bool => "bool".to_owned(),
        Type::String => "string".to_owned(),
        Type::Bytes => "bytes".to_owned(),
        Type::Uint32 => "uint32".to_owned(),
        Type::Sfixed32 => "sfixed32".to_owned(),
        Type::Sfixed64 => "sfixed64".to_owned(),
        Type::Sint32 => "sint32".to_owned(),
        Type::Sint64 => "sint64".to_owned(),
    }
}

fn default_literal(field: &FieldDescriptorProto, default: &str) -> String {
    match field.r#type() {
        Type::String => format!("\"{}\"", escape(default)),
        Type::Bytes => format!("\"{default}\""),
        Type::Double
        | Type::Float
        | Type::Int64
        | Type::Uint64
        | Type::Int32
        | Type::Fixed64
        | Type::Fixed32
        | Type::Bool
        | Type::Message
        | Type::Enum
        | Type::Group
        | Type::Uint32
        | Type::Sfixed32
        | Type::Sfixed64
        | Type::Sint32
        | Type::Sint64 => default.to_owned(),
    }
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            character if character.is_ascii_control() => {
                let _ = write!(escaped, "\\{:03o}", u32::from(character));
            }
            character => escaped.push(character),
        }
    }
    escaped
}

fn render_enum(enumeration: &EnumDescriptorProto, depth: usize, emitter: &mut Emitter) {
    let indent = INDENT.repeat(depth);
    let inner = INDENT.repeat(depth + 1);
    emitter.line(format_args!("{indent}enum {} {{", enumeration.name()));
    if enumeration
        .options
        .as_ref()
        .and_then(|options| options.allow_alias)
        == Some(true)
    {
        emitter.line(format_args!("{inner}option allow_alias = true;"));
    }
    for value in &enumeration.value {
        emitter.line(format_args!(
            "{inner}{} = {};",
            value.name(),
            value.number()
        ));
    }
    for range in &enumeration.reserved_range {
        if range.end() == range.start() {
            emitter.line(format_args!("{inner}reserved {};", range.start()));
        } else {
            emitter.line(format_args!(
                "{inner}reserved {} to {};",
                range.start(),
                range.end()
            ));
        }
    }
    for name in &enumeration.reserved_name {
        emitter.line(format_args!("{inner}reserved \"{name}\";"));
    }
    emitter.line(format_args!("{indent}}}"));
}

fn render_service(service: &ServiceDescriptorProto, emitter: &mut Emitter) {
    emitter.line(format_args!("service {} {{", service.name()));
    for method in &service.method {
        let client = if method.client_streaming() {
            "stream "
        } else {
            ""
        };
        let server = if method.server_streaming() {
            "stream "
        } else {
            ""
        };
        emitter.line(format_args!(
            "{INDENT}rpc {} ({client}{}) returns ({server}{});",
            method.name(),
            method.input_type(),
            method.output_type()
        ));
    }
    emitter.line(format_args!("}}"));
}

fn map_entry_fields(
    message: &DescriptorProto,
) -> Option<(&FieldDescriptorProto, &FieldDescriptorProto)> {
    if message.options.as_ref()?.map_entry != Some(true) {
        return None;
    }
    let field = |number| message.field.iter().find(|field| field.number() == number);
    Some((field(1)?, field(2)?))
}

#[cfg(test)]
mod tests {
    use prost_types::MessageOptions;

    use super::*;

    fn field(name: &str, number: i32, field_type: Type) -> FieldDescriptorProto {
        FieldDescriptorProto {
            name: Some(name.to_owned()),
            number: Some(number),
            r#type: Some(field_type.into()),
            ..FieldDescriptorProto::default()
        }
    }

    fn file_with(message: DescriptorProto) -> FileDescriptorProto {
        FileDescriptorProto {
            name: Some("test.proto".to_owned()),
            message_type: vec![message],
            ..FileDescriptorProto::default()
        }
    }

    #[test]
    fn a_map_entry_without_its_value_field_is_rendered_as_a_message() {
        let entry = DescriptorProto {
            name: Some("FooEntry".to_owned()),
            field: vec![field("key", 1, Type::String)],
            options: Some(MessageOptions {
                map_entry: Some(true),
                ..MessageOptions::default()
            }),
            ..DescriptorProto::default()
        };
        let foo = FieldDescriptorProto {
            label: Some(Label::Repeated.into()),
            type_name: Some(".M.FooEntry".to_owned()),
            ..field("foo", 1, Type::Message)
        };
        let text = render_proto_file(&file_with(DescriptorProto {
            name: Some("M".to_owned()),
            field: vec![foo],
            nested_type: vec![entry],
            ..DescriptorProto::default()
        }));
        assert!(text.contains("message FooEntry {"), "{text}");
        assert!(text.contains("repeated .M.FooEntry foo = 1;"), "{text}");
    }

    #[test]
    fn a_field_of_an_undeclared_oneof_is_rendered_as_a_field() {
        let choice = FieldDescriptorProto {
            oneof_index: Some(0),
            ..field("choice", 1, Type::Int32)
        };
        let text = render_proto_file(&file_with(DescriptorProto {
            name: Some("M".to_owned()),
            field: vec![choice],
            ..DescriptorProto::default()
        }));
        assert!(!text.contains("oneof"), "{text}");
        assert!(text.contains("int32 choice = 1;"), "{text}");
    }
}
