use std::collections::{BTreeMap, BTreeSet};

use prost::Message;
use prost_types::{FileDescriptorProto, FileDescriptorSet};

use soular_ids::Sha256;

use crate::data::{ProtoFileReference, ProtoSetBundle};
use crate::proto_text::render_proto_file;
use crate::store::{GameDataStore, NamedKind, StoredFile};
use crate::{DefinitionsError, ProtoSetProblem, ROOT_PROTO_FILES};

/// The proto files of one game version as its libraries carry them: each file's
/// serialized `FileDescriptorProto`, exactly as compiled into the library, for the
/// files soular compiles and everything they import, in dependency order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedProtoSet {
    files: Vec<ExtractedProtoFile>,
}

impl ExtractedProtoSet {
    /// Validates exact supplied descriptor spans before selecting roots and imports.
    /// Contradictory copies are refused, including copies from the same library.
    pub fn from_descriptors(
        descriptors: impl IntoIterator<Item = ExtractedProtoFile>,
    ) -> Result<Self, DefinitionsError> {
        let mut found: BTreeMap<String, ExtractedProtoFile> = BTreeMap::new();
        for file in descriptors {
            let decoded =
                FileDescriptorProto::decode(file.descriptor.as_slice()).map_err(|source| {
                    DefinitionsError::from(ProtoSetProblem::InvalidProtoDescriptor {
                        file_name: file.name.clone(),
                        source,
                    })
                })?;
            if decoded.name() != file.name {
                return Err(ProtoSetProblem::ProtoPathMismatch {
                    path: file.name,
                    file_name: decoded.name().to_owned(),
                }
                .into());
            }
            if let Some(earlier) = found.get(&file.name) {
                if earlier.descriptor != file.descriptor {
                    return Err(ProtoSetProblem::ProtoFileConflict {
                        file_name: file.name,
                        first_library: earlier.library.clone(),
                        second_library: file.library,
                    }
                    .into());
                }
            } else {
                found.insert(file.name.clone(), file);
            }
        }
        Ok(Self {
            files: dependency_order(&found)?,
        })
    }

    /// Reads a proto set from a store: its bundle and every file's descriptor, put
    /// in dependency order. Every file of the bundle must be one soular compiles or
    /// one of their imports, stored under its own name.
    pub fn from_store(store: &GameDataStore, sha256: &Sha256) -> Result<Self, DefinitionsError> {
        let bundle = ProtoSetBundle::from_store(store, sha256)?;
        let mut found = BTreeMap::new();
        for (path, reference) in &bundle.files {
            let descriptor = store.read_named(
                NamedKind::ProtoDescriptor,
                &NamedKind::proto_descriptor_name(path),
                &reference.descriptor_sha256,
            )?;
            let name = FileDescriptorProto::decode(descriptor.as_slice())
                .map_err(|source| {
                    DefinitionsError::from(ProtoSetProblem::InvalidProtoDescriptor {
                        file_name: path.clone(),
                        source,
                    })
                })?
                .name()
                .to_owned();
            if name != *path {
                return Err(DefinitionsError::from(ProtoSetProblem::ProtoPathMismatch {
                    path: path.clone(),
                    file_name: name,
                }));
            }
            found.insert(
                name.clone(),
                ExtractedProtoFile {
                    name,
                    library: String::new(),
                    descriptor,
                },
            );
        }
        let files = dependency_order(&found)?;
        if let Some(unused) = found
            .keys()
            .find(|name| !files.iter().any(|file| file.name == **name))
        {
            return Err(DefinitionsError::from(ProtoSetProblem::UnusedProtoFile {
                file_name: unused.clone(),
            }));
        }
        Ok(Self { files })
    }

    /// The files, in dependency order.
    pub fn files(&self) -> &[ExtractedProtoFile] {
        &self.files
    }

    pub fn raw_options(&self) -> Result<crate::DescriptorOptions, crate::DescriptorOptionsError> {
        crate::DescriptorOptions::from_files(&self.files)
    }

    /// The files decoded into a descriptor set, in dependency order. Options prost
    /// does not know (Valve's custom options) are dropped here, as normalization
    /// drops them anyway.
    pub fn descriptor_set(&self) -> Result<FileDescriptorSet, DefinitionsError> {
        let file = self
            .files
            .iter()
            .map(|file| {
                FileDescriptorProto::decode(file.descriptor.as_slice()).map_err(|source| {
                    DefinitionsError::from(ProtoSetProblem::InvalidProtoDescriptor {
                        file_name: file.name.clone(),
                        source,
                    })
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(FileDescriptorSet { file })
    }

    /// Writes the set to a store: each file's descriptor bytes unchanged, a `.proto`
    /// text copy of each file rendered from its descriptor, and the bundle listing
    /// them.
    pub fn write_to_store(&self, store: &GameDataStore) -> Result<StoredFile, DefinitionsError> {
        let mut bundle = ProtoSetBundle::default();
        for (file, decoded) in self.files.iter().zip(&self.descriptor_set()?.file) {
            let descriptor_sha256 = store
                .write_named(
                    NamedKind::ProtoDescriptor,
                    &NamedKind::proto_descriptor_name(&file.name),
                    &file.descriptor,
                )?
                .sha256;
            let text_sha256 = store
                .write_named(
                    NamedKind::ProtoText,
                    &file.name,
                    render_proto_file(decoded).as_bytes(),
                )?
                .sha256;
            bundle.files.insert(
                file.name.clone(),
                ProtoFileReference {
                    descriptor_sha256,
                    text_sha256,
                },
            );
        }
        bundle.write_to_store(store)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedProtoFile {
    pub name: String,
    pub library: String,
    pub descriptor: Vec<u8>,
}

fn dependency_order(
    found: &BTreeMap<String, ExtractedProtoFile>,
) -> Result<Vec<ExtractedProtoFile>, DefinitionsError> {
    let mut files = Vec::new();
    let mut placed = BTreeSet::new();
    for root in ROOT_PROTO_FILES {
        place(
            &format!("{root}.proto"),
            found,
            &mut placed,
            &mut files,
            &mut Vec::new(),
        )?;
    }
    Ok(files)
}

fn place(
    name: &str,
    found: &BTreeMap<String, ExtractedProtoFile>,
    placed: &mut BTreeSet<String>,
    files: &mut Vec<ExtractedProtoFile>,
    path: &mut Vec<String>,
) -> Result<(), DefinitionsError> {
    if placed.contains(name) {
        return Ok(());
    }
    if path.iter().any(|ancestor| ancestor == name) {
        return Err(DefinitionsError::from(ProtoSetProblem::ProtoImportCycle {
            file_name: name.to_owned(),
        }));
    }
    let file = found.get(name).ok_or_else(|| {
        DefinitionsError::from(ProtoSetProblem::MissingProtoFile {
            file_name: name.to_owned(),
        })
    })?;
    let descriptor = FileDescriptorProto::decode(file.descriptor.as_slice()).map_err(|source| {
        DefinitionsError::from(ProtoSetProblem::InvalidProtoDescriptor {
            file_name: name.to_owned(),
            source,
        })
    })?;
    path.push(name.to_owned());
    for dependency in &descriptor.dependency {
        place(dependency, found, placed, files, path)?;
    }
    path.pop();
    placed.insert(name.to_owned());
    files.push(file.clone());
    Ok(())
}

#[cfg(test)]
mod tests {
    use prost_types::DescriptorProto;
    use soular_test_support::TemporaryDirectory;

    use super::*;
    use crate::{normalize, normalized_set_sha256};

    fn descriptor(name: &str, dependencies: &[&str]) -> Vec<u8> {
        FileDescriptorProto {
            name: Some(name.to_owned()),
            dependency: dependencies
                .iter()
                .map(|dependency| (*dependency).to_owned())
                .collect(),
            message_type: vec![DescriptorProto {
                name: Some("CMsgTest".to_owned()),
                ..DescriptorProto::default()
            }],
            ..FileDescriptorProto::default()
        }
        .encode_to_vec()
    }

    fn supplied(name: &str, dependencies: &[&str], library: &str) -> ExtractedProtoFile {
        ExtractedProtoFile {
            name: name.to_owned(),
            library: library.to_owned(),
            descriptor: descriptor(name, dependencies),
        }
    }

    fn roots() -> Vec<ExtractedProtoFile> {
        ROOT_PROTO_FILES
            .iter()
            .map(|root| supplied(&format!("{root}.proto"), &[], "one.dll"))
            .collect()
    }

    #[test]
    fn contradictory_copies_are_refused_within_one_source_and_between_sources() {
        for library in ["one.dll", "other.dll"] {
            let first = supplied("demo.proto", &[], "one.dll");
            let second = supplied("demo.proto", &["other.proto"], library);
            assert!(matches!(
                ExtractedProtoSet::from_descriptors([first, second]),
                Err(DefinitionsError::ProtoSet(ProtoSetProblem::ProtoFileConflict { file_name, .. }))
                    if file_name == "demo.proto"
            ));
        }
    }

    #[test]
    fn equivalent_copies_preserve_the_exact_supplied_descriptor() -> Result<(), DefinitionsError> {
        let mut files = roots();
        let expected = files[0].descriptor.clone();
        files.push(files[0].clone());
        let set = ExtractedProtoSet::from_descriptors(files)?;
        assert_eq!(set.files().len(), ROOT_PROTO_FILES.len());
        assert_eq!(set.files()[0].descriptor, expected);
        Ok(())
    }

    #[test]
    fn missing_imports_and_cycles_are_refused() {
        let mut missing = roots();
        missing[0] = supplied("demo.proto", &["absent.proto"], "one.dll");
        assert!(matches!(
            ExtractedProtoSet::from_descriptors(missing),
            Err(DefinitionsError::ProtoSet(ProtoSetProblem::MissingProtoFile { file_name }))
                if file_name == "absent.proto"
        ));
        let mut cyclic = roots();
        cyclic[0] = supplied("demo.proto", &["demo.proto"], "one.dll");
        assert!(matches!(
            ExtractedProtoSet::from_descriptors(cyclic),
            Err(DefinitionsError::ProtoSet(ProtoSetProblem::ProtoImportCycle { file_name }))
                if file_name == "demo.proto"
        ));
    }

    #[test]
    fn an_undecodable_descriptor_keeps_its_decode_error_as_the_source() {
        let mut file = supplied("demo.proto", &[], "one.dll");
        file.descriptor = vec![0xff];
        let error = ExtractedProtoSet::from_descriptors([file]).unwrap_err();
        assert!(
            matches!(
                &error,
                DefinitionsError::ProtoSet(ProtoSetProblem::InvalidProtoDescriptor { file_name, .. })
                    if file_name == "demo.proto"
            ),
            "{error:?}"
        );
        let source = std::error::Error::source(&error);
        assert!(
            source.is_some_and(<dyn std::error::Error>::is::<prost::DecodeError>),
            "the source is {source:?}"
        );
    }

    #[test]
    fn mismatched_supplied_names_are_refused() {
        let mut file = supplied("demo.proto", &[], "one.dll");
        file.name = "another.proto".to_owned();
        assert!(matches!(
            ExtractedProtoSet::from_descriptors([file]),
            Err(DefinitionsError::ProtoSet(
                ProtoSetProblem::ProtoPathMismatch { .. }
            ))
        ));
    }

    #[test]
    fn every_stored_proto_set_and_its_text_copy_normalize_the_same()
    -> Result<(), Box<dyn std::error::Error>> {
        let stores = crate::workspace_stores();
        let game_data = crate::GameData::from_directory(stores.root())?;
        assert_ne!(game_data.proto_sets.len(), 0);
        for proto_set in &game_data.proto_sets {
            let module = &proto_set.module;
            let scratch =
                TemporaryDirectory::new(&format!("definitions-protos-{}", module.module_name))
                    .unwrap();
            let descriptors = ExtractedProtoSet::from_store(&game_data.store, &module.sha256)?;
            let bundle = ProtoSetBundle::from_store(&game_data.store, &module.sha256)?;
            for (path, file) in &bundle.files {
                soular_store::replace(
                    &scratch.path().join(path),
                    &game_data
                        .store
                        .read_named(NamedKind::ProtoText, path, &file.text_sha256)?,
                )?;
            }
            let from_descriptors =
                normalized_set_sha256(&normalize(&descriptors.descriptor_set()?));
            let from_text = normalized_set_sha256(&normalize(&crate::compile_set(scratch.path())?));
            assert_eq!(from_descriptors, from_text, "{}", module.module_name);
        }
        Ok(())
    }

    #[test]
    fn a_stored_set_reads_back_in_dependency_order_with_the_same_bytes()
    -> Result<(), DefinitionsError> {
        let mut descriptors = vec![supplied("google/protobuf/descriptor.proto", &[], "one.dll")];
        for root in ROOT_PROTO_FILES.iter().rev() {
            descriptors.push(supplied(
                &format!("{root}.proto"),
                &["google/protobuf/descriptor.proto"],
                "one.dll",
            ));
        }
        let set = ExtractedProtoSet::from_descriptors(descriptors)?;
        let scratch = TemporaryDirectory::new("definitions-protos-round-trip").unwrap();
        let store = GameDataStore::new(scratch.path());
        let stored = set.write_to_store(&store)?;
        let read = ExtractedProtoSet::from_store(&store, &stored.sha256)?;
        let names: Vec<&str> = read.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names[0], "google/protobuf/descriptor.proto");
        assert_eq!(names[1], "demo.proto");
        assert_eq!(names.len(), ROOT_PROTO_FILES.len() + 1);
        let descriptors = |set: &ExtractedProtoSet| -> Vec<Vec<u8>> {
            set.files
                .iter()
                .map(|file| file.descriptor.clone())
                .collect()
        };
        assert_eq!(descriptors(&read), descriptors(&set));
        assert!(!set.write_to_store(&store)?.is_new);
        Ok(())
    }

    #[test]
    fn a_stored_file_under_another_name_is_refused() -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-protos-renamed").unwrap();
        let store = GameDataStore::new(scratch.path());
        let descriptor_sha256 = store
            .write_named(
                NamedKind::ProtoDescriptor,
                "netmessages.binpb",
                &descriptor("demo.proto", &[]),
            )?
            .sha256;
        let text_sha256 = store
            .write_named(NamedKind::ProtoText, "netmessages.proto", b"")?
            .sha256;
        let mut bundle = ProtoSetBundle::default();
        bundle.files.insert(
            "netmessages.proto".to_owned(),
            ProtoFileReference {
                descriptor_sha256,
                text_sha256,
            },
        );
        let stored = bundle.write_to_store(&store)?;
        assert!(matches!(
            ExtractedProtoSet::from_store(&store, &stored.sha256),
            Err(DefinitionsError::ProtoSet(
                ProtoSetProblem::ProtoPathMismatch { .. }
            ))
        ));
        Ok(())
    }
}
