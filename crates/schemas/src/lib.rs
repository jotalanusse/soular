//! Typed access to the entity fields published by a Deadlock replay.
//!
//! Choose the [`ViewSet`] for the recording's game version. [`with_view_set!`] compiles its body for every set, so every set must provide the classes and field types used. A generated view borrows decoded state and checks the class and exact layout before exposing fields.
//!
//! # Read a wall jump counter
//!
//! ```
//! use soular_entities::EntityView;
//! use soular_ids::GameVersion;
//! use soular_schemas::{ViewSet, with_view_set};
//!
//! fn wall_jump_chain_length(game_version: GameVersion, entity: EntityView<'_>) -> Option<i8> {
//!     let view_set = ViewSet::from_game_version(game_version)?;
//!     with_view_set!(view_set, views => {
//!         views::CCitadel_Ability_Jump::from_entity(entity)
//!             .map(|jump| jump.m_nConsecutiveWallJumps())
//!     })
//! }
//! ```
//!
//! `None` here can mean an unknown version, the wrong class or layout, or fields skipped by the reader. A decoded counter of zero is a valid reading.
//!
//! For a scan, select the view set once outside the message loop. Include the classes of both ends of a relationship in the reader's class filter. Resolve a [`CHandle`] against the current entities and use [`Any::narrow`] to obtain the concrete target view. Copy the values you need before advancing the reader.

#![cfg_attr(feature = "compact-docs", doc(html_no_source))]

mod class_markers;
mod tables;
mod values;
#[cfg(feature = "verify")]
#[doc(hidden)]
pub mod verify;
mod view;
#[expect(
    clippy::allow_attributes,
    reason = "whether generated text trips a lint depends on the game data"
)]
#[allow(
    non_camel_case_types,
    non_snake_case,
    reason = "Valve's class and field names"
)]
mod views {
    use soular_entities::LayoutFingerprint;

    use crate::ViewSetModule;
    #[cfg(feature = "verify")]
    use crate::verify;

    pub(crate) const TABLES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tables.bin"));
    #[cfg(feature = "verify")]
    const VERIFY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/verify.bin"));

    include!(concat!(env!("OUT_DIR"), "/views.rs"));
}

#[doc(hidden)]
pub use tables::{Location, is_family_member, location};
pub use values::{
    Array, CStrongHandle, CTransform, Color, Elements, QAngle, Quaternion, ValveString, Vector,
    Vector2D, Vector4D, VectorWS,
};
#[doc(hidden)]
pub use view::Level;
pub use view::{Any, CHandle, Family, Root, ViewClass, ViewSetModule};
pub use views::*;

/// An integer read from a stored word, which holds the value sign- or
/// zero-extended to 64 bits: the low bits, as generated accessors type them.
#[doc(hidden)]
pub trait FromWord: Copy {
    fn from_word(word: u64) -> Self;
}

macro_rules! from_word {
    ($($integer:ty: $($lint:path),+;)*) => {$(
        impl FromWord for $integer {
            #[inline]
            #[expect(
                $($lint),+,
                reason = "the decoder stores the value extended to 64 bits; its low bits are the value"
            )]
            fn from_word(word: u64) -> Self {
                word as Self
            }
        }
    )*};
}

from_word! {
    i8: clippy::cast_possible_truncation;
    u8: clippy::cast_possible_truncation;
    i16: clippy::cast_possible_truncation;
    u16: clippy::cast_possible_truncation;
    i32: clippy::cast_possible_truncation;
    u32: clippy::cast_possible_truncation;
    i64: clippy::cast_possible_wrap;
}

impl FromWord for u64 {
    #[inline]
    fn from_word(word: u64) -> Self {
        word
    }
}

#[doc(hidden)]
#[inline]
pub fn from_word<T: FromWord>(word: u64) -> T {
    T::from_word(word)
}
