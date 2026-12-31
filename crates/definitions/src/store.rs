use std::fmt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use soular_ids::Sha256;
use soular_store::Stores;

use crate::DefinitionsError;

const JSON_EXTENSION: &str = "json";

/// The kind of a store file stored under the kind's own file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DataKind {
    ProtoOptions,
    MessageCatalog,
    MessageSource,
    FieldPathSource,
    SendTables,
    FieldTypes,
    Aliases,
    TypeSet,
    ProtoSource,
    ProtoSet,
    SchemaBundle,
}

impl DataKind {
    /// Every kind: the store files first, then the bundles that list them.
    pub const ALL: [Self; 11] = [
        Self::ProtoOptions,
        Self::MessageCatalog,
        Self::MessageSource,
        Self::FieldPathSource,
        Self::SendTables,
        Self::FieldTypes,
        Self::Aliases,
        Self::TypeSet,
        Self::ProtoSource,
        Self::ProtoSet,
        Self::SchemaBundle,
    ];

    /// The directory of the kind's files, inside the game data store.
    pub fn directory(self) -> &'static str {
        match self {
            Self::ProtoOptions => "replay/proto-options",
            Self::MessageCatalog => "replay/message-catalogs",
            Self::MessageSource => "replay/message-sources",
            Self::FieldPathSource => "replay/field-path-sources",
            Self::SendTables => "replay/send-tables",
            Self::FieldTypes => "replay/field-types",
            Self::Aliases => "replay/aliases",
            Self::TypeSet => "replay/types",
            Self::ProtoSource => "replay/proto-sources",
            Self::ProtoSet => "replay/proto-sets",
            Self::SchemaBundle => "replay/schema-bundles",
        }
    }

    pub fn file_name(self) -> String {
        format!("{}.{JSON_EXTENSION}", self.as_str().replace(' ', "-"))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProtoOptions => "proto options",
            Self::MessageCatalog => "message catalog",
            Self::MessageSource => "message source",
            Self::FieldPathSource => "field path source",
            Self::SendTables => "send tables",
            Self::FieldTypes => "field types",
            Self::Aliases => "aliases",
            Self::TypeSet => "type set",
            Self::ProtoSource => "proto source",
            Self::ProtoSet => "proto set",
            Self::SchemaBundle => "schema bundle",
        }
    }
}

impl fmt::Display for DataKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The kind of a store file stored under a name of its own: the proto path of a proto
/// text, [`proto_descriptor_name`](Self::proto_descriptor_name) of it for a proto
/// descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NamedKind {
    /// One proto file's serialized `FileDescriptorProto`, exactly as compiled into
    /// the game library.
    ProtoDescriptor,
    /// One proto file's `.proto` text, rendered from its descriptor.
    ProtoText,
}

impl NamedKind {
    pub fn proto_descriptor_name(path: &str) -> String {
        format!("{}.binpb", path.strip_suffix(".proto").unwrap_or(path))
    }

    /// The directory of the kind's files, inside the game data store.
    pub fn directory(self) -> &'static str {
        match self {
            Self::ProtoDescriptor => "replay/proto-descriptors",
            Self::ProtoText => "replay/protos",
        }
    }

    /// The file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::ProtoDescriptor => "binpb",
            Self::ProtoText => "proto",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProtoDescriptor => "proto descriptor",
            Self::ProtoText => "proto text",
        }
    }
}

/// The kind of any store file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StoreFileKind {
    Named(NamedKind),
    Data(DataKind),
}

impl StoreFileKind {
    /// Every kind: the named store files, the other store files, then the bundles.
    pub fn all() -> impl Iterator<Item = Self> {
        [NamedKind::ProtoDescriptor, NamedKind::ProtoText]
            .map(Self::Named)
            .into_iter()
            .chain(DataKind::ALL.map(Self::Data))
    }

    /// The directory of the kind's files, inside the game data store.
    pub fn directory(self) -> &'static str {
        match self {
            Self::Named(kind) => kind.directory(),
            Self::Data(kind) => kind.directory(),
        }
    }

    /// The SHA-256 a stored file of this kind is named by; `None` for a file that is
    /// not one, such as a partial file.
    pub fn sha256_of(self, path: &Path) -> Option<Sha256> {
        let extension = match self {
            Self::Named(kind) => kind.extension(),
            Self::Data(_) => JSON_EXTENSION,
        };
        if path.parent()?.extension()? != extension {
            return None;
        }
        soular_store::object_digest(path)
    }
}

impl From<DataKind> for StoreFileKind {
    fn from(kind: DataKind) -> Self {
        Self::Data(kind)
    }
}

impl From<NamedKind> for StoreFileKind {
    fn from(kind: NamedKind) -> Self {
        Self::Named(kind)
    }
}

impl fmt::Display for StoreFileKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Named(kind) => kind.as_str(),
            Self::Data(kind) => kind.as_str(),
        })
    }
}

/// The content-addressed files of a game data directory: every distinct file once,
/// named by the SHA-256 of its bytes, in a directory per [`DataKind`]. A stored file
/// never changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameDataStore {
    stores: Stores,
}

impl GameDataStore {
    pub fn new(root: &Path) -> Self {
        Self {
            stores: Stores::new(root),
        }
    }

    pub fn stores(&self) -> &Stores {
        &self.stores
    }

    fn directory(&self, kind: StoreFileKind) -> PathBuf {
        self.stores.definitions().join(kind.directory())
    }

    /// The path of a file stored under its kind's own file name. Proto texts and
    /// descriptors are stored under their proto path instead.
    pub fn path(&self, kind: DataKind, sha256: &Sha256) -> PathBuf {
        self.directory(kind.into())
            .join(kind.file_name())
            .join(sha256.to_string())
    }

    pub(crate) fn reference_path(
        &self,
        reference: &crate::StoreReference,
    ) -> Result<PathBuf, soular_store::InvalidObjectName> {
        self.named_path(reference.kind, &reference.name, reference.sha256)
    }

    pub(crate) fn named_path(
        &self,
        kind: impl Into<StoreFileKind>,
        path: &str,
        sha256: Sha256,
    ) -> Result<PathBuf, soular_store::InvalidObjectName> {
        soular_store::object_path(&self.directory(kind.into()), path, sha256)
    }

    pub fn write_named(
        &self,
        kind: impl Into<StoreFileKind>,
        path: &str,
        bytes: &[u8],
    ) -> Result<StoredFile, DefinitionsError> {
        let sha256 = Sha256::from_content(bytes);
        let is_new = soular_store::write_once(&self.named_path(kind, path, sha256)?, bytes)?;
        Ok(StoredFile { sha256, is_new })
    }

    /// Reads a file and checks that its SHA-256 is its name.
    pub fn read(&self, kind: DataKind, sha256: &Sha256) -> Result<Vec<u8>, DefinitionsError> {
        Ok(soular_store::read_verified(
            &self.path(kind, sha256),
            *sha256,
            None,
        )?)
    }

    pub fn read_named(
        &self,
        kind: impl Into<StoreFileKind>,
        name: &str,
        sha256: &Sha256,
    ) -> Result<Vec<u8>, DefinitionsError> {
        Ok(soular_store::read_verified(
            &self.named_path(kind, name, *sha256)?,
            *sha256,
            None,
        )?)
    }

    /// Reads a JSON file into `T`, checked like [`read`](Self::read).
    pub fn read_json<T: DeserializeOwned>(
        &self,
        kind: DataKind,
        sha256: &Sha256,
    ) -> Result<T, DefinitionsError> {
        let bytes = self.read(kind, sha256)?;
        serde_json::from_slice(&bytes).map_err(|source| DefinitionsError::InvalidDataFile {
            path: self.path(kind, sha256),
            source,
        })
    }

    /// Stores `bytes` under their SHA-256, unless the store holds them already.
    pub fn write(&self, kind: DataKind, bytes: &[u8]) -> Result<StoredFile, DefinitionsError> {
        let sha256 = Sha256::from_content(bytes);
        let is_new = soular_store::write_once(&self.path(kind, &sha256), bytes)?;
        Ok(StoredFile { sha256, is_new })
    }

    /// Every entry of a kind's directory, sorted: stored files, and anything else found
    /// there, such as the `.partial` file of an interrupted write.
    pub fn entries(
        &self,
        kind: impl Into<StoreFileKind>,
    ) -> Result<Vec<PathBuf>, DefinitionsError> {
        let directory = self.directory(kind.into());
        soular_store::files(&directory).map_err(|source| DefinitionsError::FileUnreadable {
            path: directory,
            source,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    pub sha256: Sha256,
    /// Whether this write added it; `false` when the store already held it.
    pub is_new: bool,
}

/// The canonical text of a JSON file programs write: `serde_json`'s pretty form with
/// a final newline. Maps must be sorted maps, so equal values give equal text.
pub fn canonical_json<T: Serialize>(value: &T) -> Result<String, DefinitionsError> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|source| DefinitionsError::JsonUnwritable { source })?;
    text.push('\n');
    Ok(text)
}

/// The `stores/` directory of the workspace this crate was built in.
pub fn workspace_stores() -> Stores {
    Stores::in_workspace(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

pub(crate) fn compact_json<T: Serialize + ?Sized>(value: &T) -> Result<String, DefinitionsError> {
    serde_json::to_string(value).map_err(|source| DefinitionsError::JsonUnwritable { source })
}

#[cfg(test)]
mod tests {
    use super::*;
    use soular_test_support::TemporaryDirectory;

    #[test]
    fn equal_bytes_are_stored_once_under_their_sha256() -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-store-once").unwrap();
        let store = GameDataStore::new(scratch.path());
        let first = store.write(DataKind::Aliases, b"[]\n")?;
        let second = store.write(DataKind::Aliases, b"[]\n")?;
        assert!(first.is_new);
        assert!(!second.is_new);
        assert_eq!(first.sha256, second.sha256);
        assert_eq!(first.sha256, Sha256::from_content(b"[]\n"));
        let path = store.path(DataKind::Aliases, &first.sha256);
        let metadata =
            std::fs::metadata(&path).map_err(|source| DefinitionsError::FileUnreadable {
                path: path.clone(),
                source,
            })?;
        assert!(metadata.permissions().readonly(), "{}", path.display());
        assert_eq!(
            store.entries(DataKind::Aliases)?,
            [store.path(DataKind::Aliases, &first.sha256)]
        );
        Ok(())
    }

    #[test]
    fn a_stored_file_changed_on_disk_is_refused() -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-store-corrupt").unwrap();
        let store = GameDataStore::new(scratch.path());
        let stored = store.write(DataKind::SendTables, b"{}\n")?;
        let path = store.path(DataKind::SendTables, &stored.sha256);
        soular_store::remove_object(&path)
            .and_then(|()| std::fs::write(&path, b"{ }\n"))
            .map_err(|source| DefinitionsError::FileUnwritable {
                path: path.clone(),
                source,
            })?;
        assert!(matches!(
            store.read(DataKind::SendTables, &stored.sha256),
            Err(DefinitionsError::StoreRead(
                soular_store::ReadError::Sha256Mismatch { .. }
            ))
        ));
        assert!(matches!(
            store.write(DataKind::SendTables, b"{}\n"),
            Err(DefinitionsError::StoreWrite(
                soular_store::WriteError::Sha256Mismatch { .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn a_partial_file_is_not_a_stored_file() -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-store-unexpected").unwrap();
        let store = GameDataStore::new(scratch.path());
        let stored = store.write(DataKind::TypeSet, b"{}\n")?;
        let mut partial = store
            .path(DataKind::TypeSet, &stored.sha256)
            .into_os_string();
        partial.push(".partial");
        std::fs::write(&partial, b"").map_err(|source| DefinitionsError::FileUnwritable {
            path: PathBuf::from(&partial),
            source,
        })?;
        let names: Vec<Option<Sha256>> = store
            .entries(DataKind::TypeSet)?
            .iter()
            .map(|path| StoreFileKind::Data(DataKind::TypeSet).sha256_of(path))
            .collect();
        assert_eq!(names, [Some(stored.sha256), None]);
        Ok(())
    }
}
