use std::fmt;
use std::marker::PhantomData;

use soular_entities::{Entities, EntityView, LayoutFingerprint, LayoutFingerprintId, ValueCursor};
use soular_ids::{ClassId, EntityHandle};

use crate::tables::is_family_member;

pub trait ViewSetModule: Copy + fmt::Debug + 'static {
    /// The fingerprint of the layout the module was generated for. A view reads an
    /// entity only when the entity's schema has this fingerprint.
    const LAYOUT: LayoutFingerprint;
    /// The process's number for [`LAYOUT`](Self::LAYOUT), found on first use: what
    /// a view compares with the entity's
    /// [`layout_fingerprint_id`](EntityView::layout_fingerprint_id).
    fn layout_fingerprint_id() -> LayoutFingerprintId;
    /// The views' tables, `tables.bin`, that the module's rows and family table
    /// point into.
    #[doc(hidden)]
    const TABLES: &'static [u8];
    #[doc(hidden)]
    const FAMILY_TABLE: u32;
}

pub trait ViewClass: Copy + fmt::Debug + 'static {
    type Module: ViewSetModule;
    /// Valve's class name, such as `CCitadelPlayerPawn`. Pass it to `soular_entities::ClassFilter::only` to select this class.
    const NAME: &'static str;
    const CLASS_ID: ClassId;
    /// The first location of its row in the generated data.
    #[doc(hidden)]
    const ROW: u32;
}

pub trait Family: Copy + fmt::Debug + 'static {
    const NAME: &'static str;
    /// Its index in every module's family table.
    #[doc(hidden)]
    const INDEX: u32;
}

#[derive(Clone, Copy)]
pub struct Root<'entities, K> {
    entity: EntityView<'entities>,
    cursor: ValueCursor<'entities>,
    class: PhantomData<K>,
}

impl<'entities, K: ViewClass> Root<'entities, K> {
    /// The root of an entity of class `K`; `None` when the entity is of another
    /// class or schema, or its fields are not decoded.
    #[inline]
    pub fn from_entity(entity: EntityView<'entities>) -> Option<Self> {
        if entity.class_id() != K::CLASS_ID
            || entity.layout_fingerprint_id() != K::Module::layout_fingerprint_id()
        {
            return None;
        }
        Some(Self {
            entity,
            cursor: entity.cursor()?,
            class: PhantomData,
        })
    }
}

impl<'entities, K> Root<'entities, K> {
    #[inline]
    pub fn as_entity(&self) -> EntityView<'entities> {
        self.entity
    }

    #[doc(hidden)]
    #[inline]
    pub fn cursor(&self) -> ValueCursor<'entities> {
        self.cursor
    }
}

impl<K> fmt::Debug for Root<'_, K> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Root")
            .field("entity_index", &self.entity.entity_index())
            .field("class_name", &self.entity.class_name())
            .finish()
    }
}

impl<'entities, K: ViewClass> Level<'entities> for Root<'entities, K> {
    type Class = K;
    const END: u32 = 0;

    #[inline]
    fn root(&self) -> Root<'entities, K> {
        *self
    }

    #[inline]
    fn build(entity: EntityView<'entities>) -> Option<Self> {
        Self::from_entity(entity)
    }
}

#[doc(hidden)]
pub trait Level<'entities>: Copy {
    type Class: ViewClass;
    /// The number of columns the levels up to this one take in the class's row.
    const END: u32;

    fn root(&self) -> Root<'entities, Self::Class>;

    /// The view of an entity; `None` when it is not of the class or its schema.
    fn build(entity: EntityView<'entities>) -> Option<Self>;
}

/// An entity known to be of family `F` in view-set module `S`, whose exact class is
/// not known yet: what `v6711::any::CBaseEntity` and resolved handles are. It has
/// no field accessors; [`narrow`](Self::narrow) finds the class first.
pub struct Any<'entities, S, F> {
    entity: EntityView<'entities>,
    marker: PhantomData<fn() -> (S, F)>,
}

impl<'entities, S: ViewSetModule, F: Family> Any<'entities, S, F> {
    /// The entity as a member of `F`; `None` when it is of another schema or its
    /// class is not derived from `F`.
    pub fn from_entity(entity: EntityView<'entities>) -> Option<Self> {
        let is_member = entity.layout_fingerprint_id() == S::layout_fingerprint_id()
            && is_family_member(S::TABLES, S::FAMILY_TABLE, F::INDEX, entity.class_id());
        is_member.then_some(Self {
            entity,
            marker: PhantomData,
        })
    }

    pub fn as_entity(&self) -> EntityView<'entities> {
        self.entity
    }

    /// The exact view `V` of the entity; `None` when the entity is of another
    /// class.
    pub fn narrow<V>(&self) -> Option<V>
    where
        V: Level<'entities>,
        V::Class: ViewClass<Module = S>,
    {
        V::build(self.entity)
    }
}

impl<S, F> Clone for Any<'_, S, F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S, F> Copy for Any<'_, S, F> {}

impl<S, F: Family> fmt::Debug for Any<'_, S, F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Any")
            .field("family", &F::NAME)
            .field("entity_index", &self.entity.entity_index())
            .field("class_name", &self.entity.class_name())
            .finish()
    }
}

/// An entity handle of view-set module `S` whose declared target is family `F`:
/// Valve's `CHandle<F>`.
pub struct CHandle<S, F> {
    pub handle: EntityHandle,
    marker: PhantomData<fn() -> (S, F)>,
}

impl<S: ViewSetModule, F: Family> CHandle<S, F> {
    pub const fn new(handle: EntityHandle) -> Self {
        Self {
            handle,
            marker: PhantomData,
        }
    }

    /// The entity it points at, as a member of `F`; `None` when it points at no
    /// entity, at an entity that no longer exists, or at one of another family.
    pub fn resolve(self, entities: &Entities) -> Option<Any<'_, S, F>> {
        Any::from_entity(entities.entity_by_handle(self.handle)?)
    }
}

impl<S, F> Clone for CHandle<S, F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S, F> Copy for CHandle<S, F> {}

impl<S, F> PartialEq for CHandle<S, F> {
    fn eq(&self, other: &Self) -> bool {
        self.handle == other.handle
    }
}

impl<S, F> Eq for CHandle<S, F> {}

impl<S, F: Family> fmt::Debug for CHandle<S, F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "CHandle<{}>({})", F::NAME, self.handle)
    }
}
