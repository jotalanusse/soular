use crate::decoder::{CoordinateSettings, Decoder, Encoder, WireParameters, select_decoder};
use crate::error::{DecoderProblem, FieldProblem, SchemaLimitKind, UndecodableField};
use crate::field_path::FieldPath;
use crate::field_type::FieldType;
use crate::layout::{Layout, LayoutId, Node, StorageCounts};

use super::types::MAX_POLYMORPHIC_TYPES;
use super::{Field, FieldKind, QuantizedFloatAlias, Serializer, SerializerId};

const MAX_FIXED_ARRAY_ELEMENTS: usize = 1 << 16;
const MAX_STRUCT_VALUES: usize = 1 << 16;

pub(super) struct LayoutBuilder<'schema> {
    pub(super) serializers: &'schema [Serializer],
    pub(super) coordinate_settings: CoordinateSettings,
    pub(super) aliases: &'schema [QuantizedFloatAlias],
    pub(super) layouts: Vec<Layout>,
    pub(super) serializer_layouts: Vec<Option<Result<LayoutId, UndecodableField>>>,
}

impl LayoutBuilder<'_> {
    pub(super) fn serializer_layout(
        &mut self,
        serializer_id: SerializerId,
    ) -> Result<LayoutId, UndecodableField> {
        if let Some(built) = &self.serializer_layouts[serializer_id.as_usize()] {
            return built.clone();
        }
        let built = self.build(serializer_id);
        self.serializer_layouts[serializer_id.as_usize()] = Some(built.clone());
        built
    }

    fn build(&mut self, serializer_id: SerializerId) -> Result<LayoutId, UndecodableField> {
        let serializer = &self.serializers[serializer_id.as_usize()];
        let mut storage_counts = StorageCounts::default();
        let mut depth = 0;
        let mut nodes = Vec::with_capacity(serializer.fields.len());
        for field in &serializer.fields {
            let undecodable = |source: FieldProblem| UndecodableField {
                serializer_name: serializer.name.clone(),
                serializer_version: serializer.version,
                field_name: field.full_name().to_owned(),
                field_type: field.field_type.clone(),
                source,
            };
            if nodes.len() > usize::from(u16::MAX) {
                return Err(undecodable(FieldProblem::FieldCountOutOfRange));
            }
            let field_node = self.field_node(field, &mut storage_counts, &undecodable)?;
            if field_node.depth > FieldPath::MAX_DEPTH {
                return Err(undecodable(FieldProblem::NestingDepthOutOfRange {
                    depth: field_node.depth,
                }));
            }
            if storage_counts.value_count() > MAX_STRUCT_VALUES {
                return Err(undecodable(FieldProblem::LimitExceeded {
                    kind: SchemaLimitKind::StructValues,
                    value: storage_counts.value_count(),
                    limit: MAX_STRUCT_VALUES,
                }));
            }
            depth = depth.max(field_node.depth);
            nodes.push(field_node.node);
        }
        let layout_id = LayoutId::from_position(self.layouts.len());
        self.layouts.push(Layout {
            nodes,
            storage_counts,
            depth,
            serializer_id,
        });
        Ok(layout_id)
    }

    fn field_node(
        &mut self,
        field: &Field,
        storage_counts: &mut StorageCounts,
        undecodable: &impl Fn(FieldProblem) -> UndecodableField,
    ) -> Result<FieldNode, UndecodableField> {
        Ok(match field.kind {
            FieldKind::Value => FieldNode {
                node: Node::leaf(
                    self.select_field_decoder(field, &field.parsed_field_type)
                        .map_err(|problem| undecodable(problem.into()))?,
                    storage_counts,
                ),
                depth: 1,
            },
            FieldKind::FixedArray { element_count } => {
                self.fixed_array_node(field, element_count, storage_counts, undecodable)?
            }
            FieldKind::Pointer { serializer_id } => {
                self.pointer_node(field, serializer_id, storage_counts, undecodable)?
            }
            FieldKind::Vector => self.vector_node(field, storage_counts, undecodable)?,
            FieldKind::StructVector { serializer_id } => {
                self.struct_vector_node(serializer_id, storage_counts)?
            }
        })
    }

    fn fixed_array_node(
        &mut self,
        field: &Field,
        element_count: usize,
        storage_counts: &mut StorageCounts,
        undecodable: &impl Fn(FieldProblem) -> UndecodableField,
    ) -> Result<FieldNode, UndecodableField> {
        let field_type = &field.parsed_field_type;
        if element_count > MAX_FIXED_ARRAY_ELEMENTS {
            return Err(undecodable(FieldProblem::LimitExceeded {
                kind: SchemaLimitKind::FixedArrayElements,
                value: element_count,
                limit: MAX_FIXED_ARRAY_ELEMENTS,
            }));
        }
        let decoder = self
            .select_field_decoder(field, &field_type.without_element_count())
            .map_err(|problem| undecodable(problem.into()))?;
        let stride = Node::leaf_stride(decoder);
        let node = Node::FixedArray {
            element_count,
            position: *storage_counts,
            stride,
            element: Box::new(Node::leaf(decoder, &mut StorageCounts::default())),
        };
        *storage_counts = storage_counts.saturating_add(stride.saturating_mul(element_count));
        Ok(FieldNode { node, depth: 2 })
    }

    fn pointer_node(
        &mut self,
        field: &Field,
        serializer_id: SerializerId,
        storage_counts: &mut StorageCounts,
        undecodable: &impl Fn(FieldProblem) -> UndecodableField,
    ) -> Result<FieldNode, UndecodableField> {
        let polymorphic_type_count = field.polymorphic_serializer_ids.len();
        if polymorphic_type_count > MAX_POLYMORPHIC_TYPES {
            return Err(undecodable(FieldProblem::LimitExceeded {
                kind: SchemaLimitKind::PolymorphicTypes,
                value: polymorphic_type_count,
                limit: MAX_POLYMORPHIC_TYPES,
            }));
        }
        let child_layout = self.serializer_layout(serializer_id)?;
        let mut alternative_layouts = Vec::with_capacity(polymorphic_type_count);
        for alternative_id in &field.polymorphic_serializer_ids {
            alternative_layouts.push(self.serializer_layout(*alternative_id)?);
        }
        let presence_word_index = storage_counts.word_count;
        storage_counts.word_count += 1;
        let child_position = *storage_counts;
        let mut child_storage_counts = self.layouts[child_layout.as_usize()].storage_counts;
        let mut child_depth = self.layouts[child_layout.as_usize()].depth;
        for alternative_layout in &alternative_layouts {
            let alternative = &self.layouts[alternative_layout.as_usize()];
            child_storage_counts = child_storage_counts.max(alternative.storage_counts);
            child_depth = child_depth.max(alternative.depth);
        }
        *storage_counts = storage_counts.saturating_add(child_storage_counts);
        let node = Node::Pointer {
            presence_word_index,
            child_position,
            child_layout,
            alternative_layouts,
            child_storage_counts,
        };
        Ok(FieldNode {
            node,
            depth: 1 + child_depth,
        })
    }

    fn vector_node(
        &mut self,
        field: &Field,
        storage_counts: &mut StorageCounts,
        undecodable: &impl Fn(FieldProblem) -> UndecodableField,
    ) -> Result<FieldNode, UndecodableField> {
        let field_type = &field.parsed_field_type;
        let element_type = field_type
            .template_argument
            .as_deref()
            .cloned()
            .ok_or_else(|| undecodable(FieldProblem::MissingElementType))?;
        let decoder = self
            .select_field_decoder(field, &element_type)
            .map_err(|problem| undecodable(problem.into()))?;
        let mut stride = StorageCounts::default();
        let element = Box::new(Node::leaf(decoder, &mut stride));
        let vector_index = storage_counts.vector_count;
        storage_counts.vector_count += 1;
        let node = Node::Vector {
            vector_index,
            element,
            stride,
        };
        Ok(FieldNode { node, depth: 2 })
    }

    fn struct_vector_node(
        &mut self,
        serializer_id: SerializerId,
        storage_counts: &mut StorageCounts,
    ) -> Result<FieldNode, UndecodableField> {
        let element_layout = self.serializer_layout(serializer_id)?;
        let vector_index = storage_counts.vector_count;
        storage_counts.vector_count += 1;
        let node = Node::StructVector {
            vector_index,
            element_layout,
        };
        Ok(FieldNode {
            node,
            depth: 2 + self.layouts[element_layout.as_usize()].depth,
        })
    }

    fn select_field_decoder(
        &self,
        field: &Field,
        field_type: &FieldType,
    ) -> Result<Decoder, DecoderProblem> {
        let parameters = WireParameters {
            field_name: &field.name,
            encoder: field.encoder.as_deref().map(Encoder::from_name),
            encoding: field.encoding.clone(),
        };
        select_decoder(
            field_type,
            &parameters,
            self.coordinate_settings,
            self.aliases,
        )
    }
}

struct FieldNode {
    node: Node,
    depth: usize,
}
