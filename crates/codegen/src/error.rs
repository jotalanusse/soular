use soular_definitions::DefinitionsError;

#[derive(Debug, thiserror::Error)]
pub enum CodegenError {
    #[error(transparent)]
    Definitions(#[from] DefinitionsError),
    #[error("the version table names no game version")]
    NoGameVersions,
    #[error(transparent)]
    ProtoRender(#[from] ProtoRenderProblem),
    #[error(transparent)]
    TypeRender(#[from] TypeRenderProblem),
}

#[derive(Debug, thiserror::Error)]
pub enum ProtoRenderProblem {
    #[error("{file_name} declares the package {package}")]
    InvalidPackage { file_name: String, package: String },
    #[error("protobuf file {file_name} uses unsupported syntax {syntax}")]
    UnsupportedProtoSyntax { file_name: String, syntax: String },

    #[error("the type reference {reference} names no type of the set")]
    UnknownReference { reference: String },

    #[error("field {field_number} of {message_name} has an unsupported declaration")]
    InvalidMessageField {
        message_name: String,
        field_number: i32,
    },

    #[error("the message id enum {enum_name} is missing")]
    MissingMessageIdEnum { enum_name: &'static str },

    /// An enum named like a message id enum is neither a message family nor one of
    /// the enums known to hold ids of messages that demos do not carry.
    #[error("{enum_name} looks like a message id enum but is not a known message family")]
    UnknownMessageIdEnum { enum_name: String },

    #[error("message id {message_id} has no native catalog entry")]
    MissingMessageCatalogEntry { message_id: u32 },

    #[error("native catalog id {message_id} has no protocol declaration")]
    UnexpectedMessageCatalogEntry { message_id: u32 },

    #[error("message id {message_id} resolves to absent protobuf type {type_name}")]
    MissingMessagePayload { message_id: u32, type_name: String },

    #[error("message id {message_id} is used by both {first_value_name} and {second_value_name}")]
    DuplicateMessageId {
        message_id: u32,
        first_value_name: String,
        second_value_name: String,
    },

    #[error("message id {value_name} has invalid wire number {message_id}")]
    InvalidMessageId { value_name: String, message_id: i32 },

    #[error("the proto set {module_name} has no engine message {value_name}")]
    MissingEngineMessage {
        value_name: &'static str,
        module_name: String,
    },

    #[error(
        "{value_name} has different message ids in {first_module_name} and {second_module_name}"
    )]
    EngineMessageIdMismatch {
        value_name: &'static str,
        first_module_name: String,
        second_module_name: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum TypeRenderProblem {
    /// Two types of one type set have one Rust name, as a top-level `A__B` and a
    /// nested `A::B` do.
    #[error("{first_type_name} and {second_type_name} both have the Rust name {rust_name}")]
    DuplicateRustName {
        rust_name: String,
        first_type_name: String,
        second_type_name: String,
    },
}
