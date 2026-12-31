use soular_ids::ClassId;

use crate::error::SchemaError;
use crate::field_path::FieldPath;
use crate::layout::Node;

use super::types::{MAX_VARIANT_REQUIREMENTS, VariantRequirement};
use super::{Field, FieldKey, FieldKeyKind, FieldKind, Schema, SerializerId};

#[derive(Debug, Clone, Copy)]
enum Unresolved {
    Unknown,
    Ambiguous,
}

impl Schema {
    /// Names include send nodes and numeric array indices, such as `m_vecUpgrades.3`.
    /// Resolve once per schema and reuse the key for entity reads.
    pub fn field_key(&self, class_name: &str, field_name: &str) -> Result<FieldKey, SchemaError> {
        let class = self
            .class_by_name(class_name)
            .ok_or_else(|| SchemaError::UnknownClass {
                class_name: class_name.to_string(),
            })?;
        let unknown_field = || SchemaError::UnknownField {
            class_name: class_name.to_string(),
            field_name: field_name.to_string(),
        };
        let unresolved_field = |unresolved| match unresolved {
            Unresolved::Unknown => unknown_field(),
            Unresolved::Ambiguous => SchemaError::AmbiguousField {
                class_name: class_name.to_string(),
                field_name: field_name.to_string(),
            },
        };
        if let Some(Err(undecodable_field)) = self.class_layout(class.class_id) {
            return Err(SchemaError::UndecodableClass {
                class_name: class_name.to_string(),
                source: Box::new(undecodable_field.clone()),
            });
        }
        let serializer_id = class.serializer_id.ok_or_else(unknown_field)?;
        let mut components = Vec::new();
        let mut requirements = Vec::new();
        let kind = self
            .resolve_components(
                serializer_id,
                field_name,
                &mut components,
                &mut requirements,
            )
            .map_err(unresolved_field)?;
        let path = FieldPath::new(&components).ok_or_else(unknown_field)?;
        let variant_count = u8::try_from(requirements.len())
            .ok()
            .filter(|requirement_count| usize::from(*requirement_count) <= MAX_VARIANT_REQUIREMENTS)
            .ok_or_else(|| SchemaError::UnsupportedField {
                class_name: class_name.to_string(),
                field_name: field_name.to_string(),
            })?;
        let mut variants = [VariantRequirement::default(); MAX_VARIANT_REQUIREMENTS];
        variants[..requirements.len()].copy_from_slice(&requirements);
        Ok(FieldKey {
            class_id: class.class_id,
            path,
            kind,
            variants,
            variant_count,
        })
    }

    pub fn field_name(&self, class_id: ClassId, path: &FieldPath) -> Option<String> {
        let mut serializer_id = self.class(class_id)?.serializer_id?;
        let mut name_parts = Vec::new();
        let mut components = path.components().iter();
        while let Some(&field_index) = components.next() {
            let field = self
                .serializer(serializer_id)?
                .fields
                .get(usize::from(field_index))?;
            name_parts.push(field.full_name().to_owned());
            match field.kind {
                FieldKind::Value => break,
                FieldKind::Pointer {
                    serializer_id: nested_serializer_id,
                } => serializer_id = nested_serializer_id,
                FieldKind::FixedArray { .. } | FieldKind::Vector => {
                    if let Some(element_index) = components.next() {
                        name_parts.push(element_index.to_string());
                    }
                    break;
                }
                FieldKind::StructVector {
                    serializer_id: nested_serializer_id,
                } => {
                    let Some(element_index) = components.next() else {
                        break;
                    };
                    name_parts.push(element_index.to_string());
                    serializer_id = nested_serializer_id;
                }
            }
        }
        (components.next().is_none()).then(|| name_parts.join("."))
    }

    fn resolve_components(
        &self,
        serializer_id: SerializerId,
        field_name: &str,
        components: &mut Vec<u16>,
        requirements: &mut Vec<VariantRequirement>,
    ) -> Result<FieldKeyKind, Unresolved> {
        let serializer = self.serializer(serializer_id).ok_or(Unresolved::Unknown)?;
        let (field_index, field, rest) =
            find_field(&serializer.fields, field_name).ok_or(Unresolved::Unknown)?;
        components.push(u16::try_from(field_index).map_err(|_| Unresolved::Unknown)?);
        let layout_id = self.serializer_layouts[serializer_id.as_usize()]
            .as_ref()
            .map_err(|_| Unresolved::Unknown)?;
        let node = &self.layout(*layout_id).nodes[field_index];
        match (field.kind, rest) {
            (FieldKind::Value, None) => value_key_kind(node),
            (FieldKind::Pointer { .. }, None) => Ok(FieldKeyKind::Presence),
            (FieldKind::Vector | FieldKind::StructVector { .. }, None) => {
                Ok(FieldKeyKind::ElementCount)
            }
            (FieldKind::Pointer { serializer_id }, Some(rest)) => {
                self.resolve_pointer(serializer_id, field, rest, components, requirements)
            }
            (FieldKind::FixedArray { element_count }, Some(rest)) => {
                let element_index =
                    parse_element_index(rest, Some(element_count)).ok_or(Unresolved::Unknown)?;
                components.push(element_index);
                let Node::FixedArray {
                    element: element_node,
                    ..
                } = node
                else {
                    return Err(Unresolved::Unknown);
                };
                value_key_kind(element_node)
            }
            (FieldKind::Vector, Some(rest)) => {
                components.push(parse_element_index(rest, None).ok_or(Unresolved::Unknown)?);
                let Node::Vector {
                    element: element_node,
                    ..
                } = node
                else {
                    return Err(Unresolved::Unknown);
                };
                value_key_kind(element_node)
            }
            (FieldKind::StructVector { serializer_id }, Some(rest)) => {
                let (element_index, rest) = rest.split_once('.').ok_or(Unresolved::Unknown)?;
                components
                    .push(parse_element_index(element_index, None).ok_or(Unresolved::Unknown)?);
                self.resolve_components(serializer_id, rest, components, requirements)
            }
            (FieldKind::Value, Some(_)) | (FieldKind::FixedArray { .. }, None) => {
                Err(Unresolved::Unknown)
            }
        }
    }

    fn resolve_pointer(
        &self,
        serializer_id: SerializerId,
        field: &Field,
        rest: &str,
        components: &mut Vec<u16>,
        requirements: &mut Vec<VariantRequirement>,
    ) -> Result<FieldKeyKind, Unresolved> {
        let depth = components.len();
        let candidates: Vec<SerializerId> = std::iter::once(serializer_id)
            .chain(field.polymorphic_serializer_ids.iter().copied())
            .collect();
        let mut resolved: Option<(Vec<u16>, FieldKeyKind, Vec<VariantRequirement>)> = None;
        let mut presence_mask = 0_u64;
        let mut resolved_count = 0;
        for (candidate_index, candidate) in candidates.iter().enumerate() {
            let mut candidate_components = Vec::new();
            let mut candidate_requirements = Vec::new();
            let kind = match self.resolve_components(
                *candidate,
                rest,
                &mut candidate_components,
                &mut candidate_requirements,
            ) {
                Ok(kind) => kind,
                Err(Unresolved::Unknown) => continue,
                Err(Unresolved::Ambiguous) => return Err(Unresolved::Ambiguous),
            };
            match &resolved {
                Some((resolved_components, resolved_kind, resolved_requirements))
                    if *resolved_components != candidate_components
                        || *resolved_kind != kind
                        || *resolved_requirements != candidate_requirements =>
                {
                    return Err(Unresolved::Ambiguous);
                }
                Some(_) => {}
                None => {
                    resolved = Some((candidate_components, kind, candidate_requirements));
                }
            }
            presence_mask |= u32::try_from(candidate_index + 1)
                .ok()
                .and_then(|shift_bits| 1_u64.checked_shl(shift_bits))
                .ok_or(Unresolved::Unknown)?;
            resolved_count += 1;
        }
        let (resolved_components, kind, resolved_requirements) =
            resolved.ok_or(Unresolved::Unknown)?;
        if resolved_count < candidates.len() {
            requirements.push(VariantRequirement {
                depth: u8::try_from(depth - 1).map_err(|_| Unresolved::Unknown)?,
                presence_mask,
            });
        }
        components.extend(resolved_components);
        let candidate_depth = u8::try_from(depth).map_err(|_| Unresolved::Unknown)?;
        for requirement in resolved_requirements {
            requirements.push(VariantRequirement {
                depth: requirement
                    .depth
                    .checked_add(candidate_depth)
                    .ok_or(Unresolved::Unknown)?,
                ..requirement
            });
        }
        Ok(kind)
    }
}

fn find_field<'schema, 'name>(
    fields: &'schema [Field],
    field_name: &'name str,
) -> Option<(usize, &'schema Field, Option<&'name str>)> {
    fields.iter().enumerate().find_map(|(field_index, field)| {
        let full_name = field.full_name();
        if field_name == full_name {
            Some((field_index, field, None))
        } else {
            field_name
                .strip_prefix(full_name)
                .and_then(|rest| rest.strip_prefix('.'))
                .map(|rest| (field_index, field, Some(rest)))
        }
    })
}

fn value_key_kind(node: &Node) -> Result<FieldKeyKind, Unresolved> {
    match node {
        Node::Words { decoder, .. } | Node::Blob { decoder, .. } => {
            Ok(FieldKeyKind::Value(decoder.value_kind()))
        }
        Node::Pointer { .. }
        | Node::FixedArray { .. }
        | Node::Vector { .. }
        | Node::StructVector { .. } => Err(Unresolved::Unknown),
    }
}

fn parse_element_index(text: &str, element_count: Option<usize>) -> Option<u16> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let element_index: u16 = text.parse().ok()?;
    match element_count {
        Some(element_count) if usize::from(element_index) >= element_count => None,
        _ => Some(element_index),
    }
}
