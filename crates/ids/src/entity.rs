use std::fmt;

const ENTITY_INDEX_BITS: u32 = 14;
const ENTITY_INDEX_MASK: u32 = (1 << ENTITY_INDEX_BITS) - 1;
const HANDLE_SERIAL_BITS: u32 = 10;
const HANDLE_SERIAL_MASK: u32 = (1 << HANDLE_SERIAL_BITS) - 1;
const INVALID_HANDLE_VALUE: u32 = (1 << (ENTITY_INDEX_BITS + HANDLE_SERIAL_BITS)) - 1;
const NATIVE_INDEX_BITS: u32 = 15;
const NATIVE_INDEX_MASK: u32 = (1 << NATIVE_INDEX_BITS) - 1;
const FIRST_INVALID_NATIVE_HANDLE: u32 = 0xffff_fffe;

/// Valid indices are 0..=16383.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct EntityIndex(u32);

impl EntityIndex {
    pub const COUNT: usize = 1 << ENTITY_INDEX_BITS;

    pub const fn new(raw: u32) -> Option<Self> {
        if raw < 1 << ENTITY_INDEX_BITS {
            Some(Self(raw))
        } else {
            None
        }
    }

    pub fn from_signed(raw: i32) -> Option<Self> {
        u32::try_from(raw).ok().and_then(Self::new)
    }

    pub fn from_position(position: usize) -> Option<Self> {
        u32::try_from(position).ok().and_then(Self::new)
    }

    pub const fn as_u32(self) -> u32 {
        self.0
    }

    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

/// Reusing an entity index assigns a new serial number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct EntitySerial(pub u32);

impl EntitySerial {
    pub fn handle_bits(self) -> u32 {
        self.0 & HANDLE_SERIAL_MASK
    }
}

/// A handle as entity fields, modifiers and user messages carry it. The low 14 bits
/// hold the index and the next 10 the low bits of the serial number. `0xFFFFFF` means
/// no entity, and so does every value with bits above those 24.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct EntityHandle(pub u32);

impl EntityHandle {
    pub const INVALID: Self = Self(INVALID_HANDLE_VALUE);

    /// Converts the handle the game keeps in memory, which legacy game events carry:
    /// 15 index bits with the serial number above them. Only the low 10 bits of the
    /// serial number are kept, which is all an entity message gives.
    pub fn from_native(raw: u32) -> Self {
        let index = raw & NATIVE_INDEX_MASK;
        if raw >= FIRST_INVALID_NATIVE_HANDLE || index > ENTITY_INDEX_MASK {
            return Self::INVALID;
        }
        let serial_bits = (raw >> NATIVE_INDEX_BITS) & HANDLE_SERIAL_MASK;
        Self(index | (serial_bits << ENTITY_INDEX_BITS))
    }

    pub fn entity_index(self) -> Option<EntityIndex> {
        if self.is_valid() {
            EntityIndex::new(self.0 & ENTITY_INDEX_MASK)
        } else {
            None
        }
    }

    pub fn serial_bits(self) -> u32 {
        (self.0 >> ENTITY_INDEX_BITS) & HANDLE_SERIAL_MASK
    }

    pub fn is_valid(self) -> bool {
        self.0 < INVALID_HANDLE_VALUE
    }

    pub fn refers_to(self, entity_index: EntityIndex, serial_number: EntitySerial) -> bool {
        self.entity_index() == Some(entity_index)
            && self.serial_bits() == serial_number.handle_bits()
    }
}

impl fmt::Display for EntityHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.entity_index() {
            Some(entity_index) => write!(formatter, "{entity_index}:{}", self.serial_bits()),
            None => formatter.write_str("none"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct ClassId(pub u32);

display_as_number! {
    ClassId,
    EntityIndex,
    EntitySerial,
}

position_id! {
    ClassId,
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn entity_indices_are_below_the_index_count() {
        assert_eq!(
            EntityIndex::new(16_383).map(EntityIndex::as_u32),
            Some(16_383)
        );
        assert_eq!(EntityIndex::new(16_384), None);
        assert_eq!(EntityIndex::from_position(EntityIndex::COUNT), None);
    }

    #[test]
    fn a_negative_or_too_large_signed_index_is_no_entity() {
        assert_eq!(EntityIndex::from_signed(-1), None);
        assert_eq!(EntityIndex::from_signed(16_384), None);
        assert_eq!(EntityIndex::from_signed(7), EntityIndex::new(7));
    }

    #[test]
    fn handles_split_into_index_and_serial_bits() -> TestResult {
        let handle = EntityHandle(5 | (3 << 14));
        let entity_index = EntityIndex::new(5).ok_or("not an entity index")?;
        assert_eq!(handle.entity_index(), Some(entity_index));
        assert_eq!(handle.serial_bits(), 3);
        assert!(handle.refers_to(entity_index, EntitySerial(3 | (1 << 10))));
        assert!(!handle.refers_to(entity_index, EntitySerial(4)));
        Ok(())
    }

    #[test]
    fn the_invalid_handle_points_at_nothing() {
        assert_eq!(EntityHandle(0x00ff_ffff).entity_index(), None);
        assert!(!EntityHandle::INVALID.is_valid());
        assert_eq!(EntityHandle::INVALID.to_string(), "none");
    }

    #[test]
    fn a_value_with_bits_above_the_24_handle_bits_is_no_entity() {
        for raw in [0x0100_0000, 0x0100_0005, 0xffff_fffe, 0xffff_ffff] {
            let handle = EntityHandle(raw);
            assert!(!handle.is_valid(), "{raw:#x}");
            assert_eq!(handle.entity_index(), None, "{raw:#x}");
            assert_eq!(handle.to_string(), "none", "{raw:#x}");
        }
    }

    #[test]
    fn a_native_handle_keeps_its_index_and_the_low_ten_serial_bits() -> TestResult {
        let handle = EntityHandle::from_native(0x102d_804f);
        let entity_index = EntityIndex::new(79).ok_or("not an entity index")?;
        assert_eq!(handle, EntityHandle(0x4f | (0x5b << 14)));
        assert!(handle.refers_to(entity_index, EntitySerial(91)));
        Ok(())
    }

    #[test]
    fn a_native_handle_for_no_entity_or_past_the_index_range_is_invalid() {
        for raw in [0xffff_ffff, 0xffff_fffe, 0x4000, 0x0001_7fff] {
            assert_eq!(
                EntityHandle::from_native(raw),
                EntityHandle::INVALID,
                "{raw:#x}"
            );
        }
    }
}
