use soular_bitstream::BitReader;

use crate::error::{EntityError, EntityLimitKind, FieldWriteProblem};
use crate::field_path::FieldPath;
use crate::layout::{Layout, Node, StorageCounts, selected_layout, written_layout};
use crate::schema::{FieldKey, Schema};
use crate::value::FieldValue;

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ValueBlock {
    pub(crate) words: Vec<u64>,
    pub(crate) blobs: Vec<Vec<u8>>,
    pub(crate) vectors: Vec<Vector>,
}

impl ValueBlock {
    pub(crate) fn with_storage_counts(storage_counts: StorageCounts) -> Self {
        Self {
            words: vec![0; storage_counts.word_count],
            blobs: vec![Vec::new(); storage_counts.blob_count],
            vectors: vec![Vector::default(); storage_counts.vector_count],
        }
    }

    pub(crate) fn value_count(&self) -> usize {
        self.words.len()
            + self.blobs.len()
            + self.vectors.len()
            + self
                .vectors
                .iter()
                .map(|vector| vector.elements.value_count())
                .sum::<usize>()
    }

    fn reset(
        &mut self,
        position: StorageCounts,
        storage_counts: StorageCounts,
        storage: &mut Storage,
    ) {
        self.words[position.word_count..position.word_count + storage_counts.word_count].fill(0);
        for blob in
            &mut self.blobs[position.blob_count..position.blob_count + storage_counts.blob_count]
        {
            blob.clear();
        }
        for vector in &mut self.vectors
            [position.vector_count..position.vector_count + storage_counts.vector_count]
        {
            storage.release(vector.elements.value_count());
            *vector = Vector::default();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Vector {
    pub(crate) element_count: usize,
    pub(crate) elements: ValueBlock,
}

impl Vector {
    fn resize(
        &mut self,
        element_count: usize,
        stride: StorageCounts,
        storage: &mut Storage,
    ) -> Result<(), FieldWriteProblem> {
        if element_count > self.element_count {
            storage
                .grow((element_count - self.element_count).saturating_mul(stride.value_count()))?;
        } else {
            let nested_value_count: usize = self.elements.vectors
                [element_count * stride.vector_count..]
                .iter()
                .map(|vector| vector.elements.value_count())
                .sum();
            storage.release(
                nested_value_count + (self.element_count - element_count) * stride.value_count(),
            );
        }
        self.element_count = element_count;
        self.elements
            .words
            .resize(element_count * stride.word_count, 0);
        self.elements
            .blobs
            .resize(element_count * stride.blob_count, Vec::new());
        self.elements
            .vectors
            .resize(element_count * stride.vector_count, Vector::default());
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Storage {
    pub(crate) max_vector_elements: usize,
    pub(crate) stored_value_count: usize,
    pub(crate) max_stored_values: usize,
}

impl Storage {
    pub(crate) fn new(max_vector_elements: usize, max_stored_values: usize) -> Self {
        Self {
            max_vector_elements,
            stored_value_count: 0,
            max_stored_values,
        }
    }

    pub(crate) fn grow(&mut self, value_count: usize) -> Result<(), StoredValuesExceeded> {
        let grown_value_count = self.stored_value_count.saturating_add(value_count);
        if grown_value_count > self.max_stored_values {
            return Err(StoredValuesExceeded {
                value: grown_value_count,
                limit: self.max_stored_values,
            });
        }
        self.stored_value_count = grown_value_count;
        Ok(())
    }

    pub(crate) fn release(&mut self, value_count: usize) {
        self.stored_value_count = self.stored_value_count.saturating_sub(value_count);
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct StoredValuesExceeded {
    value: usize,
    limit: usize,
}

impl From<StoredValuesExceeded> for FieldWriteProblem {
    fn from(exceeded: StoredValuesExceeded) -> Self {
        Self::LimitExceeded {
            kind: EntityLimitKind::StoredValues,
            value: exceeded.value,
            limit: exceeded.limit,
        }
    }
}

impl From<StoredValuesExceeded> for EntityError {
    fn from(exceeded: StoredValuesExceeded) -> Self {
        Self::LimitExceeded {
            kind: EntityLimitKind::StoredValues,
            value: exceeded.value,
            limit: exceeded.limit,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PointerTarget {
    presence_word_index: usize,
    child_position: StorageCounts,
    child_storage_counts: StorageCounts,
    alternative_count: usize,
}

pub(crate) fn write_value(
    schema: &Schema,
    root_layout: &Layout,
    state: &mut ValueBlock,
    path: &FieldPath,
    reader: &mut BitReader<'_>,
    storage: &mut Storage,
) -> Result<(), FieldWriteProblem> {
    let components = path.components();
    let mut layout = root_layout;
    let mut state = state;
    let mut position = StorageCounts::default();
    let mut depth = 0;
    loop {
        let node = layout
            .nodes
            .get(usize::from(components[depth]))
            .ok_or(FieldWriteProblem::UnknownField)?;
        let is_last = depth + 1 == components.len();
        match node {
            Node::Words { .. } | Node::Blob { .. } => {
                if !is_last {
                    return Err(FieldWriteProblem::PathPastValue);
                }
                return write_leaf(node, position, state, reader);
            }
            Node::Pointer {
                presence_word_index,
                child_position,
                child_layout,
                alternative_layouts,
                child_storage_counts,
            } => {
                if is_last {
                    let target = PointerTarget {
                        presence_word_index: position.word_index(*presence_word_index),
                        child_position: position + *child_position,
                        child_storage_counts: *child_storage_counts,
                        alternative_count: alternative_layouts.len(),
                    };
                    return write_presence(state, target, reader, storage);
                }
                let presence = state.words[position.word_index(*presence_word_index)];
                let selected = written_layout(*child_layout, alternative_layouts, presence)
                    .ok_or(FieldWriteProblem::UnknownField)?;
                position = position + *child_position;
                layout = schema.layout(selected);
                depth += 1;
            }
            Node::FixedArray {
                element_count,
                position: array_position,
                stride,
                element,
            } => {
                let element_index = array_element_index(&components[depth..], *element_count)?;
                return write_leaf(
                    element,
                    (position + *array_position).element(*stride, element_index),
                    state,
                    reader,
                );
            }
            Node::Vector {
                vector_index,
                element,
                stride,
            } => {
                let vector = &mut state.vectors[position.vector_index(*vector_index)];
                return write_vector_value(
                    vector,
                    &components[depth + 1..],
                    element,
                    *stride,
                    reader,
                    storage,
                );
            }
            Node::StructVector {
                vector_index,
                element_layout: element_layout_id,
            } => {
                let element_layout = schema.layout(*element_layout_id);
                let element_storage_counts = element_layout.storage_counts;
                let vector = &mut state.vectors[position.vector_index(*vector_index)];
                if is_last {
                    return write_element_count(vector, element_storage_counts, reader, storage);
                }
                let element_index = usize::from(components[depth + 1]);
                grow_to_hold(vector, element_index, element_storage_counts, storage)?;
                state = &mut vector.elements;
                position = StorageCounts::element_at(element_storage_counts, element_index);
                layout = element_layout;
                depth += 2;
                if depth >= components.len() {
                    return Err(FieldWriteProblem::PathEndsBeforeValue);
                }
            }
        }
    }
}

pub(crate) fn read_value<'state>(
    schema: &Schema,
    root_layout: &Layout,
    state: &'state ValueBlock,
    path: &FieldPath,
    key: Option<&FieldKey>,
) -> Option<FieldValue<'state>> {
    read_value_mode::<false, false>(schema, root_layout, state, path, key)
}

pub(crate) fn read_written_value<'state, const RAW_PRESENCE_SELECTOR: bool>(
    schema: &Schema,
    root_layout: &Layout,
    state: &'state ValueBlock,
    path: &FieldPath,
) -> Option<FieldValue<'state>> {
    read_value_mode::<RAW_PRESENCE_SELECTOR, true>(schema, root_layout, state, path, None)
}

pub(crate) fn read_leaf<'state>(
    node: &Node,
    position: StorageCounts,
    state: &'state ValueBlock,
) -> Option<FieldValue<'state>> {
    match node {
        Node::Words {
            decoder,
            first_word_index,
        } => {
            let words = state
                .words
                .get(position.word_range(*first_word_index, decoder.word_count()))?;
            FieldValue::from_words(decoder.value_kind(), words)
        }
        Node::Blob {
            decoder,
            blob_index,
        } => {
            let bytes = state.blobs.get(position.blob_index(*blob_index))?;
            FieldValue::from_blob(decoder.value_kind(), bytes)
        }
        Node::Pointer { .. }
        | Node::FixedArray { .. }
        | Node::Vector { .. }
        | Node::StructVector { .. } => None,
    }
}

pub(crate) fn is_same_value(left: &FieldValue<'_>, right: &FieldValue<'_>) -> bool {
    match (left, right) {
        (FieldValue::Float(left), FieldValue::Float(right)) => left.to_bits() == right.to_bits(),
        (FieldValue::Floats(left), FieldValue::Floats(right)) => {
            left.as_slice().len() == right.as_slice().len()
                && left
                    .as_slice()
                    .iter()
                    .zip(right.as_slice())
                    .all(|(left, right)| left.to_bits() == right.to_bits())
        }
        (left, right) => left == right,
    }
}

#[inline]
fn read_value_mode<'state, const RAW_PRESENCE_SELECTOR: bool, const USE_WRITTEN_LAYOUT: bool>(
    schema: &Schema,
    root_layout: &Layout,
    state: &'state ValueBlock,
    path: &FieldPath,
    key: Option<&FieldKey>,
) -> Option<FieldValue<'state>> {
    let components = path.components();
    let mut layout = root_layout;
    let mut state = state;
    let mut position = StorageCounts::default();
    let mut depth = 0;
    loop {
        let node = layout.nodes.get(usize::from(*components.get(depth)?))?;
        let is_last = depth + 1 == components.len();
        match node {
            Node::Words { .. } | Node::Blob { .. } => {
                return is_last.then(|| read_leaf(node, position, state)).flatten();
            }
            Node::Pointer {
                presence_word_index,
                child_position,
                child_layout,
                alternative_layouts,
                ..
            } => {
                let presence = *state.words.get(position.word_index(*presence_word_index))?;
                if is_last {
                    return Some(if RAW_PRESENCE_SELECTOR {
                        FieldValue::Unsigned(presence)
                    } else {
                        FieldValue::Presence(presence != 0)
                    });
                }
                let is_allowed = key.is_none_or(|key| {
                    key.variants().iter().all(|requirement| {
                        usize::from(requirement.depth) != depth
                            || requirement.presence_mask & (1 << presence.min(63)) != 0
                    })
                });
                if !is_allowed {
                    return None;
                }
                let selected = if USE_WRITTEN_LAYOUT {
                    written_layout(*child_layout, alternative_layouts, presence)
                } else {
                    selected_layout(*child_layout, alternative_layouts, presence)
                }?;
                position = position + *child_position;
                layout = schema.layout(selected);
                depth += 1;
            }
            Node::FixedArray {
                element_count,
                position: array_position,
                stride,
                element,
            } => {
                let element_index = usize::from(*components.get(depth + 1)?);
                if depth + 2 != components.len() || element_index >= *element_count {
                    return None;
                }
                return read_leaf(
                    element,
                    (position + *array_position).element(*stride, element_index),
                    state,
                );
            }
            Node::Vector {
                vector_index,
                element,
                stride,
            } => {
                let vector = state.vectors.get(position.vector_index(*vector_index))?;
                if is_last {
                    return Some(FieldValue::ElementCount(vector.element_count));
                }
                let element_index = usize::from(*components.get(depth + 1)?);
                if depth + 2 != components.len() || element_index >= vector.element_count {
                    return None;
                }
                return read_leaf(
                    element,
                    StorageCounts::element_at(*stride, element_index),
                    &vector.elements,
                );
            }
            Node::StructVector {
                vector_index,
                element_layout: element_layout_id,
            } => {
                let vector = state.vectors.get(position.vector_index(*vector_index))?;
                if is_last {
                    return Some(FieldValue::ElementCount(vector.element_count));
                }
                let element_index = usize::from(*components.get(depth + 1)?);
                if element_index >= vector.element_count {
                    return None;
                }
                let element_layout = schema.layout(*element_layout_id);
                state = &vector.elements;
                position = StorageCounts::element_at(element_layout.storage_counts, element_index);
                layout = element_layout;
                depth += 2;
            }
        }
    }
}

fn grow_to_hold(
    vector: &mut Vector,
    element_index: usize,
    stride: StorageCounts,
    storage: &mut Storage,
) -> Result<(), FieldWriteProblem> {
    if element_index < vector.element_count {
        return Ok(());
    }
    if element_index >= storage.max_vector_elements {
        return Err(FieldWriteProblem::LimitExceeded {
            kind: EntityLimitKind::VectorElements,
            value: element_index + 1,
            limit: storage.max_vector_elements,
        });
    }
    vector.resize(element_index + 1, stride, storage)
}

#[inline]
fn array_element_index(
    components: &[u16],
    element_count: usize,
) -> Result<usize, FieldWriteProblem> {
    let [_, element_index] = components else {
        return Err(if components.len() < 2 {
            FieldWriteProblem::PathEndsBeforeValue
        } else {
            FieldWriteProblem::PathPastValue
        });
    };
    let element_index = usize::from(*element_index);
    if element_index >= element_count {
        return Err(FieldWriteProblem::ElementIndexPastEnd {
            element_index,
            element_count,
        });
    }
    Ok(element_index)
}

fn write_presence(
    state: &mut ValueBlock,
    target: PointerTarget,
    reader: &mut BitReader<'_>,
    storage: &mut Storage,
) -> Result<(), FieldWriteProblem> {
    let is_present = reader.read_bit()?;
    if target.alternative_count == 0 {
        state.words[target.presence_word_index] = u64::from(is_present);
        if !is_present {
            state.reset(target.child_position, target.child_storage_counts, storage);
        }
        return Ok(());
    }
    let presence = if is_present {
        let selected = reader.read_ubitvar()?;
        if selected as usize > target.alternative_count {
            return Err(FieldWriteProblem::UnknownField);
        }
        u64::from(selected) + 1
    } else {
        0
    };
    if state.words[target.presence_word_index] != presence {
        state.reset(target.child_position, target.child_storage_counts, storage);
    }
    state.words[target.presence_word_index] = presence;
    Ok(())
}

fn write_vector_value(
    vector: &mut Vector,
    element_components: &[u16],
    element: &Node,
    stride: StorageCounts,
    reader: &mut BitReader<'_>,
    storage: &mut Storage,
) -> Result<(), FieldWriteProblem> {
    let [element_component, rest @ ..] = element_components else {
        return write_element_count(vector, stride, reader, storage);
    };
    if !rest.is_empty() {
        return Err(FieldWriteProblem::PathPastValue);
    }
    let element_index = usize::from(*element_component);
    grow_to_hold(vector, element_index, stride, storage)?;
    write_leaf(
        element,
        StorageCounts::element_at(stride, element_index),
        &mut vector.elements,
        reader,
    )
}

fn write_element_count(
    vector: &mut Vector,
    stride: StorageCounts,
    reader: &mut BitReader<'_>,
    storage: &mut Storage,
) -> Result<(), FieldWriteProblem> {
    let element_count = reader.read_uvarint32()? as usize;
    if element_count > storage.max_vector_elements {
        return Err(FieldWriteProblem::LimitExceeded {
            kind: EntityLimitKind::VectorElements,
            value: element_count,
            limit: storage.max_vector_elements,
        });
    }
    vector.resize(element_count, stride, storage)
}

fn write_leaf(
    node: &Node,
    position: StorageCounts,
    state: &mut ValueBlock,
    reader: &mut BitReader<'_>,
) -> Result<(), FieldWriteProblem> {
    match node {
        Node::Words {
            decoder,
            first_word_index,
        } => {
            let words =
                &mut state.words[position.word_range(*first_word_index, decoder.word_count())];
            decoder.read(reader, words, &mut Vec::new())?;
        }
        Node::Blob {
            decoder,
            blob_index,
        } => {
            decoder.read(
                reader,
                &mut [],
                &mut state.blobs[position.blob_index(*blob_index)],
            )?;
        }
        Node::Pointer { .. }
        | Node::FixedArray { .. }
        | Node::Vector { .. }
        | Node::StructVector { .. } => {
            return Err(FieldWriteProblem::UnknownField);
        }
    }
    Ok(())
}
