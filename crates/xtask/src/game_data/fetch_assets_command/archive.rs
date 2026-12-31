use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use soular_definitions::canonical_json;
use soular_game_data::{AssetsManifest, StoredAsset, manifest_path, source_directory, source_path};
use soular_ids::{DepotManifestId, GameVersion, Sha256};
use soular_store::Stores;

use super::{
    AssetFile, DEPOT_ID, FIRST_FILES, INDEX, SEASONAL_ITEM_NAMES, check_build, invalid, shard_paths,
};
use crate::depot_manifest::Sha1;
use crate::error::{FileError, XtaskError};
use crate::files::write_line;
use crate::paths::STEAM_INFO;

pub(in crate::game_data) struct AssetStore<'root> {
    root: &'root Path,
    acquired: BTreeMap<String, (PathBuf, StoredAsset)>,
    verified: BTreeMap<PathBuf, u64>,
}

impl<'root> AssetStore<'root> {
    pub(in crate::game_data) fn new(root: &'root Path) -> Self {
        Self {
            root,
            acquired: BTreeMap::new(),
            verified: BTreeMap::new(),
        }
    }

    pub(in crate::game_data) fn lock(&self) -> Result<File, XtaskError> {
        Ok(Stores::new(self.root).lock()?)
    }

    pub(in crate::game_data) fn version_path(&self, version: GameVersion) -> PathBuf {
        manifest_path(self.root, version)
    }

    pub(in crate::game_data) fn path(
        &self,
        name: &str,
        asset: &StoredAsset,
    ) -> Result<PathBuf, soular_store::InvalidObjectName> {
        source_path(self.root, name, asset.sha256)
    }

    pub(in crate::game_data) fn has(
        &mut self,
        name: &str,
        file: &AssetFile,
    ) -> Result<bool, XtaskError> {
        if let Some((path, asset)) = self.acquired.get(&file.sha1).cloned() {
            if asset.size_bytes != file.size_bytes {
                return Err(invalid(&path, "conflicting file sizes for Steam SHA-1"));
            }
            let target = self.path(name, &asset)?;
            if !target.is_file() {
                return self.import(&path, name, file);
            }
            self.verify_source(name, &asset)?;
            return Ok(true);
        }
        let directory = source_directory(self.root, name)?;
        let candidates =
            soular_store::files(&directory).map_err(|source| FileError::FileUnreadable {
                path: directory.clone(),
                source,
            })?;
        for candidate in candidates {
            let Some(sha256) = soular_store::object_digest(&candidate)
                .filter(|_| candidate.parent() == Some(directory.as_path()))
            else {
                continue;
            };
            let asset = StoredAsset {
                size_bytes: file.size_bytes,
                sha256,
            };
            if let Some(found) = checked_hash(&candidate, file, std::io::sink())? {
                if found != sha256 {
                    return Err(invalid(
                        &candidate,
                        "archived file fails SHA-256 verification",
                    ));
                }
                self.verified.insert(candidate.clone(), file.size_bytes);
                self.acquired.insert(file.sha1.clone(), (candidate, asset));
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in crate::game_data) fn acquired(
        &self,
        name: &str,
        file: &AssetFile,
    ) -> Result<(PathBuf, StoredAsset), XtaskError> {
        let (_, asset) = self
            .acquired
            .get(&file.sha1)
            .filter(|(_, asset)| asset.size_bytes == file.size_bytes)
            .ok_or_else(|| {
                invalid(
                    self.root,
                    format!("no verified copy of {name} with Steam SHA-1 {}", file.sha1),
                )
            })?;
        Ok((self.path(name, asset)?, asset.clone()))
    }

    pub(in crate::game_data) fn import(
        &mut self,
        path: &Path,
        name: &str,
        file: &AssetFile,
    ) -> Result<bool, XtaskError> {
        if file_size(path)? != Some(file.size_bytes) {
            return Ok(false);
        }
        let directory = source_directory(self.root, name)?;
        let mut partial = soular_store::PartialFile::create(&directory)?;
        let Some(sha256) = checked_hash(path, file, &mut partial)? else {
            return Ok(false);
        };
        let asset = StoredAsset {
            size_bytes: file.size_bytes,
            sha256,
        };
        let target = directory.join(sha256.to_string());
        if partial.store(&target)? {
            self.verified.insert(target.clone(), asset.size_bytes);
        } else {
            self.verify_source(name, &asset)?;
        }
        self.acquired.insert(file.sha1.clone(), (target, asset));
        Ok(true)
    }

    pub(in crate::game_data) fn verify_source(
        &mut self,
        name: &str,
        asset: &StoredAsset,
    ) -> Result<PathBuf, XtaskError> {
        let path = self.path(name, asset)?;
        if self.verified.get(&path) != Some(&asset.size_bytes) {
            soular_store::verify_file(&path, asset.sha256, Some(asset.size_bytes))?;
            self.verified.insert(path.clone(), asset.size_bytes);
        }
        Ok(path)
    }

    pub(super) fn publish(
        &mut self,
        build: GameVersion,
        manifest_id: DepotManifestId,
        files: BTreeMap<String, AssetFile>,
    ) -> Result<(), XtaskError> {
        let mut archived = BTreeMap::new();
        for (name, file) in files {
            if !self.has(&name, &file)? {
                return Err(invalid(
                    self.root,
                    format!("missing verified source {name}"),
                ));
            }
            let (_, asset) = self.acquired(&name, &file)?;
            archived.insert(name, asset);
        }
        let manifest = AssetsManifest::new(build, manifest_id, archived);
        soular_store::write_once(
            &self.version_path(build),
            canonical_json(&manifest)?.as_bytes(),
        )?;
        Ok(())
    }

    pub(in crate::game_data) fn save(&self, manifest: &AssetsManifest) -> Result<(), XtaskError> {
        soular_store::replace(
            &self.version_path(manifest.game_version),
            canonical_json(manifest)?.as_bytes(),
        )?;
        Ok(())
    }

    pub(super) fn verify_version(
        &mut self,
        build: GameVersion,
        manifest_id: DepotManifestId,
        output: &mut impl Write,
    ) -> Result<(), XtaskError> {
        let snapshot = self.load_version(build, Some(manifest_id))?;
        write_line(
            output,
            &format!(
                "{build}: verified depot {DEPOT_ID} manifest {manifest_id}, {} files",
                snapshot.files.len(),
            ),
        )
    }

    pub(in crate::game_data) fn load_version(
        &mut self,
        build: GameVersion,
        manifest_id: Option<DepotManifestId>,
    ) -> Result<AssetsManifest, XtaskError> {
        let path = self.version_path(build);
        let snapshot = self.read_version(build, manifest_id)?;
        for &name in FIRST_FILES {
            self.verify_file(&snapshot, name, 0)?;
        }
        check_build(&self.path(STEAM_INFO, &snapshot.files[STEAM_INFO])?, build)?;
        let shards = shard_paths(&self.path(INDEX, &snapshot.files[INDEX])?)?;
        for (name, size) in &shards {
            self.verify_file(&snapshot, name, *size)?;
        }
        let seasonal = snapshot.files.contains_key(SEASONAL_ITEM_NAMES);
        if seasonal {
            self.verify_file(&snapshot, SEASONAL_ITEM_NAMES, 1)?;
        }
        if snapshot.files.len() != FIRST_FILES.len() + shards.len() + usize::from(seasonal) {
            return Err(invalid(&path, "unexpected asset paths in version manifest"));
        }
        Ok(snapshot)
    }

    pub(in crate::game_data) fn read_version(
        &self,
        build: GameVersion,
        manifest_id: Option<DepotManifestId>,
    ) -> Result<AssetsManifest, XtaskError> {
        let path = self.version_path(build);
        let snapshot = AssetsManifest::open(self.root, build)
            .map_err(|error| invalid(&path, error.to_string()))?;
        if manifest_id.is_some_and(|id| id != snapshot.content_manifest_id) {
            return Err(invalid(
                &path,
                "archived content manifest ID differs from the requested manifest ID",
            ));
        }
        Ok(snapshot)
    }

    pub(super) fn refuse_partial_files(&self) -> Result<(), XtaskError> {
        let directory = Stores::new(self.root).assets();
        let partial_files = soular_store::partial_files(&directory).map_err(|source| {
            FileError::FileUnreadable {
                path: directory.clone(),
                source,
            }
        })?;
        match partial_files.first() {
            Some(path) => Err(invalid(path, "partial file of an interrupted write")),
            None => Ok(()),
        }
    }

    fn verify_file(
        &mut self,
        snapshot: &AssetsManifest,
        name: &str,
        minimum_size: u64,
    ) -> Result<(), XtaskError> {
        let entry = snapshot
            .files
            .get(name)
            .filter(|entry| entry.size_bytes >= minimum_size)
            .ok_or_else(|| {
                invalid(
                    &self.version_path(snapshot.game_version),
                    format!("asset archive needs {name}, at least {minimum_size} bytes"),
                )
            })?;
        self.verify_source(name, entry)?;
        Ok(())
    }
}

struct HashedCopy<W> {
    source: File,
    sha1: sha1::Sha1,
    output: W,
    output_error: Option<std::io::Error>,
}

impl<W: Write> Read for HashedCopy<W> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        use sha1::Digest as _;

        let size_bytes = self.source.read(buffer)?;
        let chunk = &buffer[..size_bytes];
        self.sha1.update(chunk);
        if let Err(error) = self.output.write_all(chunk) {
            self.output_error = Some(error);
            return Err(std::io::Error::other("the copy could not be written"));
        }
        Ok(size_bytes)
    }
}

fn file_size(path: &Path) -> Result<Option<u64>, XtaskError> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(metadata.is_file().then_some(metadata.len())),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(FileError::FileUnreadable {
            path: path.to_path_buf(),
            source,
        }
        .into()),
    }
}

fn checked_hash(
    path: &Path,
    file: &AssetFile,
    output: impl Write,
) -> Result<Option<Sha256>, XtaskError> {
    use sha1::Digest as _;

    if file_size(path)? != Some(file.size_bytes) {
        return Ok(None);
    }
    let unreadable = |source| FileError::FileUnreadable {
        path: path.to_path_buf(),
        source,
    };
    let mut copy = HashedCopy {
        source: File::open(path).map_err(unreadable)?,
        sha1: sha1::Sha1::new(),
        output,
        output_error: None,
    };
    let read = Sha256::from_reader(Read::take(&mut copy, file.size_bytes + 1));
    if let Some(source) = copy.output_error {
        return Err(FileError::FileUnwritable {
            path: path.to_path_buf(),
            source,
        }
        .into());
    }
    let (sha256, size_bytes) = read.map_err(unreadable)?;
    Ok((size_bytes == file.size_bytes
        && Sha1::parse(&file.sha1) == Some(Sha1::from_digest(copy.sha1.finalize().into())))
    .then_some(sha256))
}

#[cfg(test)]
mod tests {
    use std::process::ExitCode;

    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;
    use crate::error::CheckError;

    #[test]
    fn a_renamed_source_keeps_an_independent_copy() -> TestResult {
        let scratch = TemporaryDirectory::new("renamed-archive-source")?;
        let stores = Stores::in_workspace(scratch.path());
        let root = stores.root();
        let old_name = "game/citadel/pak01_100.vpk";
        let new_name = "game/citadel/pak01_328.vpk";
        let bytes = b"same VPK bytes";
        let source = scratch.path().join("downloaded");
        fs::write(&source, bytes)?;
        let file = AssetFile {
            size_bytes: bytes.len() as u64,
            sha1: Sha1::from_content(bytes).to_string(),
        };
        let mut archive = AssetStore::new(root);
        assert!(archive.import(&source, old_name, &file)?);
        assert!(archive.has(old_name, &file)?);
        assert!(archive.has(new_name, &file)?);
        let (old, old_receipt) = archive.acquired(old_name, &file)?;
        let (new, new_receipt) = archive.acquired(new_name, &file)?;
        assert_eq!(old_receipt, new_receipt);
        assert_ne!(old, new);
        assert_eq!(fs::read(&new)?, bytes);
        soular_store::remove_object(&old)?;
        fs::write(&old, b"old file changed")?;
        assert_eq!(fs::read(&new)?, bytes);
        assert!(
            AssetStore::new(root)
                .verify_source(old_name, &old_receipt)
                .is_err()
        );
        AssetStore::new(root).verify_source(new_name, &new_receipt)?;
        Ok(())
    }

    #[test]
    fn a_partial_file_left_in_a_package_directory_is_reported() -> TestResult {
        let scratch = TemporaryDirectory::new("archive-partial")?;
        let stores = Stores::in_workspace(scratch.path());
        let root = stores.root();
        let directory = source_directory(root, "game/citadel/pak01_dir.vpk")?;
        fs::create_dir_all(&directory)?;
        let partial = directory.join(".source.partial");
        fs::write(&partial, b"interrupted")?;
        let checked = super::super::check_versions(
            &mut AssetStore::new(root),
            &BTreeMap::new(),
            &mut Vec::new(),
        );
        assert!(
            matches!(&checked, Err(XtaskError::Check(CheckError::GameFile { path, .. })) if *path == partial),
            "{checked:?}"
        );
        let error = checked.err().ok_or("accepted a partial file")?;
        assert_eq!(crate::exit_code(&error), ExitCode::from(3), "{error}");
        Ok(())
    }
}
