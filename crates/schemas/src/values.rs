use std::fmt;
use std::marker::PhantomData;

use soular_entities::{StoragePosition, ValueCursor};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VectorWS {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// Euler angles in degrees: Valve's `QAngle`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct QAngle {
    pub pitch: f32,
    pub yaw: f32,
    pub roll: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector2D {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector4D {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Quaternion {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

/// A position and an orientation: Valve's `CTransform`.
///
/// Valve keeps the orientation as a quaternion but sends it as angles, so it is
/// read here as the [`QAngle`] that is sent.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CTransform {
    #[expect(non_snake_case, reason = "Valve's member name")]
    pub m_vPosition: Vector,
    /// The orientation, as sent: pitch, yaw and roll in degrees.
    pub m_orientation: QAngle,
}

macro_rules! stored_as_floats {
    ($name:ident, $count:literal, [$($field:ident),*]) => {
        impl $name {
            /// The value of the floats it is stored as, in the order they are sent.
            #[inline]
            pub fn from_floats([$($field),*]: [f32; $count]) -> Self {
                Self { $($field),* }
            }
        }
    };
}

stored_as_floats!(Vector, 3, [x, y, z]);
stored_as_floats!(VectorWS, 3, [x, y, z]);
stored_as_floats!(QAngle, 3, [pitch, yaw, roll]);
stored_as_floats!(Vector2D, 2, [x, y]);
stored_as_floats!(Vector4D, 4, [x, y, z, w]);
stored_as_floats!(Quaternion, 4, [x, y, z, w]);

impl CTransform {
    /// The value of the six floats it is sent as: the position, then the angles.
    #[inline]
    pub fn from_floats([x, y, z, pitch, yaw, roll]: [f32; 6]) -> Self {
        Self {
            m_vPosition: Vector { x, y, z },
            m_orientation: QAngle { pitch, yaw, roll },
        }
    }
}

/// A color sent as one 32-bit number: Valve's `Color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Color(pub u32);

/// A string as Valve sends it: bytes that are usually, not always, UTF-8.
#[derive(Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct ValveString<'entities>(pub &'entities [u8]);

impl<'entities> ValveString<'entities> {
    /// The string, when it is valid UTF-8.
    pub fn to_str(self) -> Option<&'entities str> {
        std::str::from_utf8(self.0).ok()
    }
}

impl fmt::Debug for ValveString<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&String::from_utf8_lossy(self.0), formatter)
    }
}

/// A resource: Valve's `CStrongHandle<K>`, whose `K` names the resource kind.
pub struct CStrongHandle<K> {
    /// The resource's 64-bit id.
    pub resource_id: u64,
    kind: PhantomData<fn() -> K>,
}

impl<K> CStrongHandle<K> {
    pub const fn new(resource_id: u64) -> Self {
        Self {
            resource_id,
            kind: PhantomData,
        }
    }
}

impl<K> Clone for CStrongHandle<K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K> Copy for CStrongHandle<K> {}

impl<K> PartialEq for CStrongHandle<K> {
    fn eq(&self, other: &Self) -> bool {
        self.resource_id == other.resource_id
    }
}

impl<K> fmt::Debug for CStrongHandle<K> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "CStrongHandle({:#x})", self.resource_id)
    }
}

pub struct Elements<'entities, T> {
    cursor: ValueCursor<'entities>,
    vector_index: u32,
    stride: StoragePosition,
    read: fn(ValueCursor<'entities>) -> T,
}

impl<'entities, T> Elements<'entities, T> {
    /// The elements of the vector at `vector_index` after `cursor`.
    #[doc(hidden)]
    pub fn new(
        cursor: ValueCursor<'entities>,
        vector_index: u32,
        stride: StoragePosition,
        read: fn(ValueCursor<'entities>) -> T,
    ) -> Self {
        Self {
            cursor,
            vector_index,
            stride,
            read,
        }
    }

    pub fn len(&self) -> usize {
        self.cursor.element_count(self.vector_index)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The element at `element_index`; `None` past the end.
    pub fn get(&self, element_index: usize) -> Option<T> {
        self.cursor
            .vector_element(self.vector_index, self.stride, element_index)
            .map(self.read)
    }

    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        (0..self.len()).filter_map(|element_index| self.get(element_index))
    }
}

impl<T> fmt::Debug for Elements<'_, T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Elements")
            .field("element_count", &self.len())
            .finish_non_exhaustive()
    }
}

pub struct Array<'entities, T> {
    cursor: ValueCursor<'entities>,
    position: StoragePosition,
    stride: StoragePosition,
    element_count: u32,
    read: fn(ValueCursor<'entities>) -> T,
}

impl<'entities, T> Array<'entities, T> {
    /// The array of `element_count` elements from `position` after `cursor`.
    #[doc(hidden)]
    pub fn new(
        cursor: ValueCursor<'entities>,
        position: StoragePosition,
        stride: StoragePosition,
        element_count: u32,
        read: fn(ValueCursor<'entities>) -> T,
    ) -> Self {
        Self {
            cursor,
            position,
            stride,
            element_count,
            read,
        }
    }

    pub fn len(&self) -> usize {
        self.element_count as usize
    }

    pub fn is_empty(&self) -> bool {
        self.element_count == 0
    }

    /// The element at `element_index`; `None` past the end.
    pub fn get(&self, element_index: usize) -> Option<T> {
        (element_index < self.len()).then(|| {
            (self.read)(
                self.cursor
                    .array_element(self.position, self.stride, element_index),
            )
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        (0..self.len()).filter_map(|element_index| self.get(element_index))
    }
}

impl<T> fmt::Debug for Array<'_, T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Array")
            .field("element_count", &self.element_count)
            .finish_non_exhaustive()
    }
}
