use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use soular_ids::{DepotId, DepotManifestId};
use soular_schema_builder::GameLibrary;

use crate::depot_manifest::{DepotManifest, ManifestFile, Sha1, depot_path};
use crate::error::{FileError, LibraryError, ProgramError, XtaskError};
use crate::files::{create_directory, recreate_directory, write_text};

const LISTINGS_DIRECTORY: &str = "listings";
const FILES_DIRECTORY: &str = "files";
const MANIFEST_IDS_FILE_NAME: &str = "manifests.txt";
const JOB_FILE_NAME: &str = "job.txt";
const LISTING_EXTENSION: &str = "json";

pub(crate) struct DepotFetcher<'paths> {
    pub(crate) program: &'paths Path,
    pub(crate) steam_username: &'paths str,
    pub(crate) work_root: &'paths Path,
}

impl DepotFetcher<'_> {
    pub(crate) fn listings(
        &self,
        manifest_ids: &[DepotManifestId],
    ) -> Result<BTreeMap<DepotManifestId, Option<DepotManifest>>, XtaskError> {
        Ok(self
            .listed_files(manifest_ids, None)?
            .into_iter()
            .map(|(id, listing)| (id, listing.as_ref().and_then(depot_manifest)))
            .collect())
    }

    pub(crate) fn listed_files(
        &self,
        manifest_ids: &[DepotManifestId],
        depot: Option<DepotId>,
    ) -> Result<BTreeMap<DepotManifestId, Option<Listing>>, XtaskError> {
        let directory = self.work_root.join(LISTINGS_DIRECTORY);
        recreate_directory(&directory)?;
        let ids_path = self.work_root.join(MANIFEST_IDS_FILE_NAME);
        let ids: Vec<String> = manifest_ids.iter().map(ToString::to_string).collect();
        write_text(&ids_path, &ids.join("\n"))?;
        self.run(
            depot,
            &[
                "list".as_ref(),
                "--manifests".as_ref(),
                ids_path.as_os_str(),
                "--out".as_ref(),
                directory.as_os_str(),
            ],
        )?;
        let mut listings = BTreeMap::new();
        for &manifest_id in manifest_ids {
            let path = directory.join(format!("{manifest_id}.{LISTING_EXTENSION}"));
            let manifest = if path.is_file() {
                Some(read_listing(&path, manifest_id)?)
            } else {
                None
            };
            listings.insert(manifest_id, manifest);
        }
        Ok(listings)
    }

    pub(crate) fn download(
        &self,
        files: &[(DepotManifestId, &ManifestFile)],
    ) -> Result<PathBuf, XtaskError> {
        let job = files
            .iter()
            .map(|(manifest_id, file)| {
                format!(
                    "{manifest_id} {} {}",
                    depot_path(file.library, '/'),
                    file.sha1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.download_job(None, &job)
    }

    pub(crate) fn download_job(
        &self,
        depot: Option<DepotId>,
        job: &str,
    ) -> Result<PathBuf, XtaskError> {
        let directory = self.work_root.join(FILES_DIRECTORY);
        create_directory(&directory)?;
        let job_path = self.work_root.join(JOB_FILE_NAME);
        write_text(&job_path, job)?;
        self.run(
            depot,
            &[
                "download".as_ref(),
                "--job".as_ref(),
                job_path.as_os_str(),
                "--out".as_ref(),
                directory.as_os_str(),
            ],
        )?;
        Ok(directory)
    }

    fn run(
        &self,
        depot: Option<DepotId>,
        arguments: &[&std::ffi::OsStr],
    ) -> Result<(), ProgramError> {
        let mut command = Command::new(self.program);
        command
            .arg(arguments[0])
            .arg("--username")
            .arg(self.steam_username)
            .args(&arguments[1..])
            .stdin(Stdio::inherit());
        if let Some(depot) = depot {
            command.arg("--depot").arg(depot.to_string());
        }
        let status = command
            .status()
            .map_err(|source| ProgramError::ProgramUnavailable {
                program: self.program.display().to_string(),
                source,
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(ProgramError::ProgramFailed {
                program: self.program.display().to_string(),
                status,
            })
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct Listing {
    manifest_id: DepotManifestId,
    pub(crate) files: Vec<ListedFile>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListedFile {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) sha1: String,
}

pub(crate) fn read_listing(
    path: &Path,
    expected_manifest_id: DepotManifestId,
) -> Result<Listing, XtaskError> {
    let bytes = std::fs::read(path).map_err(|source| FileError::FileUnreadable {
        path: path.to_path_buf(),
        source,
    })?;
    let listing: Listing =
        serde_json::from_slice(&bytes).map_err(|source| FileError::InvalidJson {
            path: path.to_path_buf(),
            source,
        })?;
    if listing.manifest_id != expected_manifest_id {
        return Err(LibraryError::DepotListingManifestMismatch {
            path: path.to_path_buf(),
            expected_manifest_id,
            found_manifest_id: listing.manifest_id,
        }
        .into());
    }
    Ok(listing)
}

fn depot_manifest(listing: &Listing) -> Option<DepotManifest> {
    let mut files = Vec::with_capacity(GameLibrary::ALL.len());
    for library in GameLibrary::ALL {
        let name = depot_path(library, '/');
        let listed = listing.files.iter().find(|file| file.path == name)?;
        files.push(ManifestFile {
            library,
            size_bytes: listed.size,
            sha1: Sha1::parse(&listed.sha1.to_ascii_lowercase())?,
        });
    }
    Some(DepotManifest {
        manifest_id: listing.manifest_id,
        files,
    })
}

#[cfg(test)]
mod tests {
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;
    use crate::paths::workspace_root;

    const DEPOT_FETCHER_DIRECTORY: &str = "tools/depot-fetcher";
    const TOKEN_DIRECTORY_IGNORE_RULE: &str = "/tools/depot-fetcher/state/";
    const COORDINATOR_API_PARTS: [&str; 3] = ["gamecoordinator", "gcmsg", "clienttogc"];

    const LISTING: &str = r#"{
  "manifest_id": "1518090253424918869",
  "files": [
    { "path": "game/bin/win64/tier0.dll", "size": 4, "sha1": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" },
    { "path": "game/bin/win64/schemasystem.dll", "size": 5, "sha1": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" },
    { "path": "game/bin/win64/animationsystem.dll", "size": 6, "sha1": "cccccccccccccccccccccccccccccccccccccccc" },
    { "path": "game/bin/win64/networksystem.dll", "size": 7, "sha1": "dddddddddddddddddddddddddddddddddddddddd" },
    { "path": "game/citadel/bin/win64/server.dll", "size": 8, "sha1": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee" },
    { "path": "game/bin/win64/engine2.dll", "size": 9, "sha1": "ffffffffffffffffffffffffffffffffffffffff" }
  ]
}"#;

    #[test]
    fn a_listing_includes_the_schema_and_engine_libraries() -> TestResult {
        let manifest = depot_manifest(&serde_json::from_str(LISTING)?);
        let manifest = manifest.as_ref();
        assert_eq!(
            manifest.map(|manifest| manifest.manifest_id.get()),
            Some(1_518_090_253_424_918_869)
        );
        assert_eq!(
            manifest.map(|manifest| manifest.files[0].sha1.to_string()),
            Some("aa".repeat(20))
        );
        assert_eq!(
            manifest.map(|manifest| manifest.files[4].clone()),
            Some(ManifestFile {
                library: GameLibrary::Server,
                size_bytes: 8,
                sha1: Sha1::parse(&"ee".repeat(20)).ok_or("invalid fixture SHA-1")?,
            })
        );
        assert_eq!(
            manifest.map(|manifest| manifest.files[5].library),
            Some(GameLibrary::Engine)
        );
        Ok(())
    }

    #[test]
    fn a_listing_without_a_library_gives_no_manifest() -> Result<(), serde_json::Error> {
        let without_server = LISTING.replace("game/citadel/bin/win64/server.dll", "other.dll");
        assert!(depot_manifest(&serde_json::from_str(&without_server)?).is_none());
        Ok(())
    }

    #[test]
    fn a_listing_cannot_substitute_another_manifest() -> TestResult {
        let directory = TemporaryDirectory::new("depot-listing-id")?;
        let path = directory.path().join("100.json");
        std::fs::write(&path, LISTING)?;
        assert!(matches!(
            read_listing(&path, "100".parse()?),
            Err(XtaskError::Library(LibraryError::DepotListingManifestMismatch {
                expected_manifest_id,
                found_manifest_id,
                ..
            })) if expected_manifest_id.get() == 100 && found_manifest_id.get() == 1_518_090_253_424_918_869
        ));
        assert!(depot_manifest(&read_listing(&path, "1518090253424918869".parse()?)?).is_some());
        Ok(())
    }

    #[test]
    fn the_depot_fetcher_names_no_game_coordinator_api() -> TestResult {
        let named = |text: &str| -> Vec<&str> {
            let text = text.to_ascii_lowercase();
            COORDINATOR_API_PARTS
                .into_iter()
                .filter(|part| text.contains(part))
                .collect()
        };
        assert_eq!(
            named("var coordinator = client.GetHandler<SteamGameCoordinator>();"),
            ["gamecoordinator"]
        );
        let mut sources = 0;
        for entry in std::fs::read_dir(workspace_root().join(DEPOT_FETCHER_DIRECTORY))? {
            let path = entry?.path();
            if path.extension().is_some_and(|extension| extension == "cs") {
                sources += 1;
                let parts = named(&std::fs::read_to_string(&path)?);
                assert!(parts.is_empty(), "{} names {parts:?}", path.display());
            }
        }
        assert_ne!(sources, 0, "no C# source in {DEPOT_FETCHER_DIRECTORY}");
        Ok(())
    }

    #[test]
    fn the_token_directory_inside_the_repository_is_ignored_by_git() -> TestResult {
        let ignore_rules = std::fs::read_to_string(workspace_root().join(".gitignore"))?;
        assert!(
            ignore_rules
                .lines()
                .any(|rule| rule == TOKEN_DIRECTORY_IGNORE_RULE),
            "{TOKEN_DIRECTORY_IGNORE_RULE} is not in .gitignore"
        );
        Ok(())
    }
}
