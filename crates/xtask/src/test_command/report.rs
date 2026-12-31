use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use soular_definitions::{GameData, canonical_json};
use soular_ids::Sha256;
use soular_test_support::QualificationComponent;

use super::{Suite, TestArguments, process};
use crate::error::{FileError, TestError, XtaskError};
use crate::qualification_inventory::QualificationInventory;

#[derive(Debug)]
pub(super) struct ReportSession {
    directory: PathBuf,
    source_start: SourceIdentity,
}

impl ReportSession {
    pub(super) fn prepare(
        root: &Path,
        requested: Option<&Path>,
    ) -> Result<Option<Self>, XtaskError> {
        let Some(requested) = requested else {
            return Ok(None);
        };
        let directory = requested.to_path_buf();
        if let Some(parent) = directory.parent() {
            std::fs::create_dir_all(parent).map_err(|source| FileError::FileUnwritable {
                path: parent.to_owned(),
                source,
            })?;
        }
        std::fs::create_dir(&directory).map_err(|source| FileError::FileUnwritable {
            path: directory.clone(),
            source,
        })?;
        let source_start = source_identity(root, &directory)?;
        Ok(Some(Self {
            directory,
            source_start,
        }))
    }

    pub(super) fn write_source_inventory(&self) -> Result<(), XtaskError> {
        let data = GameData::from_directory(crate::paths::workspace_stores().root())?;
        let inventory = QualificationInventory::build(&data)?;
        let path = self
            .directory
            .join(QualificationComponent::SourceInventory.file_name());
        let file =
            std::fs::File::create_new(&path).map_err(|source| FileError::FileUnwritable {
                path: path.clone(),
                source,
            })?;
        let mut writer = BufWriter::new(file);
        serde_json::to_writer(&mut writer, &inventory)
            .map_err(|source| soular_definitions::DefinitionsError::JsonUnwritable { source })?;
        writer
            .write_all(b"\n")
            .and_then(|()| writer.flush())
            .map_err(|source| FileError::FileUnwritable { path, source }.into())
    }

    pub(super) fn finish(
        &self,
        root: &Path,
        suites: &BTreeSet<Suite>,
        arguments: &TestArguments,
        result: &Result<(), XtaskError>,
    ) -> Result<(), XtaskError> {
        let components = component_evidence(&self.directory)?;
        let source_end = source_identity(root, &self.directory)?;
        let requested_suites: Vec<_> = suites.iter().map(|suite| suite.name()).collect();
        let missing = missing_required(required_components(suites, arguments), &components);
        let has_all_required_components = missing.is_empty();
        let manifest = serde_json::json!({
            "schema_version": 1,
            "test_run": if result.is_ok() && has_all_required_components { "passed" } else { "failed" },
            "source_start": self.source_start,
            "source_end": source_end,
            "source_binding": if self.source_start.has_uncommitted_changes || source_end.has_uncommitted_changes {
                "uncommitted_working_tree"
            } else if self.source_start.commit == source_end.commit { "committed_tree" } else { "changed_commit" },
            "requested_suites": requested_suites,
            "full_checks": arguments.is_full,
            "replay_version_filter": arguments.game_versions,
            "replay_match_filter_count": arguments.match_ids.len(),
            "components": components,
            "missing_required_components": missing,
            "qualification": "dimensions_are_separate_no_percentage_or_universal_success_claim",
        });
        soular_store::replace(
            &self.directory.join("manifest.json"),
            canonical_json(&manifest)?.as_bytes(),
        )?;
        if result.is_ok() && !has_all_required_components {
            return Err(TestError::InvalidQualificationReport {
                path: self.directory.clone(),
                problem: "a selected suite did not emit its required qualification component",
            }
            .into());
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
struct SourceIdentity {
    commit: String,
    has_uncommitted_changes: bool,
}

#[derive(Serialize)]
struct ComponentEvidence {
    status: &'static str,
    sha256: Option<Sha256>,
    size_bytes: Option<u64>,
}

#[derive(Deserialize)]
struct ComponentHeader {
    schema_version: u64,
}

fn source_identity(root: &Path, directory: &Path) -> Result<SourceIdentity, XtaskError> {
    let commit = process::capture(
        Command::new("git")
            .current_dir(root)
            .args(["rev-parse", "HEAD"]),
        root,
        "git rev-parse",
    )?;
    let mut status = Command::new("git");
    status.current_dir(root).args([
        "status",
        "--porcelain",
        "--untracked-files=normal",
        "--",
        ".",
    ]);
    if let Ok(relative) = directory.strip_prefix(root) {
        let mut excluded = OsString::from(":(exclude)");
        excluded.push(relative);
        status.arg(excluded);
    }
    let changes = process::capture(&mut status, root, "git status")?;
    Ok(SourceIdentity {
        commit: String::from_utf8_lossy(&commit).trim().to_owned(),
        has_uncommitted_changes: !changes.is_empty(),
    })
}

fn component_evidence(
    directory: &Path,
) -> Result<BTreeMap<&'static str, ComponentEvidence>, XtaskError> {
    let mut evidence = BTreeMap::new();
    for component in QualificationComponent::ALL {
        let name = component.file_name();
        let path = directory.join(name);
        let mut file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                evidence.insert(
                    name,
                    ComponentEvidence {
                        status: "not_run",
                        sha256: None,
                        size_bytes: None,
                    },
                );
                continue;
            }
            Err(source) => return Err(FileError::FileUnreadable { path, source }.into()),
        };
        let document: ComponentHeader =
            serde_json::from_reader(BufReader::new(&file)).map_err(|source| {
                FileError::InvalidJson {
                    path: path.clone(),
                    source,
                }
            })?;
        if document.schema_version != 1 {
            return Err(TestError::InvalidQualificationReport {
                path,
                problem: "expected a version-one component object",
            }
            .into());
        }
        std::io::Seek::rewind(&mut file).map_err(|source| FileError::FileUnreadable {
            path: path.clone(),
            source,
        })?;
        let (sha256, size_bytes) =
            Sha256::from_reader(&mut file).map_err(|source| FileError::FileUnreadable {
                path: path.clone(),
                source,
            })?;
        evidence.insert(
            name,
            ComponentEvidence {
                status: "available",
                sha256: Some(sha256),
                size_bytes: Some(size_bytes),
            },
        );
    }
    Ok(evidence)
}

fn required_components(
    suites: &BTreeSet<Suite>,
    arguments: &TestArguments,
) -> Vec<QualificationComponent> {
    let mut required = vec![QualificationComponent::SourceInventory];
    if suites.contains(&Suite::Schemas) {
        required.push(QualificationComponent::ProtobufDefinitions);
    }
    if suites.contains(&Suite::Production) {
        required.extend([
            QualificationComponent::ProtobufReplays,
            QualificationComponent::DemoAudit,
            QualificationComponent::NativeSources,
        ]);
    }
    if arguments.is_full && suites.contains(&Suite::Production) {
        required.push(QualificationComponent::NativeOracles);
    }
    required
}

fn missing_required(
    required: impl IntoIterator<Item = QualificationComponent>,
    components: &BTreeMap<&str, ComponentEvidence>,
) -> Vec<&'static str> {
    required
        .into_iter()
        .map(QualificationComponent::file_name)
        .filter(|name| {
            components
                .get(name)
                .is_none_or(|component| component.status != "available")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;

    #[test]
    fn missing_components_remain_not_run_and_required_components_are_explicit() -> TestResult {
        let scratch = TemporaryDirectory::new("qualification-missing-components")?;
        let evidence = component_evidence(scratch.path())?;
        assert!(
            evidence
                .values()
                .all(|component| component.status == "not_run")
        );
        assert_eq!(
            missing_required([QualificationComponent::SourceInventory], &evidence),
            ["source-inventory.json"]
        );
        assert_eq!(
            missing_required(
                [
                    QualificationComponent::SourceInventory,
                    QualificationComponent::ProtobufDefinitions
                ],
                &evidence
            ),
            ["source-inventory.json", "protobuf-definitions.json"]
        );
        Ok(())
    }

    #[test]
    fn component_hashes_bind_exact_bytes_and_invalid_schema_versions_fail() -> TestResult {
        let scratch = TemporaryDirectory::new("qualification-component-validation")?;
        let path = scratch
            .path()
            .join(QualificationComponent::ProtobufDefinitions.file_name());
        let bytes = b"{\"schema_version\":1,\"sets\":[]}\n";
        std::fs::write(&path, bytes)?;
        let evidence = component_evidence(scratch.path())?;
        assert_eq!(
            evidence["protobuf-definitions.json"].sha256,
            Some(Sha256::from_content(bytes))
        );
        std::fs::write(&path, b"{\"schema_version\":2}")?;
        assert!(matches!(
            component_evidence(scratch.path()),
            Err(XtaskError::Test(
                TestError::InvalidQualificationReport { .. }
            ))
        ));
        Ok(())
    }
}
