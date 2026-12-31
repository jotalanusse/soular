use soular_entities::{SchemaError, UndecodableField, ValueKind};

#[derive(Debug, thiserror::Error)]
pub enum SchemasCodegenError {
    #[error("cannot read the game data")]
    GameData(#[from] soular_definitions::DefinitionsError),
    #[error(transparent)]
    Codegen(#[from] soular_codegen::CodegenError),
    #[error("the type set {sha256} is used by no game version")]
    UnknownTypeSet { sha256: soular_ids::Sha256 },
    #[error("the view set {module_name} serves no type set")]
    NoTypeSets { module_name: String },
    #[error("the stored schema does not build")]
    Schema(#[from] SchemaError),
    #[error("serializer {serializer_name} version {serializer_version} is not stored")]
    UnknownSerializer {
        serializer_name: String,
        serializer_version: i32,
    },
    #[error("serializer {serializer_name} cannot be decoded")]
    UndecodableSerializer {
        serializer_name: String,
        #[source]
        source: Box<UndecodableField>,
    },
    #[error(
        "serializer {serializer_name} stores {storage_field_count} fields, the schema lists {stored_field_count}"
    )]
    FieldCountMismatch {
        serializer_name: String,
        storage_field_count: usize,
        stored_field_count: usize,
    },
    #[error("class {class_name} has no field types")]
    MissingClassTypes { class_name: String },
    #[error(
        "{class_name}.{field_name} is declared by {declaring_class_count} classes of its chain"
    )]
    AmbiguousDeclaration {
        class_name: String,
        field_name: String,
        declaring_class_count: usize,
    },
    #[error("{field_name} of type {type_name} is stored as {value_kind:?}")]
    UnsupportedStorage {
        field_name: String,
        type_name: String,
        value_kind: ValueKind,
    },
    #[error("{field_name} has elements that are not values")]
    UnsupportedElement { field_name: String },
    #[error("{field_name} has the unknown type {type_name}")]
    UnknownType {
        field_name: String,
        type_name: String,
    },
    #[error("{field_type} has no template argument")]
    MissingTemplateArgument { field_type: String },
    #[error("{serializer_name}.{field_name} is a polymorphic pointer, which is not supported")]
    PolymorphicPointer {
        serializer_name: String,
        field_name: String,
    },
    #[error("{name} clashes with a generated name in {scope}")]
    NameClash { name: String, scope: String },
    #[error("{kind} is {value}, more than the generated data holds")]
    NumberOutOfRange { kind: GeneratedNumber, value: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratedNumber {
    /// The position of a class's row in `tables.bin` (32 bits).
    RowPosition,
    /// A position in `tables.bin` (32 bits).
    TablesPosition,
    /// A family's index (32 bits).
    FamilyIndex,
    /// The number of classes in a family (32 bits).
    FamilySize,
    /// A class id: 32 bits in a class layout, 16 bits in a family list.
    ClassId,
    /// A count in `verify.bin` (32 bits).
    VerifyCount,
    /// The number of fields of a block (32 bits).
    BlockFieldCount,
}

impl std::fmt::Display for GeneratedNumber {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::RowPosition => "the position of a row",
            Self::TablesPosition => "a position in tables.bin",
            Self::FamilyIndex => "a family index",
            Self::FamilySize => "the size of a family",
            Self::ClassId => "a class id",
            Self::VerifyCount => "a count in verify.bin",
            Self::BlockFieldCount => "the field count of a block",
        })
    }
}
