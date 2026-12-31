use crate::layout::{Layout, Node, StorageCounts};
use crate::schema::{Schema, SerializerId};
use crate::state::ValueBlock;
use crate::value::{ValueKind, float_from_word};

/// Counts words, blobs and vectors preceding a storage position.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct StoragePosition {
    pub word_index: u32,
    pub blob_index: u32,
    pub vector_index: u32,
}

impl StoragePosition {
    pub const fn new(word_index: u32, blob_index: u32, vector_index: u32) -> Self {
        Self {
            word_index,
            blob_index,
            vector_index,
        }
    }

    fn from_counts(storage_counts: StorageCounts) -> Self {
        Self {
            word_index: to_u32(storage_counts.word_count),
            blob_index: to_u32(storage_counts.blob_count),
            vector_index: to_u32(storage_counts.vector_count),
        }
    }

    fn to_counts(self) -> StorageCounts {
        StorageCounts {
            word_count: self.word_index as usize,
            blob_count: self.blob_index as usize,
            vector_count: self.vector_index as usize,
        }
    }
}

/// Out-of-range reads return zero, empty or absent values.
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct ValueCursor<'entities> {
    block: &'entities ValueBlock,
    position: StorageCounts,
}

impl<'entities> ValueCursor<'entities> {
    pub(crate) fn new(block: &'entities ValueBlock) -> Self {
        Self {
            block,
            position: StorageCounts::default(),
        }
    }

    #[inline]
    pub fn word(self, word_index: u32) -> u64 {
        self.block
            .words
            .get(self.position.word_index(word_index as usize))
            .copied()
            .unwrap_or_default()
    }

    #[inline]
    pub fn float(self, word_index: u32) -> f32 {
        float_from_word(self.word(word_index))
    }

    #[inline]
    pub fn floats<const COUNT: usize>(self, word_index: u32) -> [f32; COUNT] {
        let mut floats = [0.0; COUNT];
        for (element_index, float) in (0_u32..).zip(floats.iter_mut()) {
            *float = self.float(word_index + element_index);
        }
        floats
    }

    #[inline]
    pub fn blob(self, blob_index: u32) -> &'entities [u8] {
        self.block
            .blobs
            .get(self.position.blob_index(blob_index as usize))
            .map_or(&[], Vec::as_slice)
    }

    #[must_use]
    #[inline]
    pub fn at(self, field_position: StoragePosition) -> Self {
        Self {
            block: self.block,
            position: self.position + field_position.to_counts(),
        }
    }

    #[must_use]
    #[inline]
    pub fn array_element(
        self,
        array_position: StoragePosition,
        stride: StoragePosition,
        element_index: usize,
    ) -> Self {
        Self {
            block: self.block,
            position: (self.position + array_position.to_counts())
                .element(stride.to_counts(), element_index),
        }
    }

    #[inline]
    pub fn element_count(self, vector_index: u32) -> usize {
        self.block
            .vectors
            .get(self.position.vector_index(vector_index as usize))
            .map_or(0, |vector| vector.element_count)
    }

    #[inline]
    pub fn vector_element(
        self,
        vector_index: u32,
        stride: StoragePosition,
        element_index: usize,
    ) -> Option<Self> {
        let vector = self
            .block
            .vectors
            .get(self.position.vector_index(vector_index as usize))?;
        (element_index < vector.element_count).then(|| Self {
            block: &vector.elements,
            position: StorageCounts::element_at(stride.to_counts(), element_index),
        })
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub enum FieldStorage {
    Words {
        kind: ValueKind,
        word_index: u32,
        word_count: u32,
    },
    Blob {
        kind: ValueKind,
        blob_index: u32,
    },
    /// Presence word: 0 means absent, 1 selects `serializer_id`, and `2 + n`
    /// selects `alternative_serializer_ids[n]`.
    Struct {
        presence_word_index: u32,
        position: StoragePosition,
        serializer_id: SerializerId,
        alternative_serializer_ids: Vec<SerializerId>,
    },
    FixedArray {
        element_count: u32,
        position: StoragePosition,
        stride: StoragePosition,
        element: Box<FieldStorage>,
    },
    Vector {
        vector_index: u32,
        stride: StoragePosition,
        element: Box<FieldStorage>,
    },
    StructVector {
        vector_index: u32,
        stride: StoragePosition,
        serializer_id: SerializerId,
    },
}

impl FieldStorage {
    fn from_node(node: &Node, schema: &Schema) -> Self {
        match node {
            Node::Words {
                decoder,
                first_word_index,
            } => Self::Words {
                kind: decoder.value_kind(),
                word_index: to_u32(*first_word_index),
                word_count: to_u32(decoder.word_count()),
            },
            Node::Blob {
                decoder,
                blob_index,
            } => Self::Blob {
                kind: decoder.value_kind(),
                blob_index: to_u32(*blob_index),
            },
            Node::Pointer {
                presence_word_index,
                child_position,
                child_layout,
                alternative_layouts,
                ..
            } => Self::Struct {
                presence_word_index: to_u32(*presence_word_index),
                position: StoragePosition::from_counts(*child_position),
                serializer_id: schema.layout(*child_layout).serializer_id,
                alternative_serializer_ids: alternative_layouts
                    .iter()
                    .map(|layout_id| schema.layout(*layout_id).serializer_id)
                    .collect(),
            },
            Node::FixedArray {
                element_count,
                position,
                stride,
                element,
            } => Self::FixedArray {
                element_count: to_u32(*element_count),
                position: StoragePosition::from_counts(*position),
                stride: StoragePosition::from_counts(*stride),
                element: Box::new(Self::from_node(element, schema)),
            },
            Node::Vector {
                vector_index,
                element,
                stride,
            } => Self::Vector {
                vector_index: to_u32(*vector_index),
                stride: StoragePosition::from_counts(*stride),
                element: Box::new(Self::from_node(element, schema)),
            },
            Node::StructVector {
                vector_index,
                element_layout,
            } => Self::StructVector {
                vector_index: to_u32(*vector_index),
                stride: StoragePosition::from_counts(schema.layout(*element_layout).storage_counts),
                serializer_id: schema.layout(*element_layout).serializer_id,
            },
        }
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct SerializerStorage {
    /// In serializer field order.
    pub fields: Vec<FieldStorage>,
    pub size: StoragePosition,
}

impl SerializerStorage {
    pub(crate) fn from_layout(layout: &Layout, schema: &Schema) -> Self {
        Self {
            fields: layout
                .nodes
                .iter()
                .map(|node| FieldStorage::from_node(node, schema))
                .collect(),
            size: StoragePosition::from_counts(layout.storage_counts),
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the layout builder bounds a layout to 65,536 values"
)]
fn to_u32(value: usize) -> u32 {
    debug_assert!(u32::try_from(value).is_ok());
    value as u32
}
