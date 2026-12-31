use std::ops::{Add, Mul, Range};

use crate::decoder::Decoder;
use crate::schema::SerializerId;
use crate::usize_from_u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct StorageCounts {
    pub(crate) word_count: usize,
    pub(crate) blob_count: usize,
    pub(crate) vector_count: usize,
}

impl StorageCounts {
    pub(crate) fn max(self, other: Self) -> Self {
        Self {
            word_count: self.word_count.max(other.word_count),
            blob_count: self.blob_count.max(other.blob_count),
            vector_count: self.vector_count.max(other.vector_count),
        }
    }

    pub(crate) fn saturating_add(self, other: Self) -> Self {
        Self {
            word_count: self.word_count.saturating_add(other.word_count),
            blob_count: self.blob_count.saturating_add(other.blob_count),
            vector_count: self.vector_count.saturating_add(other.vector_count),
        }
    }

    pub(crate) fn saturating_mul(self, factor: usize) -> Self {
        Self {
            word_count: self.word_count.saturating_mul(factor),
            blob_count: self.blob_count.saturating_mul(factor),
            vector_count: self.vector_count.saturating_mul(factor),
        }
    }

    #[inline]
    pub(crate) fn word_index(self, word_index: usize) -> usize {
        self.word_count + word_index
    }

    #[inline]
    pub(crate) fn word_range(self, first_word_index: usize, word_count: usize) -> Range<usize> {
        let first = self.word_index(first_word_index);
        first..first + word_count
    }

    #[inline]
    pub(crate) fn blob_index(self, blob_index: usize) -> usize {
        self.blob_count + blob_index
    }

    #[inline]
    pub(crate) fn vector_index(self, vector_index: usize) -> usize {
        self.vector_count + vector_index
    }

    #[inline]
    pub(crate) fn element_at(stride: Self, element_index: usize) -> Self {
        stride * element_index
    }

    #[inline]
    pub(crate) fn element(self, stride: Self, element_index: usize) -> Self {
        self + stride * element_index
    }

    pub(crate) fn value_count(self) -> usize {
        self.word_count
            .saturating_add(self.blob_count)
            .saturating_add(self.vector_count)
    }
}

impl Add for StorageCounts {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            word_count: self.word_count + other.word_count,
            blob_count: self.blob_count + other.blob_count,
            vector_count: self.vector_count + other.vector_count,
        }
    }
}

impl Mul<usize> for StorageCounts {
    type Output = Self;

    fn mul(self, factor: usize) -> Self {
        Self {
            word_count: self.word_count * factor,
            blob_count: self.blob_count * factor,
            vector_count: self.vector_count * factor,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct LayoutId(usize);

impl LayoutId {
    pub(crate) fn from_position(position: usize) -> Self {
        Self(position)
    }

    pub(crate) fn as_usize(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Words {
        decoder: Decoder,
        first_word_index: usize,
    },
    Blob {
        decoder: Decoder,
        blob_index: usize,
    },
    Pointer {
        presence_word_index: usize,
        child_position: StorageCounts,
        child_layout: LayoutId,
        alternative_layouts: Vec<LayoutId>,
        child_storage_counts: StorageCounts,
    },
    FixedArray {
        element_count: usize,
        position: StorageCounts,
        stride: StorageCounts,
        element: Box<Node>,
    },
    Vector {
        vector_index: usize,
        element: Box<Node>,
        stride: StorageCounts,
    },
    StructVector {
        vector_index: usize,
        element_layout: LayoutId,
    },
}

impl Node {
    pub(crate) fn leaf(decoder: Decoder, storage_counts: &mut StorageCounts) -> Self {
        if decoder.is_stored_as_blob() {
            let node = Self::Blob {
                decoder,
                blob_index: storage_counts.blob_count,
            };
            storage_counts.blob_count += 1;
            node
        } else {
            let node = Self::Words {
                decoder,
                first_word_index: storage_counts.word_count,
            };
            storage_counts.word_count += decoder.word_count();
            node
        }
    }

    pub(crate) fn leaf_stride(decoder: Decoder) -> StorageCounts {
        if decoder.is_stored_as_blob() {
            StorageCounts {
                blob_count: 1,
                ..StorageCounts::default()
            }
        } else {
            StorageCounts {
                word_count: decoder.word_count(),
                ..StorageCounts::default()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Layout {
    pub(crate) nodes: Vec<Node>,
    pub(crate) storage_counts: StorageCounts,
    pub(crate) depth: usize,
    pub(crate) serializer_id: SerializerId,
}

pub(crate) fn selected_layout(
    child_layout: LayoutId,
    alternative_layouts: &[LayoutId],
    presence: u64,
) -> Option<LayoutId> {
    match presence {
        0 => None,
        1 => Some(child_layout),
        selected => alternative_layouts
            .get(usize_from_u64(selected - 2))
            .copied(),
    }
}

pub(crate) fn written_layout(
    child_layout: LayoutId,
    alternative_layouts: &[LayoutId],
    presence: u64,
) -> Option<LayoutId> {
    if alternative_layouts.is_empty() {
        Some(child_layout)
    } else {
        selected_layout(child_layout, alternative_layouts, presence)
    }
}
