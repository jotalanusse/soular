mod build;
mod fingerprint;
mod layout_builder;
mod lookup;
mod send_tables;
mod types;

use std::collections::HashMap;
use std::sync::OnceLock;

use soular_ids::ClassId;

use crate::data;
use crate::error::{SchemaError, UndecodableField};
use crate::field_path::FieldPath;
use crate::layout::{Layout, LayoutId};
use crate::storage::SerializerStorage;

use build::{build_classes, build_serializers, class_id_bits, coordinate_settings};
use layout_builder::LayoutBuilder;

pub(crate) use types::{FieldKeyKind, MAX_VARIANT_REQUIREMENTS};

pub use fingerprint::{LayoutFingerprint, LayoutFingerprintId};
pub use send_tables::{
    CoordinateParameters, FieldDefinition, SendTables, SerializerDefinition, SerializerReference,
};
pub use types::{
    Class, Field, FieldKey, FieldKind, QuantizedFloatAlias, Serializer, SerializerId,
    ServerSettings,
};

#[derive(Debug, Clone)]
pub struct Schema {
    serializers: Vec<Serializer>,
    classes: Vec<Class>,
    classes_by_name: HashMap<String, ClassId>,
    layouts: Vec<Layout>,
    serializer_layouts: Vec<Result<LayoutId, UndecodableField>>,
    class_id_bits: usize,
    settings: ServerSettings,
    fields_changed_without_updates: &'static [data::NamedField],
    changed_without_updates: OnceLock<HashMap<ClassId, Vec<FieldPath>>>,
    layout_fingerprint: OnceLock<LayoutFingerprint>,
    layout_fingerprint_id: OnceLock<LayoutFingerprintId>,
}

impl Schema {
    /// Class names must be in class-id order. Undecodable fields do not fail the build;
    /// see `undecodable_classes`. The class-id width covers the server's class count, or
    /// the class list when it is longer or the server gives no class count.
    pub fn build(
        send_tables: SendTables,
        class_names: Vec<String>,
        settings: ServerSettings,
    ) -> Result<Self, SchemaError> {
        let coordinate_settings = coordinate_settings(send_tables.coordinate_parameters.as_ref());
        let serializers = build_serializers(send_tables)?;
        let (classes, classes_by_name) = build_classes(class_names, &serializers);
        let mut builder = LayoutBuilder {
            serializers: &serializers,
            coordinate_settings,
            aliases: &settings.aliases,
            layouts: Vec::new(),
            serializer_layouts: vec![None; serializers.len()],
        };
        let serializer_layouts = (0..serializers.len())
            .map(|position| builder.serializer_layout(SerializerId::from_position(position)))
            .collect();
        let layouts = builder.layouts;
        let class_id_bits = class_id_bits(
            settings
                .class_count
                .map_or(classes.len(), |class_count| class_count.max(classes.len())),
        );
        let fields_changed_without_updates =
            data::fields_changed_without_updates().map_err(|invalid_data_file| {
                SchemaError::InvalidDataFile {
                    file_name: invalid_data_file.file_name,
                }
            })?;
        Ok(Self {
            serializer_layouts,
            serializers,
            classes,
            classes_by_name,
            layouts,
            class_id_bits,
            settings,
            fields_changed_without_updates,
            changed_without_updates: OnceLock::new(),
            layout_fingerprint: OnceLock::new(),
            layout_fingerprint_id: OnceLock::new(),
        })
    }

    /// Computed on first use.
    pub fn layout_fingerprint(&self) -> LayoutFingerprint {
        *self
            .layout_fingerprint
            .get_or_init(|| fingerprint::layout_fingerprint(self))
    }

    /// Interned on first use; process-local.
    #[inline]
    pub fn layout_fingerprint_id(&self) -> LayoutFingerprintId {
        *self
            .layout_fingerprint_id
            .get_or_init(|| self.layout_fingerprint().id())
    }

    pub fn classes(&self) -> &[Class] {
        &self.classes
    }

    pub fn class(&self, class_id: ClassId) -> Option<&Class> {
        self.classes.get(class_id.as_usize())
    }

    pub fn class_by_name(&self, class_name: &str) -> Option<&Class> {
        self.classes_by_name
            .get(class_name)
            .and_then(|class_id| self.class(*class_id))
    }

    pub fn class_serializer(&self, class: &Class) -> Option<&Serializer> {
        class
            .serializer_id
            .and_then(|serializer_id| self.serializer(serializer_id))
    }

    pub fn serializer(&self, serializer_id: SerializerId) -> Option<&Serializer> {
        self.serializers.get(serializer_id.as_usize())
    }

    pub fn field_serializer(&self, field: &Field) -> Option<&Serializer> {
        match field.kind {
            FieldKind::Pointer { serializer_id } | FieldKind::StructVector { serializer_id } => {
                self.serializer(serializer_id)
            }
            FieldKind::Value | FieldKind::FixedArray { .. } | FieldKind::Vector => None,
        }
    }

    /// In send-table definition order.
    pub fn serializers(&self) -> &[Serializer] {
        &self.serializers
    }

    pub fn settings(&self) -> &ServerSettings {
        &self.settings
    }

    pub fn undecodable_classes(&self) -> impl Iterator<Item = (&Class, &UndecodableField)> {
        self.classes
            .iter()
            .filter_map(|class| match self.class_layout(class.class_id) {
                Some(Err(undecodable_field)) => Some((class, undecodable_field)),
                _ => None,
            })
    }

    /// True for fields observed to change server-side without updates, leaving sequential
    /// reads stale while full packets have current values. See `data/fields-changed-without-updates.toml`.
    /// Resolved on first use.
    pub fn may_change_without_updates(&self, class_id: ClassId, path: &FieldPath) -> bool {
        self.changed_without_updates
            .get_or_init(|| self.resolve_fields_changed_without_updates())
            .get(&class_id)
            .is_some_and(|prefixes| prefixes.iter().any(|prefix| path.starts_with(prefix)))
    }

    pub(crate) fn class_id_bits(&self) -> usize {
        self.class_id_bits
    }

    pub(crate) fn class_layout(
        &self,
        class_id: ClassId,
    ) -> Option<Result<&Layout, &UndecodableField>> {
        let serializer_id = self.class(class_id)?.serializer_id?;
        Some(match &self.serializer_layouts[serializer_id.as_usize()] {
            Ok(layout_id) => Ok(&self.layouts[layout_id.as_usize()]),
            Err(undecodable_field) => Err(undecodable_field),
        })
    }

    /// `None` for an unknown serializer; returns its undecodable field when layout construction failed.
    pub fn serializer_storage(
        &self,
        serializer_id: SerializerId,
    ) -> Option<Result<SerializerStorage, &UndecodableField>> {
        Some(
            match self.serializer_layouts.get(serializer_id.as_usize())? {
                Ok(layout_id) => Ok(SerializerStorage::from_layout(
                    self.layout(*layout_id),
                    self,
                )),
                Err(undecodable_field) => Err(undecodable_field),
            },
        )
    }

    pub(crate) fn layout(&self, layout_id: LayoutId) -> &Layout {
        &self.layouts[layout_id.as_usize()]
    }

    fn resolve_fields_changed_without_updates(&self) -> HashMap<ClassId, Vec<FieldPath>> {
        let mut resolved: HashMap<ClassId, Vec<FieldPath>> = HashMap::new();
        for field in self.fields_changed_without_updates {
            if let Ok(key) = self.field_key(&field.class_name, &field.field_name) {
                resolved.entry(key.class_id).or_default().push(key.path);
            }
        }
        resolved
    }
}
