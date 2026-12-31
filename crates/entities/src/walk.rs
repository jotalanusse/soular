use crate::field_path::FieldPath;
use crate::layout::{Layout, LayoutId, Node, StorageCounts, selected_layout};
use crate::schema::Schema;
use crate::state::{ValueBlock, read_leaf};
use crate::value::FieldValue;

struct Walker<'walk, 'state> {
    schema: &'walk Schema,
    components: Vec<u16>,
    values: &'walk mut Vec<(FieldPath, FieldValue<'state>)>,
}

impl<'state> Walker<'_, 'state> {
    fn walk_layout(&mut self, layout: &Layout, state: &'state ValueBlock, position: StorageCounts) {
        for (field_index, node) in layout.nodes.iter().enumerate() {
            self.components.push(field_component(field_index));
            match node {
                Node::Words { .. } | Node::Blob { .. } => {
                    self.push_value(read_leaf(node, position, state));
                }
                Node::Pointer {
                    presence_word_index,
                    child_position,
                    child_layout,
                    alternative_layouts,
                    ..
                } => {
                    let presence = state
                        .words
                        .get(position.word_index(*presence_word_index))
                        .copied()
                        .unwrap_or_default();
                    self.walk_pointer(
                        state,
                        position + *child_position,
                        presence,
                        *child_layout,
                        alternative_layouts,
                    );
                }
                Node::FixedArray {
                    element_count,
                    position: array_position,
                    stride,
                    element,
                } => {
                    for element_index in 0..*element_count {
                        let element_position =
                            (position + *array_position).element(*stride, element_index);
                        self.with_component(element_index, |walker| {
                            walker.push_value(read_leaf(element, element_position, state));
                        });
                    }
                }
                Node::Vector {
                    vector_index,
                    element,
                    stride,
                } => {
                    if let Some(vector) = state.vectors.get(position.vector_index(*vector_index)) {
                        self.push_value(Some(FieldValue::ElementCount(vector.element_count)));
                        for element_index in 0..vector.element_count {
                            let element_position =
                                StorageCounts::element_at(*stride, element_index);
                            self.with_component(element_index, |walker| {
                                walker.push_value(read_leaf(
                                    element,
                                    element_position,
                                    &vector.elements,
                                ));
                            });
                        }
                    }
                }
                Node::StructVector {
                    vector_index,
                    element_layout: element_layout_id,
                } => {
                    if let Some(vector) = state.vectors.get(position.vector_index(*vector_index)) {
                        self.push_value(Some(FieldValue::ElementCount(vector.element_count)));
                        let element_layout = self.schema.layout(*element_layout_id);
                        for element_index in 0..vector.element_count {
                            let element_position = StorageCounts::element_at(
                                element_layout.storage_counts,
                                element_index,
                            );
                            self.with_component(element_index, |walker| {
                                walker.walk_layout(
                                    element_layout,
                                    &vector.elements,
                                    element_position,
                                );
                            });
                        }
                    }
                }
            }
            self.components.pop();
        }
    }

    fn walk_pointer(
        &mut self,
        state: &'state ValueBlock,
        child_position: StorageCounts,
        presence: u64,
        child_layout: LayoutId,
        alternative_layouts: &[LayoutId],
    ) {
        self.push_value(Some(FieldValue::Presence(presence != 0)));
        if let Some(selected) = selected_layout(child_layout, alternative_layouts, presence) {
            self.walk_layout(self.schema.layout(selected), state, child_position);
        }
    }

    fn with_component(&mut self, element_index: usize, walk: impl FnOnce(&mut Self)) {
        let Ok(component) = u16::try_from(element_index) else {
            return;
        };
        self.components.push(component);
        walk(self);
        self.components.pop();
    }

    fn push_value(&mut self, value: Option<FieldValue<'state>>) {
        if let (Some(path), Some(value)) = (FieldPath::new(&self.components), value) {
            self.values.push((path, value));
        }
    }
}

pub(crate) fn walk_values<'state>(
    schema: &Schema,
    layout: &Layout,
    state: &'state ValueBlock,
    values: &mut Vec<(FieldPath, FieldValue<'state>)>,
) {
    let mut walker = Walker {
        schema,
        components: Vec::new(),
        values,
    };
    walker.walk_layout(layout, state, StorageCounts::default());
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the layout builder refuses a layout of more than 65,536 fields"
)]
fn field_component(field_index: usize) -> u16 {
    debug_assert!(u16::try_from(field_index).is_ok());
    field_index as u16
}
