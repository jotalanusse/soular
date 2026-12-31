use std::fmt;
use std::ops::Add;

use crate::image::Rva;

pub(crate) const POINTER_SIZE_BYTES: usize = 8;

const _: () = assert!(size_of::<usize>() == POINTER_SIZE_BYTES);

/// An address in the builder's own process, where Valve's libraries are loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Address(pub usize);

impl Address {
    pub const NULL: Self = Self(0);

    pub fn is_null(self) -> bool {
        self.0 == 0
    }

    pub fn checked_add(self, offset_bytes: usize) -> Option<Self> {
        self.0.checked_add(offset_bytes).map(Self)
    }

    pub fn at(base: Self, position: Rva) -> Self {
        base + position.0 as usize
    }
}

impl Add<usize> for Address {
    type Output = Self;

    fn add(self, offset_bytes: usize) -> Self {
        Self(self.0.saturating_add(offset_bytes))
    }
}

impl fmt::LowerHex for Address {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::LowerHex::fmt(&self.0, formatter)
    }
}
