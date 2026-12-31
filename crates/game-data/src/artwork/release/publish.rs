use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use soular_store::{ManifestKind, Stores};

use super::{ARTWORK_RELEASE_PATH, ArtworkRelease};

impl ArtworkRelease {
    /// Publishes a verified candidate under the store lock, restoring the previous release on failure.
    pub fn publish(&self, candidate: &Path, workspace: &Path) -> io::Result<()> {
        let stores = Stores::in_workspace(workspace);
        super::check_path(workspace, &stores.root().join(soular_store::LOCK_FILE_NAME))?;
        let _lock = stores.lock().map_err(io::Error::other)?;
        if Self::open_candidate(candidate)?.0 != *self {
            return Err(io::Error::other(
                "artwork candidate changed before publication",
            ));
        }
        self.verify_definitions(workspace)?;
        if !soular_store::files(&stores.desktop_artwork())?.is_empty() {
            let current = Self::open_candidate(workspace)?.0;
            if current == *self {
                return Ok(());
            }
        }
        let source = Stores::in_workspace(candidate);
        let mut changes = Changes::default();
        let result = (|| {
            let mut stale: BTreeSet<_> = soular_store::files(&stores.desktop_artwork())?
                .into_iter()
                .collect();
            for file in soular_store::files(&source.desktop_artwork())? {
                let relative = file.strip_prefix(candidate).map_err(io::Error::other)?;
                let path = workspace.join(relative);
                if !stale.remove(&path) {
                    changes.write(workspace, &path, Some(&fs::read(file)?))?;
                }
            }
            for path in stale {
                changes.write(workspace, &path, None)?;
            }
            for (build, path) in stores.manifests(ManifestKind::Artwork)? {
                if !self.builds.contains_key(&build) {
                    changes.write(workspace, &path, None)?;
                }
            }
            for &build in self.builds.keys() {
                let path = stores.manifest(build, ManifestKind::Artwork);
                let bytes = fs::read(source.manifest(build, ManifestKind::Artwork))?;
                changes.write(workspace, &path, Some(&bytes))?;
            }
            let pin = fs::read(candidate.join(ARTWORK_RELEASE_PATH))?;
            changes.write(workspace, &workspace.join(ARTWORK_RELEASE_PATH), Some(&pin))?;
            if Self::open(workspace)?.0 != *self {
                return Err(io::Error::other(
                    "published artwork differs from its candidate",
                ));
            }
            Ok(())
        })();
        if let Err(error) = result {
            changes.restore().map_err(|restore| {
                io::Error::other(format!(
                    "{error}, failed to restore previous artwork: {restore}"
                ))
            })?;
            return Err(error);
        }
        Ok(())
    }
}

#[derive(Default)]
struct Changes {
    previous: Vec<(PathBuf, Option<Vec<u8>>)>,
}

impl Changes {
    fn write(&mut self, workspace: &Path, path: &Path, bytes: Option<&[u8]>) -> io::Result<()> {
        super::check_path(workspace, path)?;
        let old = match fs::read(path) {
            Ok(data) => Some(data),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        if old.as_deref() == bytes {
            return Ok(());
        }
        self.previous.push((path.to_owned(), old));
        apply(path, bytes)
    }

    fn restore(self) -> io::Result<()> {
        for (path, old) in self.previous.into_iter().rev() {
            apply(&path, old.as_deref())?;
        }
        Ok(())
    }
}

fn apply(path: &Path, bytes: Option<&[u8]>) -> io::Result<()> {
    if let Some(bytes) = bytes {
        soular_store::replace(path, bytes).map_err(io::Error::other)
    } else if path.try_exists()? {
        soular_store::remove_object(path)
    } else {
        Ok(())
    }
}
