use soular_entities::{EntityView, StoragePosition, ValueCursor};

use crate::Location;
use crate::verify_format::{
    FIELD_FIXED_ARRAY, FIELD_LEAF, FIELD_STRUCT, FIELD_STRUCT_VECTOR, FIELD_VECTOR, NO_ROW,
    READ_BOOL, READ_BYTES, READ_FLOAT, READ_FLOATS, READ_INTEGER,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadKind {
    Bool,
    Integer {
        width_bits: u32,
        is_signed: bool,
        /// Whether a negative value sent is kept as its unsigned bits, as enums are.
        is_wrapping: bool,
    },
    Float,
    Floats {
        float_count: u32,
    },
    Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leaf {
    pub location: Location,
    pub read: ReadKind,
}

/// How the accessors read one field. Where the field starts is not part of it: a
/// class's field takes it from the class's row, a nested struct's field from its
/// view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldRead {
    Leaf(ReadKind),
    Struct {
        /// Its view, as an index into [`Tables::nested`].
        nested: u32,
    },
    FixedArray {
        element_count: u32,
        stride: StoragePosition,
        element: Leaf,
    },
    Vector {
        stride: StoragePosition,
        element: Leaf,
    },
    StructVector {
        stride: StoragePosition,
        /// The element's view, as an index into [`Tables::nested`].
        nested: u32,
    },
}

/// How the accessors read one class: its row and each field of its serializer, in
/// field order, with the field's column in the row.
#[derive(Debug, Clone, Default)]
pub struct ClassRead {
    /// The first location of the row; `None` for a class with no serializer.
    pub row: Option<u32>,
    pub fields: Vec<(u32, FieldRead)>,
}

/// The verify tables of every view set, decoded from `verify.bin`, with the views'
/// tables their rows point into.
#[derive(Debug)]
pub struct VerifyTables {
    view_tables: &'static [u8],
    nested: Vec<Vec<(Location, FieldRead)>>,
    view_sets: Vec<Vec<ClassRead>>,
}

impl VerifyTables {
    /// Decodes `verify` (its format is in `soular-schemas-codegen`'s
    /// `render/verify.rs`) for the views' tables `view_tables`; `None` when it ends
    /// early, holds an unknown tag, or has bytes left over.
    pub fn from_bytes(view_tables: &'static [u8], verify: &[u8]) -> Option<Self> {
        let mut words = Words { bytes: verify };
        let nested_count = words.count()?;
        let mut nested = Vec::with_capacity(nested_count);
        for _ in 0..nested_count {
            let field_count = words.count()?;
            let mut fields = Vec::with_capacity(field_count);
            for _ in 0..field_count {
                fields.push((words.location()?, words.field()?));
            }
            nested.push(fields);
        }
        let view_set_count = words.count()?;
        let mut view_sets = Vec::with_capacity(view_set_count);
        for _ in 0..view_set_count {
            let class_count = words.count()?;
            let mut classes = Vec::with_capacity(class_count);
            for _ in 0..class_count {
                let row = words.word()?;
                let field_count = words.count()?;
                let mut fields = Vec::with_capacity(field_count);
                for _ in 0..field_count {
                    fields.push((words.word()?, words.field()?));
                }
                classes.push(ClassRead {
                    row: (row != NO_ROW).then_some(row),
                    fields,
                });
            }
            view_sets.push(classes);
        }
        words.bytes.is_empty().then_some(Self {
            view_tables,
            nested,
            view_sets,
        })
    }

    /// The tables of the view set at `view_set_index`; `None` when there is no such
    /// set.
    pub fn view_set(&self, view_set_index: usize) -> Option<Tables<'_>> {
        Some(Tables {
            view_tables: self.view_tables,
            classes: self.view_sets.get(view_set_index)?,
            nested: &self.nested,
        })
    }
}

/// The verify tables of one view set.
#[derive(Debug, Clone, Copy)]
pub struct Tables<'tables> {
    /// The views' tables, `tables.bin`, that the rows point into.
    pub view_tables: &'tables [u8],
    /// Every class, by class id.
    pub classes: &'tables [ClassRead],
    /// The fields of every nested view, with their locations inside it, shared by
    /// every module.
    pub nested: &'tables [Vec<(Location, FieldRead)>],
}

impl Tables<'_> {
    /// Every value of an entity as the accessors read it, with its field path,
    /// outermost field first; `None` when its class has no serializer or its fields
    /// are not decoded.
    pub fn values<'entities>(
        &self,
        entity: EntityView<'entities>,
    ) -> Option<Vec<(Vec<u16>, TypedValue<'entities>)>> {
        let class = self.classes.get(entity.class_id().as_usize())?;
        let row = class.row?;
        let cursor = entity.cursor()?;
        let mut walk = Walk {
            tables: *self,
            path: Vec::new(),
            values: Vec::new(),
        };
        for (field_index, (column, field)) in (0..=u16::MAX).zip(&class.fields) {
            walk.path.push(field_index);
            walk.field(
                *field,
                crate::location(self.view_tables, row, *column),
                cursor,
            );
            walk.path.pop();
        }
        Some(walk.values)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypedValue<'entities> {
    Bool(bool),
    Integer {
        value: i128,
        width_bits: u32,
        /// Whether a negative value sent is kept as its unsigned bits.
        is_wrapping: bool,
    },
    /// The bits of a float.
    Float(u32),
    /// The bits of several floats.
    Floats(Vec<u32>),
    Bytes(&'entities [u8]),
    Presence(bool),
    ElementCount(usize),
}

struct Words<'bytes> {
    bytes: &'bytes [u8],
}

impl Words<'_> {
    fn word(&mut self) -> Option<u32> {
        let (word, rest) = self.bytes.split_first_chunk::<4>()?;
        self.bytes = rest;
        Some(u32::from_le_bytes(*word))
    }

    fn count(&mut self) -> Option<usize> {
        Some(self.word()? as usize)
    }

    fn flag(&mut self) -> Option<bool> {
        match self.word()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn position(&mut self) -> Option<StoragePosition> {
        Some(StoragePosition::new(
            self.word()?,
            self.word()?,
            self.word()?,
        ))
    }

    fn location(&mut self) -> Option<Location> {
        Some(Location {
            position: self.position()?,
            presence_word_index: self.word()?,
        })
    }

    fn leaf(&mut self) -> Option<Leaf> {
        Some(Leaf {
            location: self.location()?,
            read: self.read()?,
        })
    }

    fn field(&mut self) -> Option<FieldRead> {
        Some(match self.word()? {
            FIELD_LEAF => FieldRead::Leaf(self.read()?),
            FIELD_STRUCT => FieldRead::Struct {
                nested: self.word()?,
            },
            FIELD_FIXED_ARRAY => FieldRead::FixedArray {
                element_count: self.word()?,
                stride: self.position()?,
                element: self.leaf()?,
            },
            FIELD_VECTOR => FieldRead::Vector {
                stride: self.position()?,
                element: self.leaf()?,
            },
            FIELD_STRUCT_VECTOR => FieldRead::StructVector {
                stride: self.position()?,
                nested: self.word()?,
            },
            _ => return None,
        })
    }

    fn read(&mut self) -> Option<ReadKind> {
        Some(match self.word()? {
            READ_BOOL => ReadKind::Bool,
            READ_INTEGER => ReadKind::Integer {
                width_bits: self.word()?,
                is_signed: self.flag()?,
                is_wrapping: self.flag()?,
            },
            READ_FLOAT => ReadKind::Float,
            READ_FLOATS => ReadKind::Floats {
                float_count: self.word()?,
            },
            READ_BYTES => ReadKind::Bytes,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct IntegerLayout {
    width_bits: u32,
    is_signed: bool,
}

struct Walk<'tables, 'entities> {
    tables: Tables<'tables>,
    path: Vec<u16>,
    values: Vec<(Vec<u16>, TypedValue<'entities>)>,
}

impl<'entities> Walk<'_, 'entities> {
    fn nested(&mut self, nested: u32, cursor: ValueCursor<'entities>) {
        let Some(fields) = self.tables.nested.get(nested as usize) else {
            return;
        };
        for (field_index, (location, field)) in (0..=u16::MAX).zip(fields.iter()) {
            self.path.push(field_index);
            self.field(*field, *location, cursor);
            self.path.pop();
        }
    }

    fn field(&mut self, field: FieldRead, location: Location, cursor: ValueCursor<'entities>) {
        match field {
            FieldRead::Leaf(read) => self.push(read_leaf(Leaf { location, read }, cursor)),
            FieldRead::Struct { nested } => {
                let is_present = cursor.word(location.presence_word_index) != 0;
                self.push(TypedValue::Presence(is_present));
                if is_present {
                    self.nested(nested, cursor.at(location.position));
                }
            }
            FieldRead::FixedArray {
                element_count,
                stride,
                element,
            } => {
                for element_index in 0..element_count as usize {
                    let element_cursor =
                        cursor.array_element(location.position, stride, element_index);
                    self.element(element_index, |walk| {
                        walk.push(read_leaf(element, element_cursor));
                    });
                }
            }
            FieldRead::Vector { stride, element } => self.vector(
                cursor,
                location.position.vector_index,
                stride,
                |walk, element_cursor| walk.push(read_leaf(element, element_cursor)),
            ),
            FieldRead::StructVector { stride, nested } => self.vector(
                cursor,
                location.position.vector_index,
                stride,
                |walk, element_cursor| walk.nested(nested, element_cursor),
            ),
        }
    }

    fn vector(
        &mut self,
        cursor: ValueCursor<'entities>,
        vector_index: u32,
        stride: StoragePosition,
        read_element: impl Fn(&mut Self, ValueCursor<'entities>),
    ) {
        let element_count = cursor.element_count(vector_index);
        self.push(TypedValue::ElementCount(element_count));
        for element_index in 0..element_count {
            if let Some(element_cursor) = cursor.vector_element(vector_index, stride, element_index)
            {
                self.element(element_index, |walk| read_element(walk, element_cursor));
            }
        }
    }

    fn element(&mut self, element_index: usize, read: impl FnOnce(&mut Self)) {
        let Ok(component) = u16::try_from(element_index) else {
            return;
        };
        self.path.push(component);
        read(self);
        self.path.pop();
    }

    fn push(&mut self, value: TypedValue<'entities>) {
        self.values.push((self.path.clone(), value));
    }
}

fn read_leaf(leaf: Leaf, cursor: ValueCursor<'_>) -> TypedValue<'_> {
    let word_index = leaf.location.position.word_index;
    match leaf.read {
        ReadKind::Bool => TypedValue::Bool(cursor.word(word_index) != 0),
        ReadKind::Integer {
            width_bits,
            is_signed,
            is_wrapping,
        } => TypedValue::Integer {
            value: typed_integer(
                cursor.word(word_index),
                IntegerLayout {
                    width_bits,
                    is_signed,
                },
            ),
            width_bits,
            is_wrapping,
        },
        ReadKind::Float => TypedValue::Float(cursor.float(word_index).to_bits()),
        ReadKind::Floats { float_count } => TypedValue::Floats(
            (0..float_count)
                .map(|offset| cursor.float(word_index + offset).to_bits())
                .collect(),
        ),
        ReadKind::Bytes => TypedValue::Bytes(cursor.blob(leaf.location.position.blob_index)),
    }
}

fn typed_integer(word: u64, layout: IntegerLayout) -> i128 {
    let bytes = word.to_le_bytes();
    match (layout.width_bits, layout.is_signed) {
        (8, true) => i128::from(i8::from_le_bytes([bytes[0]])),
        (16, true) => i128::from(i16::from_le_bytes([bytes[0], bytes[1]])),
        (32, true) => i128::from(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
        (8, false) => i128::from(bytes[0]),
        (16, false) => i128::from(u16::from_le_bytes([bytes[0], bytes[1]])),
        (32, false) => i128::from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
        (_, true) => i128::from(i64::from_le_bytes(bytes)),
        (_, false) => i128::from(word),
    }
}
