use std::collections::BTreeSet;
use std::path::Path;

use soular_corpus::{
    Corpus, DemoSelection, DemoSnapshot, SnapshotTracking, TRACKED_SNAPSHOTS_DIRECTORY,
    snapshot_directory, workspace_root,
};
use soular_test_support::TestResult;

fn directory_entries(directory: &Path) -> TestResult<(BTreeSet<String>, BTreeSet<String>)> {
    let mut directories = BTreeSet::new();
    let mut files = BTreeSet::new();
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| format!("{} is not UTF-8", name.display()))?;
        if entry.file_type()?.is_dir() {
            directories.insert(name);
        } else {
            files.insert(name);
        }
    }
    Ok((directories, files))
}

#[test]
fn the_manifest_is_valid_and_not_empty() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    assert_ne!(corpus.manifest().demos.len(), 0);
    Ok(())
}

#[test]
fn every_snapshot_directory_belongs_to_a_tracked_demo_and_back() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let tracked: BTreeSet<String> = corpus
        .manifest()
        .demos
        .iter()
        .filter(|manifest_entry| manifest_entry.snapshot_tracking == SnapshotTracking::Tracked)
        .map(|manifest_entry| manifest_entry.match_id.to_string())
        .collect();
    let (snapshot_directories, snapshot_files) =
        directory_entries(&workspace_root().join(TRACKED_SNAPSHOTS_DIRECTORY))?;
    assert_eq!(
        snapshot_directories, tracked,
        "one snapshot directory per tracked demo, named by its match id"
    );
    assert_eq!(
        snapshot_files,
        BTreeSet::new(),
        "{TRACKED_SNAPSHOTS_DIRECTORY} holds no file but the snapshot directories"
    );
    Ok(())
}

#[test]
fn every_tracked_snapshot_directory_holds_exactly_the_demo_snapshots() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let root = workspace_root();
    let expected: BTreeSet<String> = DemoSnapshot::ALL
        .into_iter()
        .map(DemoSnapshot::file_name)
        .collect();
    let mut tracked_count = 0;
    for manifest_entry in &corpus.manifest().demos {
        let Some(directory) = snapshot_directory(&root, manifest_entry) else {
            continue;
        };
        tracked_count += 1;
        let (directories, files) = directory_entries(&directory)?;
        let match_id = manifest_entry.match_id;
        assert!(
            directories.is_empty(),
            "{match_id}: unexpected directories {directories:?}"
        );
        assert_eq!(files, expected, "{match_id}: the snapshot files differ");
    }
    assert_ne!(tracked_count, 0, "no demo is tracked");
    Ok(())
}

#[test]
fn demo_files_match_the_manifest() -> TestResult {
    Corpus::open_workspace()?.present_demos(DemoSelection::All)?;
    Ok(())
}
