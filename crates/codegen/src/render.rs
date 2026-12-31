mod message_support;

use std::collections::{BTreeMap, BTreeSet};

use heck::{ToSnakeCase, ToUpperCamelCase};
use prost_types::{FileDescriptorProto, FileDescriptorSet};
use soular_definitions::{DataModule, Emitter, MessageCatalog, ProtoSetModule};
use soular_ids::Sha256;

use crate::normalize::{TopLevelType, rewrite_references, split_reference, top_level_types};
use crate::set_enum::{SetEnum, render_set_enum, render_sha256_arms, variant_name};
use crate::valve_names::{EMBEDDED_MESSAGES, ENGINE_MESSAGES, EmbeddedMessage};
use crate::{CodegenError, MessageRow, ProtoRenderProblem, message_rows, top_level_hashes};

const SHARED_PACKAGE: &str = "soular_shared";

#[derive(Debug)]
pub struct RenderedCode {
    pub shared: FileDescriptorSet,
    pub sets_source: String,
}

#[derive(Debug, Clone)]
pub struct ProtoSetSource {
    pub module: ProtoSetModule,
    pub files: Vec<FileDescriptorProto>,
    pub catalog: MessageCatalog,
}

struct RenderedSet<'module> {
    module: &'module DataModule,
    variant: String,
    hashes: BTreeMap<String, String>,
    types: BTreeMap<String, TopLevelType>,
    rows: Vec<MessageRow>,
    catalog_sha256: Sha256,
}

struct MessageType<'set> {
    type_name: &'set str,
    rust_name: String,
}

/// Renders the shared protobuf files and one module per proto set. Fails with
/// [`CodegenError::NoGameVersions`] when there are no sets.
pub fn render_proto_sets(sets: &[ProtoSetSource]) -> Result<RenderedCode, CodegenError> {
    if sets.is_empty() {
        return Err(CodegenError::NoGameVersions);
    }
    let mut rendered_sets = Vec::new();
    let mut shared: BTreeMap<String, FileDescriptorProto> = BTreeMap::new();
    for ProtoSetSource {
        module: ProtoSetModule {
            module,
            message_catalog_sha256,
        },
        files,
        catalog,
    } in sets
    {
        for file in files {
            if !matches!(file.syntax(), "" | "proto2") {
                return Err(ProtoRenderProblem::UnsupportedProtoSyntax {
                    file_name: file.name().to_owned(),
                    syntax: file.syntax().to_owned(),
                }
                .into());
            }
        }
        let types = top_level_types(files)?;
        let hashes = top_level_hashes(files)?;
        for (name, top_level) in &types {
            let package = package_of(&hashes[name]);
            if shared.contains_key(&package) {
                continue;
            }
            let mut file = FileDescriptorProto {
                name: Some(format!("{SHARED_PACKAGE}/h{}.proto", hashes[name])),
                package: Some(package.clone()),
                syntax: Some("proto2".to_owned()),
                ..FileDescriptorProto::default()
            };
            match top_level {
                TopLevelType::Enum(enumeration) => file.enum_type.push(enumeration.clone()),
                TopLevelType::Message(message) => {
                    let mut message = message.clone();
                    rewrite_references(&mut message, &mut |reference| {
                        let (top_level_name, rest) = split_reference(reference, &types)?;
                        Ok(format!(
                            ".{}.{top_level_name}{rest}",
                            package_of(&hashes[top_level_name])
                        ))
                    })?;
                    file.message_type.push(message);
                }
            }
            shared.insert(package, file);
        }
        rendered_sets.push(RenderedSet {
            module,
            variant: variant_name(module),
            hashes,
            types,
            rows: message_rows(files, catalog)?,
            catalog_sha256: *message_catalog_sha256,
        });
    }
    let shared = FileDescriptorSet {
        file: shared.into_values().collect(),
    };
    let mut sets_source = render_source(&rendered_sets)?;
    sets_source.push_str(&message_support::render(&shared, &rendered_sets)?);
    Ok(RenderedCode {
        shared,
        sets_source,
    })
}

fn package_of(hash: &str) -> String {
    format!("{SHARED_PACKAGE}.h{hash}")
}

fn shared_path(hash: &str) -> String {
    format!("crate::generated::{SHARED_PACKAGE}::h{hash}")
}

fn render_source(sets: &[RenderedSet<'_>]) -> Result<String, CodegenError> {
    let mut emitter = Emitter::default();
    let common: BTreeSet<&String> = sets[0]
        .hashes
        .iter()
        .filter(|(name, hash)| sets.iter().all(|set| set.hashes.get(*name) == Some(*hash)))
        .map(|(name, _)| name)
        .collect();
    for name in &common {
        let path = shared_path(&sets[0].hashes[*name]);
        emitter.line(format_args!("pub use {path}::*;"));
    }
    for set in sets {
        let other_variants: Vec<&str> = sets
            .iter()
            .map(|other| other.variant.as_str())
            .filter(|variant| *variant != set.variant)
            .collect();
        render_set(set, &other_variants, &mut emitter);
    }
    render_root(sets, &mut emitter)?;
    Ok(emitter.into_string())
}

fn render_set(set: &RenderedSet<'_>, other_variants: &[&str], emitter: &mut Emitter) {
    let name = &set.module.module_name;
    emitter.line(format_args!(
        "
pub mod {name} {{"
    ));
    render_set_exports(set, emitter);
    render_message_table(set, emitter);
    let mut seen = BTreeSet::new();
    let message_types: Vec<MessageType<'_>> = set
        .rows
        .iter()
        .filter_map(|row| row.type_name.as_deref())
        .filter(|type_name| seen.insert(*type_name))
        .map(|type_name| MessageType {
            type_name,
            rust_name: type_name.to_upper_camel_case(),
        })
        .collect();
    render_message_enum(&message_types, emitter);
    render_message_type_name(&message_types, emitter);
    render_message_conversion(&set.variant, other_variants, emitter);
    render_message_decoder(set, emitter);
    render_embedded_decoders(set, emitter);
    emitter.line("}");
}

fn render_set_exports(set: &RenderedSet<'_>, emitter: &mut Emitter) {
    for hash in set.hashes.values() {
        let path = shared_path(hash);
        emitter.line(format_args!("    pub use {path}::*;"));
    }
}

fn render_message_table(set: &RenderedSet<'_>, emitter: &mut Emitter) {
    emitter.line(
        "
    pub(crate) const MESSAGE_TABLE: &[crate::MessageDescription] = &[",
    );
    for row in &set.rows {
        let MessageRow {
            message_id,
            family_variant,
            value_name,
            type_name,
            association,
            candidate_type_names,
        } = row;
        let candidates = candidate_type_names
            .iter()
            .map(|name| format!("{name:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let type_name = type_name.as_ref().map_or_else(
            || "None".to_owned(),
            |type_name| format!("Some(\"{type_name}\")"),
        );
        emitter.line(format_args!(
            "        crate::MessageDescription {{ message_id: soular_ids::MessageId({message_id}), family: crate::MessageFamily::{family_variant}, value_name: \"{value_name}\", type_name: {type_name}, association: crate::MessageAssociation::{association:?}, candidates: &[{candidates}] }},"
        ));
    }
    emitter.line("    ];");
}

fn render_message_enum(message_types: &[MessageType<'_>], emitter: &mut Emitter) {
    emitter.line(
        "
    #[derive(Debug, Clone, PartialEq)]
    #[cfg_attr(feature = \"serde\", derive(serde::Serialize), serde(untagged))]
    pub enum Message {",
    );
    for MessageType { rust_name, .. } in message_types {
        emitter.line(format_args!("        {rust_name}(Box<{rust_name}>),"));
    }
    emitter.line("    }");
}

fn render_message_type_name(message_types: &[MessageType<'_>], emitter: &mut Emitter) {
    emitter.line(
        "
    impl Message {
        /// Valve's name of the message type, such as `CCitadelUserMsg_HeroKilled`.
        pub fn type_name(&self) -> &'static str {
            match self {",
    );
    for MessageType {
        type_name,
        rust_name,
    } in message_types
    {
        emitter.line(format_args!(
            "                Self::{rust_name}(_) => \"{type_name}\","
        ));
    }
    emitter.line(
        "            }
        }
    }",
    );
}

fn render_message_conversion(variant: &str, other_variants: &[&str], emitter: &mut Emitter) {
    emitter.line(format_args!(
        "
    impl TryFrom<crate::Message> for Message {{
        type Error = crate::Message;

        fn try_from(message: crate::Message) -> Result<Self, crate::Message> {{
            match message {{
                crate::Message::{variant}(message) => Ok(message),"
    ));
    let patterns = other_variants
        .iter()
        .map(|variant| format!("crate::Message::{variant}(_)"))
        .collect::<Vec<_>>()
        .join(" | ");
    match other_variants.len() {
        0 => {}
        1 => emitter.line(format_args!(
            "                other @ {patterns} => Err(other),"
        )),
        _ => emitter.line(format_args!(
            "                other @ ({patterns}) => Err(other),"
        )),
    }
    emitter.line(
        "            }
        }
    }",
    );
}

fn render_message_decoder(set: &RenderedSet<'_>, emitter: &mut Emitter) {
    emitter.line(
        "
    pub(crate) fn decode_message(message_id: u32, body: &[u8]) -> Option<Result<Message, crate::DecodeError>> {
        match message_id {",
    );
    for row in &set.rows {
        let Some(type_name) = &row.type_name else {
            let message_id = row.message_id;
            let association = row.association;
            emitter.line(format_args!(
                "            {message_id} => Some(Err(crate::DecodeError::UnqualifiedMessage {{ message_id: soular_ids::MessageId({message_id}), association: crate::MessageAssociation::{association:?} }})),"
            ));
            continue;
        };
        let rust_name = type_name.to_upper_camel_case();
        let message_id = row.message_id;
        emitter.line(format_args!(
            "            {message_id} => Some(crate::decode::<{rust_name}>(body).map(|message| Message::{rust_name}(Box::new(message)))),"
        ));
    }
    emitter.line(
        "            _ => None,
        }
    }",
    );
}

fn render_embedded_decoders(set: &RenderedSet<'_>, emitter: &mut Emitter) {
    for embedded in &EMBEDDED_MESSAGES {
        let EmbeddedMessage {
            decoder_function,
            message_type,
            bytes_field,
            embedded_type,
        } = embedded;
        if !set.types.contains_key(*message_type) || !set.types.contains_key(*embedded_type) {
            continue;
        }
        let message_rust_name = message_type.to_upper_camel_case();
        let embedded_rust_name = embedded_type.to_upper_camel_case();
        let field_rust_name = bytes_field.to_snake_case();
        emitter.line(format_args!(
            "
    /// Decodes the bytes a `{message_type}` carries in `{bytes_field}`. Valve's proto
    /// declares them as plain bytes; they hold a `{embedded_type}`.
    pub fn {decoder_function}(message: &{message_rust_name}) -> Result<{embedded_rust_name}, crate::DecodeError> {{
        crate::decode::<{embedded_rust_name}>(message.{field_rust_name}.as_deref().unwrap_or_default())
    }}"
        ));
    }
}

fn render_root(sets: &[RenderedSet<'_>], emitter: &mut Emitter) -> Result<(), CodegenError> {
    let first = &sets[0].module.module_name;
    render_set_enum(
        &SetEnum {
            type_name: "ProtoSet",
            set_noun: "Proto set",
            type_doc: format!(
                "/// A proto set: the protobuf definitions of one or more game versions. Each set
/// has a module (such as [`{first}`]) with Valve's types exactly as those versions
/// define them; types identical in several sets are the same Rust type."
            ),
            sha256_doc: "The proto descriptor bundle SHA-256; association identity is [`Self::message_catalog_sha256`].",
            modules: sets.iter().map(|set| set.module).collect(),
        },
        emitter,
    )?;
    render_proto_set_lookups(sets, emitter);
    render_engine_message_ids(sets, emitter)?;
    render_root_message(sets, emitter);
    Ok(())
}

fn render_proto_set_lookups(sets: &[RenderedSet<'_>], emitter: &mut Emitter) {
    emitter.line("impl ProtoSet {\n    pub fn message_catalog_sha256(self) -> soular_ids::Sha256 {\n        match self {");
    render_sha256_arms(
        sets.iter()
            .map(|set| (set.catalog_sha256, set.variant.clone())),
        emitter,
    );
    emitter.line("        }\n    }\n}");
    emitter.line(
        "
impl ProtoSet {
    pub fn message_table(self) -> &'static [MessageDescription] {
        match self {",
    );
    for set in sets {
        let variant = &set.variant;
        let name = &set.module.module_name;
        emitter.line(format_args!(
            "            Self::{variant} => {name}::MESSAGE_TABLE,"
        ));
    }
    emitter.line(
        "        }
    }

    pub fn describe_message(self, message_id: soular_ids::MessageId) -> Option<&'static MessageDescription> {
        let table = self.message_table();
        table
            .binary_search_by_key(&message_id, |description| description.message_id)
            .ok()
            .map(|position| &table[position])
    }

    /// All wire ids for this payload type, in ascending order.
    pub fn message_ids_by_type_name(self, type_name: &str) -> impl Iterator<Item = soular_ids::MessageId> + '_ {
        self.message_table()
            .iter()
            .filter(move |description| description.type_name == Some(type_name))
            .map(|description| description.message_id)
    }

    /// Decodes a packet message into this set's type for its id; `None` when the id
    /// has no message type in this set.
    pub fn decode_message(self, message_id: soular_ids::MessageId, body: &[u8]) -> Option<Result<Message, DecodeError>> {
        match self {",
    );
    for set in sets {
        let variant = &set.variant;
        let name = &set.module.module_name;
        emitter.line(format_args!(
            "            Self::{variant} => {name}::decode_message(message_id.0, body).map(|decoded| decoded.map(Message::{variant})),"
        ));
    }
    emitter.line(
        "        }
    }
}",
    );
}

fn render_engine_message_ids(
    sets: &[RenderedSet<'_>],
    emitter: &mut Emitter,
) -> Result<(), CodegenError> {
    for (value_name, constant_name) in ENGINE_MESSAGES {
        let message_id = |set: &RenderedSet<'_>| {
            set.rows
                .iter()
                .find(|row| row.value_name == value_name)
                .map(|row| row.message_id)
                .ok_or_else(|| ProtoRenderProblem::MissingEngineMessage {
                    value_name,
                    module_name: set.module.module_name.clone(),
                })
        };
        let first_message_id = message_id(&sets[0])?;
        for set in &sets[1..] {
            if message_id(set)? != first_message_id {
                return Err(ProtoRenderProblem::EngineMessageIdMismatch {
                    value_name,
                    first_module_name: sets[0].module.module_name.clone(),
                    second_module_name: set.module.module_name.clone(),
                }
                .into());
            }
        }
        emitter.line(format_args!(
            "pub const {constant_name}: soular_ids::MessageId = soular_ids::MessageId({first_message_id});"
        ));
    }
    Ok(())
}

fn render_root_message(sets: &[RenderedSet<'_>], emitter: &mut Emitter) {
    emitter.line(
        "
/// A decoded packet message, in the types of the proto set it was decoded with.
/// Convert it to a set's own `Message` with `TryFrom`, usually inside
/// [`with_proto_set!`](crate::with_proto_set).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = \"serde\", derive(serde::Serialize), serde(untagged))]
pub enum Message {",
    );
    for set in sets {
        let variant = &set.variant;
        let name = &set.module.module_name;
        emitter.line(format_args!("    {variant}({name}::Message),"));
    }
    emitter.line(
        "}

impl Message {
    /// Valve's name of the message type, such as `CCitadelUserMsg_HeroKilled`.
    pub fn type_name(&self) -> &'static str {
        match self {",
    );
    for set in sets {
        let variant = &set.variant;
        emitter.line(format_args!(
            "            Self::{variant}(message) => message.type_name(),"
        ));
    }
    emitter.line(
        "        }
    }

    pub fn proto_set(&self) -> ProtoSet {
        match self {",
    );
    for set in sets {
        let variant = &set.variant;
        emitter.line(format_args!(
            "            Self::{variant}(_) => ProtoSet::{variant},"
        ));
    }
    emitter.line(
        "        }
    }
}",
    );
}
