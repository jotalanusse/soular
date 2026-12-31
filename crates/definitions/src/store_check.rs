use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::PathBuf;

use soular_ids::Sha256;

use crate::proto_text::render_proto_file;
use crate::{
    DataKind, DefinitionsError, DescriptorOptions, ErrorChain, ExtractedProtoSet, FieldTypes,
    GameDataStore, GameplayStore, MessageCatalog, NamedKind, NativeFieldPathCodebook,
    NativeMessageSource, ProtoSetBundle, ProtoSourceBundle, QuantizedFloatAlias, SchemaBundle,
    StoreFileKind, StoredSendTables, TypeSet, VersionEntry, VersionTable, canonical_json,
    version_path,
};

/// A stored file a version or a bundle names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoreReference {
    pub kind: StoreFileKind,
    /// The name the file is stored under: the proto path of a proto text,
    /// [`NamedKind::proto_descriptor_name`] of it for a proto descriptor, and
    /// [`DataKind::file_name`] for every other kind.
    pub name: String,
    pub sha256: Sha256,
}

impl StoreReference {
    /// A file of a kind stored under the kind's own file name.
    pub fn new(kind: DataKind, sha256: Sha256) -> Self {
        Self {
            kind: StoreFileKind::Data(kind),
            name: kind.file_name(),
            sha256,
        }
    }

    pub fn proto_text(proto_path: &str, sha256: Sha256) -> Self {
        Self {
            kind: StoreFileKind::Named(NamedKind::ProtoText),
            name: proto_path.to_owned(),
            sha256,
        }
    }

    pub fn proto_descriptor(proto_path: &str, sha256: Sha256) -> Self {
        Self {
            kind: StoreFileKind::Named(NamedKind::ProtoDescriptor),
            name: NamedKind::proto_descriptor_name(proto_path),
            sha256,
        }
    }
}

#[derive(Debug)]
pub enum StoreProblem {
    Unreadable {
        source: DefinitionsError,
    },
    NotCanonical {
        path: PathBuf,
    },
    Missing {
        reference: StoreReference,
        referenced_by: PathBuf,
    },
    Unreferenced {
        path: PathBuf,
    },
}

impl fmt::Display for StoreProblem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable { source } => write!(formatter, "{}", ErrorChain(source)),
            Self::NotCanonical { path } => {
                write!(formatter, "{} is not in its canonical form", path.display())
            }
            Self::Missing {
                reference,
                referenced_by,
            } => write!(
                formatter,
                "{} names the {} {}, which is not stored",
                referenced_by.display(),
                reference.kind,
                reference.sha256
            ),
            Self::Unreferenced { path } => {
                write!(
                    formatter,
                    "{} is not used by any game version",
                    path.display()
                )
            }
        }
    }
}

#[derive(Debug)]
pub struct StoreCheck {
    pub game_version_count: usize,
    pub stored_file_count: usize,
    pub problems: Vec<StoreProblem>,
}

impl VersionEntry {
    pub fn references(&self) -> impl Iterator<Item = StoreReference> + '_ {
        [
            StoreReference::new(DataKind::ProtoSet, self.proto_set_sha256),
            StoreReference::new(DataKind::TypeSet, self.type_set_sha256),
            StoreReference::new(DataKind::SchemaBundle, self.schema_bundle_sha256),
            StoreReference::new(DataKind::Aliases, self.aliases_sha256),
            StoreReference::new(DataKind::ProtoSource, self.proto_source_sha256),
            StoreReference::new(DataKind::MessageCatalog, self.message_catalog_sha256),
            StoreReference::new(DataKind::FieldPathSource, self.field_path_source_sha256),
        ]
        .into_iter()
        .chain(
            self.message_sources_sha256
                .iter()
                .map(|sha256| StoreReference::new(DataKind::MessageSource, *sha256)),
        )
    }
}

impl SchemaBundle {
    pub fn references(&self) -> [StoreReference; 2] {
        [
            StoreReference::new(DataKind::SendTables, self.send_tables_sha256),
            StoreReference::new(DataKind::FieldTypes, self.field_types_sha256),
        ]
    }
}

impl ProtoSetBundle {
    pub fn references(&self) -> impl Iterator<Item = StoreReference> + '_ {
        self.files.iter().flat_map(|(proto_path, reference)| {
            [
                StoreReference::proto_descriptor(proto_path, reference.descriptor_sha256),
                StoreReference::proto_text(proto_path, reference.text_sha256),
            ]
        })
    }
}

impl GameDataStore {
    /// The store files a bundle lists; empty for a kind that is not a bundle.
    pub fn bundle_parts(
        &self,
        bundle: &StoreReference,
    ) -> Result<Vec<StoreReference>, DefinitionsError> {
        let kind = match bundle.kind {
            StoreFileKind::Named(_) => return Ok(Vec::new()),
            StoreFileKind::Data(kind) => kind,
        };
        Ok(match kind {
            DataKind::ProtoSource => {
                let source = ProtoSourceBundle::from_store(self, &bundle.sha256)?;
                let mut references = vec![
                    StoreReference::new(DataKind::ProtoSet, source.proto_set_sha256),
                    StoreReference::new(DataKind::ProtoOptions, source.descriptor_options_sha256),
                ];
                references.extend(source.libraries.iter().flat_map(|library| {
                    library.descriptors.iter().map(|descriptor| {
                        StoreReference::proto_descriptor(
                            &descriptor.file_name,
                            descriptor.descriptor_sha256,
                        )
                    })
                }));
                references
            }
            DataKind::MessageSource => {
                let source: NativeMessageSource = self.read_json(kind, &bundle.sha256)?;
                source
                    .candidates
                    .iter()
                    .filter_map(|candidate| {
                        let witness = match &candidate.payload {
                            crate::NativeMessagePayload::Protobuf(witness) => witness,
                            crate::NativeMessagePayload::Adapter { underlying, .. } => underlying,
                            crate::NativeMessagePayload::Unresolved { .. } => return None,
                        };
                        Some(StoreReference::proto_descriptor(
                            &witness.file_name,
                            witness.descriptor_sha256,
                        ))
                    })
                    .collect()
            }
            DataKind::ProtoSet => ProtoSetBundle::from_store(self, &bundle.sha256)?
                .references()
                .collect(),
            DataKind::SchemaBundle => SchemaBundle::from_store(self, &bundle.sha256)?
                .references()
                .to_vec(),
            DataKind::ProtoOptions
            | DataKind::MessageCatalog
            | DataKind::FieldPathSource
            | DataKind::SendTables
            | DataKind::FieldTypes
            | DataKind::Aliases
            | DataKind::TypeSet => Vec::new(),
        })
    }

    /// Every store file and bundle a version uses, bundles before their parts.
    pub fn version_files(
        &self,
        entry: &VersionEntry,
    ) -> Result<Vec<StoreReference>, DefinitionsError> {
        let mut files = Vec::new();
        let mut seen = BTreeSet::new();
        let mut active = BTreeSet::new();
        let mut waiting: Vec<_> = entry
            .references()
            .map(|reference| (reference, false))
            .collect();
        while let Some((reference, is_expanded)) = waiting.pop() {
            if is_expanded {
                active.remove(&reference);
                seen.insert(reference.clone());
                files.push(reference);
                continue;
            }
            if seen.contains(&reference) {
                continue;
            }
            if !active.insert(reference.clone()) {
                return Err(DefinitionsError::CyclicStoreReference {
                    kind: reference.kind,
                    sha256: reference.sha256,
                });
            }
            let parts = self.bundle_parts(&reference)?;
            waiting.push((reference, true));
            waiting.extend(parts.into_iter().map(|part| (part, false)));
        }
        files.reverse();
        Ok(files)
    }

    /// Checks the whole of `stores/definitions/`: every definitions manifest and store file in its
    /// canonical form, every reference stored, every stored file used.
    pub fn check(&self) -> Result<StoreCheck, DefinitionsError> {
        let mut problems = Vec::new();
        let versions = self.read_versions(&mut problems)?;
        let referenced = self.referenced_paths(&versions, &mut problems);
        let mut stored_file_count = 0;
        for kind in StoreFileKind::all() {
            for path in self.entries(kind)? {
                stored_file_count += 1;
                let Some(sha256) = kind.sha256_of(&path) else {
                    problems.push(StoreProblem::Unreferenced { path });
                    continue;
                };
                if !referenced.contains(&path) {
                    problems.push(StoreProblem::Unreferenced { path });
                    continue;
                }
                let kind = match kind {
                    StoreFileKind::Named(_) => {
                        if let Err(source) = soular_store::read_verified(&path, sha256, None) {
                            problems.push(StoreProblem::Unreadable {
                                source: source.into(),
                            });
                        }
                        continue;
                    }
                    StoreFileKind::Data(kind) => kind,
                };
                match self.is_canonical(kind, &sha256) {
                    Ok(true) => {}
                    Ok(false) => problems.push(StoreProblem::NotCanonical { path }),
                    Err(source) => problems.push(StoreProblem::Unreadable { source }),
                }
            }
        }
        for path in self.manifest_partials()? {
            problems.push(StoreProblem::Unreferenced { path });
        }
        match GameplayStore::new(self.stores().root()).audit(&versions) {
            Ok((gameplay_file_count, unused)) => {
                stored_file_count += gameplay_file_count;
                problems.extend(
                    unused
                        .into_iter()
                        .map(|path| StoreProblem::Unreferenced { path }),
                );
            }
            Err(source) => problems.push(StoreProblem::Unreadable { source }),
        }
        Ok(StoreCheck {
            game_version_count: versions.entries().len(),
            stored_file_count,
            problems,
        })
    }

    /// The store files no game version uses, which `game-data gc` deletes; the
    /// problems instead when a reference cannot be followed, since then nothing is
    /// safe to delete.
    pub fn unreferenced_files(
        &self,
    ) -> Result<Result<Vec<PathBuf>, Vec<StoreProblem>>, DefinitionsError> {
        let mut problems = Vec::new();
        let versions = self.read_versions(&mut problems)?;
        if versions.entries().is_empty() {
            return Err(DefinitionsError::NoGameVersions);
        }
        let referenced = self.referenced_paths(&versions, &mut problems);
        if !problems.is_empty() {
            return Ok(Err(problems));
        }
        let mut unreferenced = self.manifest_partials()?;
        for kind in StoreFileKind::all() {
            for path in self.entries(kind)? {
                if kind.sha256_of(&path).is_none() || !referenced.contains(&path) {
                    unreferenced.push(path);
                }
            }
        }
        match GameplayStore::new(self.stores().root()).audit(&versions) {
            Ok((_, unused)) => unreferenced.extend(unused),
            Err(source) => return Ok(Err(vec![StoreProblem::Unreadable { source }])),
        }
        Ok(Ok(unreferenced))
    }

    fn manifest_partials(&self) -> Result<Vec<PathBuf>, DefinitionsError> {
        let versions = self.stores().versions();
        soular_store::partial_files(&versions).map_err(|source| DefinitionsError::FileUnreadable {
            path: versions,
            source,
        })
    }

    fn read_versions(
        &self,
        problems: &mut Vec<StoreProblem>,
    ) -> Result<VersionTable, DefinitionsError> {
        let versions = VersionTable::from_directory(self.stores().root())?;
        for &game_version in versions.entries().keys() {
            let path = version_path(self.stores().root(), game_version);
            let manifest = crate::data::DefinitionsManifest::read(&path, game_version)?;
            let bytes =
                std::fs::read(&path).map_err(|source| DefinitionsError::FileUnreadable {
                    path: path.clone(),
                    source,
                })?;
            if canonical_json(&manifest)?.as_bytes() != bytes.as_slice() {
                problems.push(StoreProblem::NotCanonical { path });
            }
        }
        Ok(versions)
    }

    fn referenced_paths(
        &self,
        versions: &VersionTable,
        problems: &mut Vec<StoreProblem>,
    ) -> BTreeSet<PathBuf> {
        let mut referenced = BTreeSet::new();
        let mut waiting = VecDeque::new();
        for (game_version, entry) in versions.entries() {
            for reference in entry.references() {
                waiting.push_back((reference, version_path(self.stores().root(), *game_version)));
            }
        }
        while let Some((reference, referenced_by)) = waiting.pop_front() {
            let path = match self.reference_path(&reference) {
                Ok(path) => path,
                Err(source) => {
                    problems.push(StoreProblem::Unreadable {
                        source: source.into(),
                    });
                    continue;
                }
            };
            if !referenced.insert(path.clone()) {
                continue;
            }
            if !path.is_file() {
                problems.push(StoreProblem::Missing {
                    reference,
                    referenced_by,
                });
                continue;
            }
            match self.bundle_parts(&reference) {
                Ok(parts) => waiting.extend(parts.into_iter().map(|part| (part, path.clone()))),
                Err(source) => problems.push(StoreProblem::Unreadable { source }),
            }
        }
        referenced
    }

    fn is_canonical(&self, kind: DataKind, sha256: &Sha256) -> Result<bool, DefinitionsError> {
        let bytes = self.read(kind, sha256)?;
        let canonical = match kind {
            DataKind::ProtoSource => canonical_json(&ProtoSourceBundle::from_store(self, sha256)?)?,
            DataKind::ProtoOptions => {
                canonical_json(&self.read_json::<DescriptorOptions>(kind, sha256)?)?
            }
            DataKind::MessageCatalog => {
                canonical_json(&self.read_json::<MessageCatalog>(kind, sha256)?)?
            }
            DataKind::MessageSource => {
                canonical_json(&self.read_json::<NativeMessageSource>(kind, sha256)?)?
            }
            DataKind::FieldPathSource => {
                canonical_json(&self.read_json::<NativeFieldPathCodebook>(kind, sha256)?)?
            }
            DataKind::SendTables => StoredSendTables::from_store(self, sha256)?.to_json()?,
            DataKind::FieldTypes => FieldTypes::from_store(self, sha256)?.to_json()?,
            DataKind::Aliases => {
                canonical_json(&self.read_json::<Vec<QuantizedFloatAlias>>(kind, sha256)?)?
            }
            DataKind::TypeSet => TypeSet::from_store(self, sha256)?.to_json()?,
            DataKind::ProtoSet => {
                let bundle = ProtoSetBundle::from_store(self, sha256)?;
                if !self.has_rendered_texts(sha256, &bundle)? {
                    return Ok(false);
                }
                canonical_json(&bundle)?
            }
            DataKind::SchemaBundle => canonical_json(&SchemaBundle::from_store(self, sha256)?)?,
        };
        Ok(canonical.as_bytes() == bytes.as_slice())
    }

    fn has_rendered_texts(
        &self,
        sha256: &Sha256,
        bundle: &ProtoSetBundle,
    ) -> Result<bool, DefinitionsError> {
        let set = ExtractedProtoSet::from_store(self, sha256)?;
        let texts: BTreeMap<&str, &Sha256> = bundle
            .files
            .iter()
            .map(|(path, reference)| (path.as_str(), &reference.text_sha256))
            .collect();
        for decoded in &set.descriptor_set()?.file {
            let Some(text_sha256) = texts.get(decoded.name()) else {
                return Ok(false);
            };
            let text = self.read_named(NamedKind::ProtoText, decoded.name(), text_sha256)?;
            if text != render_proto_file(decoded).as_bytes() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use prost::Message;
    use prost_types::FileDescriptorProto;
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;
    use crate::{ExtractedProtoFile, OLDEST_SUPPORTED_GAME_VERSION, ROOT_PROTO_FILES};

    struct WrittenStore {
        scratch: TemporaryDirectory,
        store: GameDataStore,
        entry: VersionEntry,
    }

    impl WrittenStore {
        fn version_path(&self) -> PathBuf {
            version_path(self.scratch.path(), OLDEST_SUPPORTED_GAME_VERSION)
        }

        fn write_entry(&self, entry: VersionEntry) -> TestResult {
            VersionTable::default().write_entry(
                self.scratch.path(),
                OLDEST_SUPPORTED_GAME_VERSION,
                entry,
            )?;
            Ok(())
        }
    }

    fn written_store(name: &str) -> TestResult<WrittenStore> {
        let scratch = TemporaryDirectory::new(name)?;
        let store = GameDataStore::new(scratch.path());
        let proto_files = ROOT_PROTO_FILES.iter().map(|root| {
            let file_name = format!("{root}.proto");
            let descriptor = FileDescriptorProto {
                name: Some(file_name.clone()),
                syntax: Some("proto2".to_owned()),
                ..FileDescriptorProto::default()
            }
            .encode_to_vec();
            ExtractedProtoFile {
                name: file_name,
                library: "client.dll".to_owned(),
                descriptor,
            }
        });
        let schema = SchemaBundle {
            send_tables_sha256: StoredSendTables::new(None, Vec::new(), Vec::new())
                .write_to_store(&store)?
                .sha256,
            field_types_sha256: FieldTypes(Vec::new()).write_to_store(&store)?.sha256,
        };
        let aliases: Vec<QuantizedFloatAlias> = Vec::new();
        let proto_set_sha256 = ExtractedProtoSet::from_descriptors(proto_files)?
            .write_to_store(&store)?
            .sha256;
        let descriptor_options_sha256 = store
            .write(
                DataKind::ProtoOptions,
                canonical_json(&DescriptorOptions::default())?.as_bytes(),
            )?
            .sha256;
        let codebook = NativeFieldPathCodebook {
            source_sha256: proto_set_sha256,
            family_sha256: proto_set_sha256,
            family_source_sha256: proto_set_sha256,
            name_table_rva: 0,
            handler_table_rva: 0,
            weight_initializer_rva: 0,
            max_depth: 0,
            functions: BTreeMap::new(),
            operations: Vec::new(),
        };
        let entry = VersionEntry {
            proto_set_sha256,
            proto_source_sha256: ProtoSourceBundle {
                proto_set_sha256,
                descriptor_options_sha256,
                libraries: Vec::new(),
            }
            .write_to_store(&store)?
            .sha256,
            message_catalog_sha256: store
                .write(
                    DataKind::MessageCatalog,
                    canonical_json(&MessageCatalog::default())?.as_bytes(),
                )?
                .sha256,
            message_sources_sha256: Vec::new(),
            field_path_source_sha256: store
                .write(
                    DataKind::FieldPathSource,
                    canonical_json(&codebook)?.as_bytes(),
                )?
                .sha256,
            type_set_sha256: TypeSet::default().write_to_store(&store)?.sha256,
            schema_bundle_sha256: schema.write_to_store(&store)?.sha256,
            aliases_sha256: store
                .write(DataKind::Aliases, canonical_json(&aliases)?.as_bytes())?
                .sha256,
            library_manifest_id: "1".parse()?,
        };
        let written = WrittenStore {
            scratch,
            store,
            entry,
        };
        written.write_entry(written.entry.clone())?;
        Ok(written)
    }

    #[test]
    fn a_store_written_by_its_writers_has_no_problem() -> TestResult {
        let written = written_store("definitions-check-valid")?;
        let check = written.store.check()?;
        let problems: Vec<String> = check.problems.iter().map(ToString::to_string).collect();
        assert!(problems.is_empty(), "{problems:#?}");
        assert_eq!(check.game_version_count, 1);
        assert_eq!(check.stored_file_count, ROOT_PROTO_FILES.len() * 2 + 10);
        Ok(())
    }

    #[test]
    fn a_stored_file_whose_bytes_no_longer_match_its_name_is_unreadable() -> TestResult {
        let written = written_store("definitions-check-unreadable")?;
        let path = written
            .store
            .path(DataKind::TypeSet, &written.entry.type_set_sha256);
        soular_store::remove_object(&path)?;
        std::fs::write(&path, b"{}\n")?;
        let problems = written.store.check()?.problems;
        assert!(
            matches!(
                problems.as_slice(),
                [StoreProblem::Unreadable {
                    source: DefinitionsError::StoreRead(
                        soular_store::ReadError::Sha256Mismatch { path: found, .. }
                    )
                }] if *found == path
            ),
            "{problems:#?}"
        );
        Ok(())
    }

    #[test]
    fn a_version_file_not_in_its_canonical_form_is_reported() -> TestResult {
        let written = written_store("definitions-check-version-form")?;
        let path = written.version_path();
        let text = std::fs::read_to_string(&path)?;
        std::fs::write(&path, text.trim_end())?;
        let problems = written.store.check()?.problems;
        assert!(
            matches!(
                problems.as_slice(),
                [StoreProblem::NotCanonical { path: found }] if *found == path
            ),
            "{problems:#?}"
        );
        Ok(())
    }

    #[test]
    fn a_stored_file_not_in_its_canonical_form_is_reported() -> TestResult {
        let written = written_store("definitions-check-stored-form")?;
        let canonical = written
            .store
            .path(DataKind::TypeSet, &written.entry.type_set_sha256);
        let compact = written
            .store
            .write(DataKind::TypeSet, br#"{"enums":[],"wrappers":[]}"#)?;
        assert_eq!(
            serde_json::from_slice::<TypeSet>(
                &written.store.read(DataKind::TypeSet, &compact.sha256)?
            )?,
            TypeSet::default()
        );
        soular_store::remove_object(&canonical)?;
        written.write_entry(VersionEntry {
            type_set_sha256: compact.sha256,
            ..written.entry.clone()
        })?;
        let path = written.store.path(DataKind::TypeSet, &compact.sha256);
        let problems = written.store.check()?.problems;
        assert!(
            matches!(
                problems.as_slice(),
                [StoreProblem::NotCanonical { path: found }] if *found == path
            ),
            "{problems:#?}"
        );
        Ok(())
    }

    #[test]
    fn a_reference_to_a_file_that_is_not_stored_is_missing() -> TestResult {
        let written = written_store("definitions-check-missing")?;
        let aliases = StoreReference::new(DataKind::Aliases, written.entry.aliases_sha256);
        soular_store::remove_object(&written.store.reference_path(&aliases)?)?;
        let problems = written.store.check()?.problems;
        assert!(
            matches!(
                problems.as_slice(),
                [StoreProblem::Missing { reference, referenced_by }]
                    if *reference == aliases && *referenced_by == written.version_path()
            ),
            "{problems:#?}"
        );
        Ok(())
    }

    #[test]
    fn a_stored_file_no_version_uses_is_unreferenced() -> TestResult {
        let written = written_store("definitions-check-unreferenced")?;
        let unused = written.store.write(DataKind::Aliases, b"[\n  {}\n]\n")?;
        let path = written.store.path(DataKind::Aliases, &unused.sha256);
        let problems = written.store.check()?.problems;
        assert!(
            matches!(
                problems.as_slice(),
                [StoreProblem::Unreferenced { path: found }] if *found == path
            ),
            "{problems:#?}"
        );
        Ok(())
    }

    #[test]
    fn a_store_written_by_its_writers_has_no_unreferenced_file() -> TestResult {
        let written = written_store("definitions-gc-valid")?;
        let unreferenced = written.store.unreferenced_files()?;
        assert!(
            matches!(&unreferenced, Ok(paths) if paths.is_empty()),
            "{unreferenced:#?}"
        );
        Ok(())
    }

    #[test]
    fn an_unused_stored_file_is_the_only_unreferenced_file() -> TestResult {
        let written = written_store("definitions-gc-unused")?;
        let unused = written.store.write(DataKind::Aliases, b"[\n  {}\n]\n")?;
        let path = written.store.path(DataKind::Aliases, &unused.sha256);
        let unreferenced = written.store.unreferenced_files()?;
        assert!(
            matches!(&unreferenced, Ok(paths) if *paths == [path]),
            "{unreferenced:#?}"
        );
        Ok(())
    }

    #[test]
    fn a_partial_file_left_anywhere_in_the_store_is_unreferenced() -> TestResult {
        let written = written_store("definitions-check-partial")?;
        let version_directory = written
            .version_path()
            .parent()
            .ok_or("no parent")?
            .to_owned();
        let mut partials = vec![
            version_directory.join(".tmpAbC123.partial"),
            written
                .store
                .path(DataKind::Aliases, &written.entry.aliases_sha256)
                .with_file_name(".tmpDeF456.partial"),
        ];
        for path in &partials {
            std::fs::create_dir_all(path.parent().ok_or("no parent")?)?;
            std::fs::write(path, b"")?;
        }
        partials.sort();
        let problems = written.store.check()?.problems;
        assert_eq!(problems.len(), partials.len(), "{problems:#?}");
        for partial in &partials {
            assert!(
                problems.iter().any(
                    |problem| matches!(problem, StoreProblem::Unreferenced { path } if path == partial)
                ),
                "{}: {problems:#?}",
                partial.display()
            );
        }
        let mut unreferenced = written
            .store
            .unreferenced_files()?
            .map_err(|problems| format!("{problems:#?}"))?;
        unreferenced.sort();
        assert_eq!(unreferenced, partials);
        Ok(())
    }

    #[test]
    fn a_reference_that_cannot_be_followed_lists_problems_and_no_file() -> TestResult {
        let written = written_store("definitions-gc-missing")?;
        let aliases = written
            .store
            .path(DataKind::Aliases, &written.entry.aliases_sha256);
        soular_store::remove_object(&aliases)?;
        written.store.write(DataKind::Aliases, b"[\n  {}\n]\n")?;
        let unreferenced = written.store.unreferenced_files()?;
        assert!(
            matches!(
                unreferenced.as_ref().map_err(Vec::as_slice),
                Err([StoreProblem::Missing { referenced_by, .. }])
                    if *referenced_by == written.version_path()
            ),
            "{unreferenced:#?}"
        );
        Ok(())
    }

    fn message_source(file_name: &str, descriptor_sha256: Sha256) -> NativeMessageSource {
        let sha256 = Sha256::from_content(b"library");
        NativeMessageSource {
            library_name: "client.dll".to_owned(),
            library_sha256: sha256,
            layout: crate::NativeMessageLayout::MsvcNetMessageProtobufX64,
            family_sha256: sha256,
            family_source_sha256: sha256,
            transport: None,
            candidates: vec![crate::NativeMessageCandidate {
                message_id: 1,
                template_name: String::new(),
                declared_payload_type: String::new(),
                template_arguments: Vec::new(),
                rtti: crate::NativeMessageRtti {
                    type_descriptor_rva: 0,
                    name_rva: 0,
                    hierarchy_rvas: Vec::new(),
                    base_type_names: Vec::new(),
                    subobjects: Vec::new(),
                },
                id_getter: crate::NativeMessageIdGetter {
                    vtable_slot: 0,
                    function_rva: 0,
                    jump_chain_rvas: Vec::new(),
                    value: 1,
                },
                registrations: Vec::new(),
                payload: crate::NativeMessagePayload::Protobuf(crate::ProtoPayloadWitness {
                    type_name: "CMsgWitness".to_owned(),
                    file_name: file_name.to_owned(),
                    descriptor_sha256,
                    descriptor_table_rva: 0,
                    message_indices: vec![0],
                    postorder_index: 0,
                    factory_rvas: Vec::new(),
                    primary_vtable_rva: 0,
                    protobuf_vtable_rva: 0,
                    protobuf_offset_bytes: 0,
                    proto_getter_rva: 0,
                    const_proto_getter_rva: 0,
                    type_name_getter_rva: 0,
                    metadata_getter_rva: 0,
                    metadata_helper_rva: 0,
                    metadata_consumer_rva: 0,
                    metadata_postorder_rva: 0,
                    metadata_tls_directory_rva: 0,
                    metadata_tls_index_rva: 0,
                    metadata_tls_offset_bytes: 0,
                    metadata_array_rva: 0,
                    metadata_count: 0,
                }),
            }],
        }
    }

    #[test]
    fn a_descriptor_only_a_message_source_names_is_referenced() -> TestResult {
        let written = written_store("definitions-gc-witness")?;
        let file_name = "witness.proto";
        let descriptor = written.store.write_named(
            NamedKind::ProtoDescriptor,
            &NamedKind::proto_descriptor_name(file_name),
            &FileDescriptorProto {
                name: Some(file_name.to_owned()),
                ..FileDescriptorProto::default()
            }
            .encode_to_vec(),
        )?;
        let source = written.store.write(
            DataKind::MessageSource,
            canonical_json(&message_source(file_name, descriptor.sha256))?.as_bytes(),
        )?;
        written.write_entry(VersionEntry {
            message_sources_sha256: vec![source.sha256],
            ..written.entry.clone()
        })?;
        let unreferenced = written.store.unreferenced_files()?;
        assert!(
            matches!(&unreferenced, Ok(paths) if paths.is_empty()),
            "{unreferenced:#?}"
        );
        let problems: Vec<String> = written
            .store
            .check()?
            .problems
            .iter()
            .map(ToString::to_string)
            .collect();
        assert!(problems.is_empty(), "{problems:#?}");
        Ok(())
    }
}
