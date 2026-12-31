use std::collections::BTreeMap;

use heck::{ToSnakeCase, ToUpperCamelCase};
use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{
    DescriptorProto, EnumDescriptorProto, EnumValueDescriptorProto, FieldDescriptorProto,
    FileDescriptorSet, MessageOptions,
};
use soular_definitions::{Emitter, MAX_FIELD_NUMBER};

use crate::type_render::rust_identifier;
use crate::{CodegenError, ProtoRenderProblem};

use super::{RenderedSet, package_of};

struct Message<'descriptor> {
    descriptor: &'descriptor DescriptorProto,
    full_name: String,
    name: String,
    rust_path: String,
    has_required_fields: bool,
}

struct Registry<'descriptor> {
    messages: Vec<Message<'descriptor>>,
    message_indices: BTreeMap<String, usize>,
    enums: Vec<&'descriptor EnumDescriptorProto>,
    enum_indices: BTreeMap<String, usize>,
}

impl<'descriptor> Registry<'descriptor> {
    fn new(descriptors: &'descriptor FileDescriptorSet, sets: &[RenderedSet<'_>]) -> Self {
        let mut first_modules = BTreeMap::new();
        for set in sets {
            for hash in set.hashes.values() {
                first_modules
                    .entry(package_of(hash))
                    .or_insert(&set.module.module_name);
            }
        }
        let mut registry = Self {
            messages: Vec::new(),
            message_indices: BTreeMap::new(),
            enums: Vec::new(),
            enum_indices: BTreeMap::new(),
        };
        for file in &descriptors.file {
            let prefix = format!(".{}", file.package());
            for enumeration in &file.enum_type {
                registry.add_enum(&prefix, enumeration);
            }
            let rust_prefix = format!("crate::{}", first_modules[file.package()]);
            for message in &file.message_type {
                registry.add_message(&prefix, "", &rust_prefix, message);
            }
        }
        registry.mark_required_descendants();
        registry
    }

    fn add_enum(&mut self, prefix: &str, descriptor: &'descriptor EnumDescriptorProto) {
        self.enum_indices
            .insert(format!("{prefix}.{}", descriptor.name()), self.enums.len());
        self.enums.push(descriptor);
    }

    fn add_message(
        &mut self,
        prefix: &str,
        parent_name: &str,
        rust_prefix: &str,
        descriptor: &'descriptor DescriptorProto,
    ) {
        let full_name = format!("{prefix}.{}", descriptor.name());
        let name = if parent_name.is_empty() {
            descriptor.name().to_owned()
        } else {
            format!("{parent_name}.{}", descriptor.name())
        };
        let rust_path = format!(
            "{rust_prefix}::{}",
            rust_identifier(&descriptor.name().to_upper_camel_case())
        );
        self.message_indices
            .insert(full_name.clone(), self.messages.len());
        self.messages.push(Message {
            descriptor,
            full_name: full_name.clone(),
            name: name.clone(),
            rust_path,
            has_required_fields: descriptor
                .field
                .iter()
                .any(|field| field.label() == Label::Required),
        });
        for enumeration in &descriptor.enum_type {
            self.add_enum(&full_name, enumeration);
        }
        let rust_prefix = format!(
            "{rust_prefix}::{}",
            rust_identifier(&descriptor.name().to_snake_case())
        );
        for child in &descriptor.nested_type {
            self.add_message(&full_name, &name, &rust_prefix, child);
        }
    }

    fn mark_required_descendants(&mut self) {
        loop {
            let mut changed = false;
            for index in 0..self.messages.len() {
                if self.messages[index].has_required_fields {
                    continue;
                }
                let has_required_fields =
                    self.messages[index].descriptor.field.iter().any(|field| {
                        self.message_indices
                            .get(field.type_name())
                            .is_some_and(|child| self.messages[*child].has_required_fields)
                    });
                if has_required_fields {
                    self.messages[index].has_required_fields = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn field_kind(
        &self,
        message: &Message<'_>,
        field: &FieldDescriptorProto,
    ) -> Result<String, CodegenError> {
        let reference = |indices: &BTreeMap<String, usize>| {
            indices.get(field.type_name()).copied().ok_or_else(|| {
                CodegenError::from(ProtoRenderProblem::UnknownReference {
                    reference: field.type_name().to_owned(),
                })
            })
        };
        let kind = match field.r#type {
            Some(number) => Type::try_from(number).map_err(|_| invalid_field(message, field))?,
            None if self.message_indices.contains_key(field.type_name()) => Type::Message,
            None if self.enum_indices.contains_key(field.type_name()) => Type::Enum,
            None => return Err(invalid_field(message, field)),
        };
        let scalar = match kind {
            Type::Double => "Double",
            Type::Float => "Float",
            Type::Int64 => "Int64",
            Type::Uint64 => "Uint64",
            Type::Int32 => "Int32",
            Type::Fixed64 => "Fixed64",
            Type::Fixed32 => "Fixed32",
            Type::Bool => "Bool",
            Type::String => "String",
            Type::Group => {
                let index = reference(&self.message_indices)?;
                return Ok(format!("ProtobufFieldKind::Group(&MESSAGE_LAYOUT_{index})"));
            }
            Type::Message => {
                let index = reference(&self.message_indices)?;
                return Ok(format!(
                    "ProtobufFieldKind::Message(&MESSAGE_LAYOUT_{index})"
                ));
            }
            Type::Bytes => "Bytes",
            Type::Uint32 => "Uint32",
            Type::Enum => {
                let index = reference(&self.enum_indices)?;
                return Ok(format!("ProtobufFieldKind::Enum(&ENUM_LAYOUT_{index})"));
            }
            Type::Sfixed32 => "Sfixed32",
            Type::Sfixed64 => "Sfixed64",
            Type::Sint32 => "Sint32",
            Type::Sint64 => "Sint64",
        };
        Ok(format!("ProtobufFieldKind::{scalar}"))
    }
}

pub(super) fn render(
    descriptors: &FileDescriptorSet,
    sets: &[RenderedSet<'_>],
) -> Result<String, CodegenError> {
    let registry = Registry::new(descriptors, sets);
    let mut emitter = Emitter::default();
    emitter.line(
        "mod message_support {
    #[cfg(feature = \"observe\")]
    use crate::observation::AsValue;
    #[cfg(feature = \"observe\")]
    use crate::{FieldObservation, FieldObserver, ValueRef};
    use crate::{
        FieldCardinality, FieldLayout, MessageFields,
        MessageLayout, MessageType, ProtobufFieldKind, ProtobufMessage,
    };",
    );
    for (index, enumeration) in registry.enums.iter().enumerate() {
        if !registry.messages.iter().any(|message| {
            message
                .descriptor
                .field
                .iter()
                .any(|field| registry.enum_indices.get(field.type_name()) == Some(&index))
        }) {
            continue;
        }
        let values: Vec<_> = enumeration
            .value
            .iter()
            .map(EnumValueDescriptorProto::number)
            .collect();
        emitter.line(format_args!(
            "    static ENUM_LAYOUT_{index}: crate::EnumLayout = crate::EnumLayout {{ values: &{values:?}, is_closed: true }};"
        ));
    }
    for (index, message) in registry.messages.iter().enumerate() {
        render_layout(&registry, index, message, &mut emitter)?;
    }
    for (index, message) in registry.messages.iter().enumerate() {
        if !message
            .descriptor
            .options
            .as_ref()
            .is_some_and(MessageOptions::map_entry)
        {
            render_message_fields(index, message, &mut emitter)?;
        }
    }
    for (set_index, set) in sets.iter().enumerate() {
        render_registry(&registry, set_index, set, &mut emitter);
        let variants: Vec<_> = set
            .rows
            .iter()
            .filter_map(|row| row.type_name.as_ref())
            .map(|name| name.to_upper_camel_case())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        render_delegation(
            &format!("crate::{}::Message", set.module.module_name),
            &variants,
            "message.as_ref()",
            &mut emitter,
        );
    }
    let variants: Vec<_> = sets.iter().map(|set| set.variant.clone()).collect();
    render_delegation("crate::Message", &variants, "message", &mut emitter);
    emitter.line("}");
    render_registry_accessors(sets, &mut emitter);
    Ok(emitter.into_string())
}

fn sorted_fields<'descriptor>(
    message: &Message<'descriptor>,
) -> Vec<&'descriptor FieldDescriptorProto> {
    let mut fields: Vec<_> = message.descriptor.field.iter().collect();
    fields.sort_by_key(|field| field.number());
    fields
}

fn invalid_field(message: &Message<'_>, field: &FieldDescriptorProto) -> CodegenError {
    ProtoRenderProblem::InvalidMessageField {
        message_name: message.name.clone(),
        field_number: field.number(),
    }
    .into()
}

fn render_layout(
    registry: &Registry<'_>,
    index: usize,
    message: &Message<'_>,
    emitter: &mut Emitter,
) -> Result<(), CodegenError> {
    let is_map_entry = message
        .descriptor
        .options
        .as_ref()
        .is_some_and(MessageOptions::map_entry);
    emitter.line(format_args!(
        "    static MESSAGE_LAYOUT_{index}: MessageLayout = MessageLayout {{ name: {:?}, is_map_entry: {is_map_entry}, has_required_fields: {}, fields: &[",
        message.name, message.has_required_fields
    ));
    let mut previous_number = 0;
    for field in sorted_fields(message) {
        if field.number() <= previous_number
            || field.number() > MAX_FIELD_NUMBER
            || field.name().is_empty()
        {
            return Err(invalid_field(message, field));
        }
        previous_number = field.number();
        let label = field
            .label
            .map_or(Ok(Label::Optional), Label::try_from)
            .map_err(|_| invalid_field(message, field))?;
        let cardinality = match label {
            Label::Optional => "Optional",
            Label::Required => "Required",
            Label::Repeated => "Repeated",
        };
        let layout = format!(
            "FieldLayout::new({}, {:?}, {}, FieldCardinality::{cardinality})",
            field.number(),
            field.name(),
            registry.field_kind(message, field)?
        );
        match field.oneof_index {
            Some(group)
                if label == Label::Optional
                    && usize::try_from(group)
                        .is_ok_and(|group| group < message.descriptor.oneof_decl.len()) =>
            {
                emitter.line(format_args!(
                    "        FieldLayout {{ oneof_index: Some({group}), ..{layout} }},"
                ));
            }
            Some(_) => return Err(invalid_field(message, field)),
            None => emitter.line(format_args!("        {layout},")),
        }
    }
    emitter.line("    ] };");
    Ok(())
}

fn render_message_fields(
    index: usize,
    message: &Message<'_>,
    emitter: &mut Emitter,
) -> Result<(), CodegenError> {
    let rust_path = &message.rust_path;
    let observer = if message.descriptor.field.is_empty() {
        "_observer"
    } else {
        "observer"
    };
    emitter.line(format_args!(
        "    #[cfg(feature = \"observe\")]
    impl AsValue for {rust_path} {{
        fn as_value(&self) -> ValueRef<'_> {{ ValueRef::Message(self) }}
    }}
    impl ProtobufMessage for {rust_path} {{
        fn message_layout() -> &'static MessageLayout {{ &MESSAGE_LAYOUT_{index} }}
        #[cfg(feature = \"observe\")]
        fn observe_fields(&self, {observer}: &mut dyn FieldObserver) {{"
    ));
    for (field_index, field) in sorted_fields(message).iter().enumerate() {
        render_observation(index, field_index, message, field, emitter)?;
    }
    emitter.line("        }");
    emitter.line("    }");
    Ok(())
}

fn render_observation(
    message_index: usize,
    field_index: usize,
    message: &Message<'_>,
    field: &FieldDescriptorProto,
    emitter: &mut Emitter,
) -> Result<(), CodegenError> {
    let name = rust_identifier(&field.name().to_snake_case());
    if let Some(group) = field.oneof_index {
        return render_oneof_observation(
            message_index,
            field_index,
            message,
            field,
            group,
            emitter,
        );
    }
    let value = match field.label() {
        Label::Optional => format!("FieldObservation::optional(self.{name}.as_ref())"),
        Label::Required => format!("FieldObservation::Present(AsValue::as_value(&self.{name}))"),
        Label::Repeated => {
            let map_entry = message.descriptor.nested_type.iter().any(|nested| {
                nested
                    .options
                    .as_ref()
                    .is_some_and(MessageOptions::map_entry)
                    && field.type_name() == format!("{}.{}", message.full_name, nested.name())
            });
            let kind = if map_entry { "Map" } else { "Repeated" };
            format!("FieldObservation::{kind}(&self.{name})")
        }
    };
    emitter.line(format_args!(
        "            observer.observe(&MESSAGE_LAYOUT_{message_index}.fields[{field_index}], {value});"
    ));
    Ok(())
}

fn render_oneof_observation(
    message_index: usize,
    field_index: usize,
    message: &Message<'_>,
    field: &FieldDescriptorProto,
    group: i32,
    emitter: &mut Emitter,
) -> Result<(), CodegenError> {
    let group = usize::try_from(group).map_err(|_| invalid_field(message, field))?;
    let declaration = message
        .descriptor
        .oneof_decl
        .get(group)
        .ok_or_else(|| invalid_field(message, field))?;
    let group_name = rust_identifier(&declaration.name().to_snake_case());
    let own_module = rust_identifier(&message.descriptor.name().to_snake_case());
    let parent_path = message
        .rust_path
        .rsplit_once("::")
        .map_or("", |(parent, _)| parent);
    let enum_path = format!(
        "{parent_path}::{own_module}::{}",
        rust_identifier(&declaration.name().to_upper_camel_case())
    );
    let variant = rust_identifier(&field.name().to_upper_camel_case());
    emitter.line(format_args!(
        "            let value = match self.{group_name}.as_ref() {{
                Some({enum_path}::{variant}(value)) => FieldObservation::Present(AsValue::as_value(value)),"
    ));
    let others = message
        .descriptor
        .field
        .iter()
        .filter(|candidate| {
            candidate.oneof_index == field.oneof_index && candidate.number() != field.number()
        })
        .map(|candidate| {
            format!(
                "{enum_path}::{}(_)",
                rust_identifier(&candidate.name().to_upper_camel_case())
            )
        })
        .collect::<Vec<_>>();
    let alternatives = if others.is_empty() {
        "None".to_owned()
    } else {
        format!("None | Some({})", others.join(" | "))
    };
    emitter.line(format_args!(
        "                {alternatives} => FieldObservation::Absent,"
    ));
    emitter.line("            };");
    emitter.line(format_args!(
        "            observer.observe(&MESSAGE_LAYOUT_{message_index}.fields[{field_index}], value);"
    ));
    Ok(())
}

fn render_registry(
    registry: &Registry<'_>,
    set_index: usize,
    set: &RenderedSet<'_>,
    emitter: &mut Emitter,
) {
    let prefixes: Vec<_> = set
        .hashes
        .values()
        .map(|hash| format!(".soular_shared.h{hash}."))
        .collect();
    let mut messages: Vec<_> = registry
        .messages
        .iter()
        .enumerate()
        .filter(|(_, message)| {
            prefixes
                .iter()
                .any(|prefix| message.full_name.starts_with(prefix))
        })
        .collect();
    messages.sort_by(|(_, first), (_, second)| first.name.cmp(&second.name));
    emitter.line(format_args!(
        "    pub(super) static MESSAGE_LAYOUTS_{set_index}: &[&MessageLayout] = &["
    ));
    for (index, _) in &messages {
        emitter.line(format_args!("        &MESSAGE_LAYOUT_{index},"));
    }
    emitter.line("    ];");
    emitter.line(format_args!(
        "    pub(super) static MESSAGE_TYPES_{set_index}: &[MessageType] = &["
    ));
    for (index, message) in &messages {
        if !message
            .descriptor
            .options
            .as_ref()
            .is_some_and(MessageOptions::map_entry)
        {
            emitter.line(format_args!(
                "        MessageType {{ layout: &MESSAGE_LAYOUT_{index}, decode_message: crate::decode::decode_type::<{}> }},",
                message.rust_path
            ));
        }
    }
    emitter.line("    ];");
}

fn render_registry_accessors(sets: &[RenderedSet<'_>], emitter: &mut Emitter) {
    emitter.line(
        "impl ProtoSet {
    /// Every message declaration, including virtual map-entry layouts.
    pub fn message_layouts(self) -> &'static [&'static MessageLayout] {
        match self {",
    );
    for (index, set) in sets.iter().enumerate() {
        emitter.line(format_args!(
            "            Self::{} => message_support::MESSAGE_LAYOUTS_{index},",
            set.variant
        ));
    }
    emitter.line(
        "        }
    }
    /// Concrete generated types; virtual map entries have layouts but no Rust type.
    pub fn message_types(self) -> &'static [MessageType] {
        match self {",
    );
    for (index, set) in sets.iter().enumerate() {
        emitter.line(format_args!(
            "            Self::{} => message_support::MESSAGE_TYPES_{index},",
            set.variant
        ));
    }
    emitter.line(
        "        }
    }
    pub fn message_type(self, type_name: &str) -> Option<&'static MessageType> {
        self.message_types().iter().find(|message_type| message_type.layout.name == type_name)
    }
}",
    );
}

fn render_delegation(rust_path: &str, variants: &[String], receiver: &str, emitter: &mut Emitter) {
    emitter.line(format_args!(
        "    impl MessageFields for {rust_path} {{
        fn layout(&self) -> &'static MessageLayout {{
            match self {{"
    ));
    for variant in variants {
        emitter.line(format_args!(
            "                Self::{variant}(message) => MessageFields::layout({receiver}),"
        ));
    }
    emitter.line(
        "            }
        }
        #[cfg(feature = \"observe\")]
        fn observe_fields(&self, observer: &mut dyn FieldObserver) {
            match self {",
    );
    for variant in variants {
        emitter.line(format_args!(
            "                Self::{variant}(message) => MessageFields::observe_fields({receiver}, observer),"
        ));
    }
    emitter.line("            }\n        }\n    }");
}
