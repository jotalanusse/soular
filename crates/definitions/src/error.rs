use std::error::Error;
use std::fmt;
use std::path::PathBuf;

use soular_ids::{GameVersion, HeroId};

#[derive(Debug, thiserror::Error)]
pub enum DefinitionsError {
    #[error(transparent)]
    InvalidObjectName(#[from] soular_store::InvalidObjectName),
    #[error(transparent)]
    StoreRead(#[from] soular_store::ReadError),
    #[error(transparent)]
    StoreWrite(#[from] soular_store::WriteError),
    #[error("cannot read {path}")]
    FileUnreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot write {path}")]
    FileUnwritable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} is not a valid game data file")]
    InvalidDataFile {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("a value cannot be written as JSON")]
    JsonUnwritable { source: serde_json::Error },
    #[error("{path} is valid JSON but not in its canonical form")]
    NotCanonical { path: PathBuf },
    #[error("{path} is the manifest of game version {found}, not {expected}")]
    GameVersionMismatch {
        path: PathBuf,
        expected: GameVersion,
        found: GameVersion,
    },
    #[error("{path} already has a different gameplay manifest")]
    GameplayManifestMismatch { path: PathBuf },
    #[error("released hero {hero} is not in the gameplay set of {path}")]
    MissingReleasedHero { path: PathBuf, hero: HeroId },
    #[error("the record {path} names another record than the one its set gives")]
    RecordIdentityMismatch { path: PathBuf },
    #[error("the {kind} {sha256} refers to itself through its bundle parts")]
    CyclicStoreReference {
        kind: crate::StoreFileKind,
        sha256: soular_ids::Sha256,
    },
    #[error("game version {game_version} is older than {oldest}, the oldest supported version")]
    UnsupportedGameVersion {
        game_version: GameVersion,
        oldest: GameVersion,
    },
    #[error("the version table names no game version")]
    NoGameVersions,
    #[error("no game version of the version table has gameplay")]
    NoGameplay,
    #[error(transparent)]
    ProtoSet(#[from] ProtoSetProblem),
    #[error(transparent)]
    TypeSet(#[from] TypeSetProblem),
}

#[derive(Debug, thiserror::Error)]
pub enum ProtoSetProblem {
    #[error("{first_library} and {second_library} carry different copies of {file_name}")]
    ProtoFileConflict {
        file_name: String,
        first_library: String,
        second_library: String,
    },

    #[error("{file_name} is needed but none of the libraries carries it")]
    MissingProtoFile { file_name: String },

    #[error("{file_name} imports itself through its imports")]
    ProtoImportCycle { file_name: String },

    #[error("the descriptor of {file_name} cannot be decoded")]
    InvalidProtoDescriptor {
        file_name: String,
        source: prost::DecodeError,
    },

    #[error("{path} is not a relative path inside a proto set")]
    InvalidProtoPath { path: String },

    #[error("the proto set names {path}, but its descriptor is {file_name}")]
    ProtoPathMismatch { path: String, file_name: String },

    #[error("{file_name} is in the proto set, but no file soular compiles needs it")]
    UnusedProtoFile { file_name: String },
}

#[derive(Debug, thiserror::Error)]
pub enum TypeSetProblem {
    /// A declared enum or wrapper type does not have a shape soular can use: an
    /// alignment that is no integer size, a name that is no identifier, or a wrapper
    /// that is not one `m_Value` number field of its kind.
    #[error("{type_name} is declared in a shape soular cannot use")]
    InvalidTypeDeclaration { type_name: String },

    #[error("the value {value_name} of {type_name} does not fit its integer type")]
    InvalidEnumValue {
        type_name: String,
        value_name: String,
    },

    #[error(
        "{type_name} is declared differently in {first_library_name} and {second_library_name}"
    )]
    TypeDefinitionMismatch {
        type_name: String,
        first_library_name: String,
        second_library_name: String,
    },
}

/// An error followed by each error that caused it, joined by ": ".
#[derive(Debug, Clone, Copy)]
pub struct ErrorChain<'error>(pub &'error dyn Error);

impl fmt::Display for ErrorChain<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)?;
        let mut cause = self.0.source();
        while let Some(error) = cause {
            write!(formatter, ": {error}")?;
            cause = error.source();
        }
        Ok(())
    }
}
