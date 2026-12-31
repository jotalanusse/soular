use std::error::Error;
use std::process::ExitCode;

use serde::{Serialize, Serializer};
use soular_corpus::CorpusError;
use soular_demo::DemoError;
use soular_demo::frames::ContainerError;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct InspectError {
    pub(crate) code: ErrorCode,
    pub(crate) message: String,
}

impl InspectError {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn with_sources(code: ErrorCode, error: &dyn Error) -> Self {
        let mut message = error.to_string();
        let mut source = error.source();
        while let Some(cause) = source {
            message.push_str(": ");
            message.push_str(&cause.to_string());
            source = cause.source();
        }
        Self::new(code, message)
    }

    pub(crate) fn exit_status(&self) -> ExitStatus {
        self.code.exit_status()
    }
}

impl From<CorpusError> for InspectError {
    fn from(error: CorpusError) -> Self {
        let code = match error {
            CorpusError::ManifestUnreadable { .. } => ErrorCode::ManifestUnreadable,
            CorpusError::InvalidManifest { .. }
            | CorpusError::DuplicateMatchId { .. }
            | CorpusError::DuplicateSha256 { .. }
            | CorpusError::MissingDemo { .. } => ErrorCode::InvalidManifest,
            CorpusError::DemoUnreadable { .. } | CorpusError::MissingRequiredDemo { .. } => {
                ErrorCode::DemoUnreadable
            }
            CorpusError::InvalidSelection { .. } | CorpusError::Jobs(_) => ErrorCode::InvalidUsage,
        };
        Self::with_sources(code, &error)
    }
}

impl From<DemoError> for InspectError {
    fn from(error: DemoError) -> Self {
        let code = match &error {
            DemoError::DemoUnreadable { .. }
            | DemoError::Container(ContainerError::InputUnreadable { .. }) => {
                ErrorCode::DemoUnreadable
            }
            DemoError::Container(_)
            | DemoError::MissingFileHeader { .. }
            | DemoError::NoFrames
            | DemoError::Decode { .. }
            | DemoError::InvalidPacketFrame { .. }
            | DemoError::InvalidFullPacketPosition { .. }
            | DemoError::NoFullPacketAtOrBefore { .. }
            | DemoError::NoSignonTables
            | DemoError::SignonTablesUnreadable { .. }
            | DemoError::NoEntities
            | DemoError::EntitiesUnreadable { .. }
            | DemoError::MissingSchema { .. }
            | DemoError::InvalidMessageList { .. }
            | DemoError::Entity { .. }
            | DemoError::StringTable { .. }
            | DemoError::DecodeMessage { .. }
            | DemoError::MissingGameVersion => ErrorCode::InvalidDemo,
            DemoError::UnknownGameVersion { .. } => ErrorCode::UnsupportedGameVersion,
            DemoError::AfterError | DemoError::NoPendingBody => ErrorCode::InternalError,
            DemoError::UnknownMessageType { .. } => ErrorCode::UnknownMessageType,
            DemoError::UnqualifiedMessageType { .. } => ErrorCode::UnqualifiedMessageType,
        };
        Self::with_sources(code, &error)
    }
}

impl From<ContainerError> for InspectError {
    fn from(error: ContainerError) -> Self {
        DemoError::from(error).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorCode {
    InvalidUsage,
    ManifestUnreadable,
    InvalidManifest,
    DemoUnreadable,
    InvalidDemo,
    UnsupportedGameVersion,
    UnknownTable,
    UnknownClass,
    UnknownEntity,
    UnknownMessageType,
    UnqualifiedMessageType,
    OutputUnwritable,
    InternalError,
}

impl ErrorCode {
    pub(crate) const ALL: &[Self] = &[
        Self::InvalidUsage,
        Self::ManifestUnreadable,
        Self::InvalidManifest,
        Self::DemoUnreadable,
        Self::InvalidDemo,
        Self::UnsupportedGameVersion,
        Self::UnknownTable,
        Self::UnknownClass,
        Self::UnknownEntity,
        Self::UnknownMessageType,
        Self::UnqualifiedMessageType,
        Self::OutputUnwritable,
        Self::InternalError,
    ];

    pub(crate) fn exit_status(self) -> ExitStatus {
        match self {
            Self::InvalidUsage => ExitStatus::UsageError,
            Self::ManifestUnreadable
            | Self::InvalidManifest
            | Self::DemoUnreadable
            | Self::InvalidDemo
            | Self::UnsupportedGameVersion
            | Self::UnknownTable
            | Self::UnknownClass
            | Self::UnknownEntity
            | Self::UnknownMessageType
            | Self::UnqualifiedMessageType
            | Self::OutputUnwritable
            | Self::InternalError => ExitStatus::RuntimeError,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::InvalidUsage => "INVALID_USAGE",
            Self::ManifestUnreadable => "MANIFEST_UNREADABLE",
            Self::InvalidManifest => "INVALID_MANIFEST",
            Self::DemoUnreadable => "DEMO_UNREADABLE",
            Self::InvalidDemo => "INVALID_DEMO",
            Self::UnsupportedGameVersion => "UNSUPPORTED_GAME_VERSION",
            Self::UnknownTable => "UNKNOWN_TABLE",
            Self::UnknownClass => "UNKNOWN_CLASS",
            Self::UnknownEntity => "UNKNOWN_ENTITY",
            Self::UnknownMessageType => "UNKNOWN_MESSAGE_TYPE",
            Self::UnqualifiedMessageType => "UNQUALIFIED_MESSAGE_TYPE",
            Self::OutputUnwritable => "OUTPUT_UNWRITABLE",
            Self::InternalError => "INTERNAL_ERROR",
        }
    }

    pub(crate) fn meaning(self) -> &'static str {
        match self {
            Self::InvalidUsage => "The command line is invalid",
            Self::ManifestUnreadable => "The corpus manifest could not be read",
            Self::InvalidManifest => {
                "The corpus manifest does not parse or breaks a rule, such as a duplicate entry"
            }
            Self::DemoUnreadable => "A demo file could not be opened or read",
            Self::InvalidDemo => "A demo file is malformed",
            Self::UnsupportedGameVersion => {
                "The demo's game version has no imported proto set; import that game version"
            }
            Self::UnknownTable => "The demo has no string table with the requested name",
            Self::UnknownClass => "The demo has no entity class with the requested name",
            Self::UnknownEntity => "No entity has the requested index at the requested tick",
            Self::UnknownMessageType => "No message id has the requested message type",
            Self::UnqualifiedMessageType => {
                "The native message association does not uniquely qualify the requested type"
            }
            Self::OutputUnwritable => "The output could not be serialized or written",
            Self::InternalError => "A bug in soular-inspect; the demo is not at fault",
        }
    }
}

impl Serialize for ErrorCode {
    fn serialize<Target: Serializer>(
        &self,
        serializer: Target,
    ) -> Result<Target::Ok, Target::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExitStatus {
    Success,
    RuntimeError,
    UsageError,
    CheckFailed,
}

impl ExitStatus {
    pub(crate) const ALL: &[Self] = &[
        Self::Success,
        Self::RuntimeError,
        Self::UsageError,
        Self::CheckFailed,
    ];

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::RuntimeError => 1,
            Self::UsageError => 2,
            Self::CheckFailed => 3,
        }
    }

    pub(crate) fn meaning(self) -> &'static str {
        match self {
            Self::Success => "The command succeeded",
            Self::RuntimeError => "The command failed; the error code says why",
            Self::UsageError => "The command line is invalid",
            Self::CheckFailed => "A check ran and found a problem",
        }
    }
}

impl From<ExitStatus> for ExitCode {
    fn from(status: ExitStatus) -> Self {
        Self::from(status.code())
    }
}
