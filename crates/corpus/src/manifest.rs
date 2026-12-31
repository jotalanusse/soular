use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::Deserialize;
use soular_ids::{GameVersion, MatchId, Sha256};

use crate::CorpusError;
use crate::error::ManifestSyntaxError;

/// How a demo's snapshots are kept: the newest demo of each game version has its
/// snapshots tracked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SnapshotTracking {
    /// Snapshots are committed to git under `corpus/snapshots/`.
    Tracked,
    /// The demo has no snapshots; corpus tests still check it.
    #[default]
    Untracked,
}

impl SnapshotTracking {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tracked => "tracked",
            Self::Untracked => "untracked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestEntry {
    pub match_id: MatchId,
    /// The game version (`citadel_vNNNN`) the demo was recorded with.
    pub game_version: GameVersion,
    /// The uncompressed demo size in bytes.
    pub size_bytes: u64,
    /// The digest of the uncompressed demo bytes.
    pub sha256: Sha256,
    /// How this demo's snapshots are kept: tracked for the newest demo of its game
    /// version.
    #[serde(skip)]
    pub snapshot_tracking: SnapshotTracking,
}

impl ManifestEntry {
    /// The tracked entry of a demo whose file holds `content`, for a test that writes
    /// its own corpus.
    pub fn from_content(match_id: MatchId, game_version: GameVersion, content: &[u8]) -> Self {
        Self {
            match_id,
            game_version,
            size_bytes: content.len() as u64,
            sha256: Sha256::from_content(content),
            snapshot_tracking: SnapshotTracking::Tracked,
        }
    }

    pub fn file_name(&self) -> String {
        format!("{}.dem", self.match_id)
    }

    /// The entry as one `[[demo]]` table of the manifest file.
    pub fn to_manifest_text(self) -> String {
        format!(
            "[[demo]]\nmatch_id = {}\ngame_version = {}\nsize_bytes = {}\nsha256 = \"{}\"\n",
            self.match_id, self.game_version, self.size_bytes, self.sha256
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The demos, in the order they appear in the file.
    #[serde(rename = "demo", default)]
    pub demos: Vec<ManifestEntry>,
}

impl Manifest {
    pub fn open(path: &Path) -> Result<Self, CorpusError> {
        let text =
            std::fs::read_to_string(path).map_err(|source| CorpusError::ManifestUnreadable {
                path: path.to_path_buf(),
                source,
            })?;
        Self::parse_at(&text, Some(path))
    }

    pub fn parse(text: &str) -> Result<Self, CorpusError> {
        Self::parse_at(text, None)
    }

    /// The distinct game versions in the corpus, in ascending order.
    pub fn game_versions(&self) -> Vec<GameVersion> {
        let mut game_versions: Vec<GameVersion> = self
            .demos
            .iter()
            .map(|manifest_entry| manifest_entry.game_version)
            .collect();
        game_versions.sort_unstable();
        game_versions.dedup();
        game_versions
    }

    fn parse_at(text: &str, path: Option<&Path>) -> Result<Self, CorpusError> {
        let mut manifest: Self =
            toml::from_str(text).map_err(|source| CorpusError::InvalidManifest {
                path: path.map(Path::to_path_buf),
                source: ManifestSyntaxError(source),
            })?;
        manifest.check()?;
        manifest.track_the_newest_demo_of_each_version();
        Ok(manifest)
    }

    fn track_the_newest_demo_of_each_version(&mut self) {
        let mut newest_match_ids: BTreeMap<GameVersion, MatchId> = BTreeMap::new();
        for manifest_entry in &self.demos {
            let newest = newest_match_ids
                .entry(manifest_entry.game_version)
                .or_insert(manifest_entry.match_id);
            *newest = (*newest).max(manifest_entry.match_id);
        }
        for manifest_entry in &mut self.demos {
            if newest_match_ids.get(&manifest_entry.game_version) == Some(&manifest_entry.match_id)
            {
                manifest_entry.snapshot_tracking = SnapshotTracking::Tracked;
            }
        }
    }

    fn check(&self) -> Result<(), CorpusError> {
        let mut match_ids = HashSet::new();
        let mut sha256s = HashSet::new();
        for manifest_entry in &self.demos {
            if !match_ids.insert(manifest_entry.match_id) {
                return Err(CorpusError::DuplicateMatchId {
                    match_id: manifest_entry.match_id,
                });
            }
            if !sha256s.insert(&manifest_entry.sha256) {
                return Err(CorpusError::DuplicateSha256 {
                    match_id: manifest_entry.match_id,
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    fn manifest_entry(match_id: u64, game_version: u32) -> ManifestEntry {
        ManifestEntry::from_content(
            MatchId(match_id),
            GameVersion(game_version),
            &match_id.to_le_bytes(),
        )
    }

    fn sha256_of(match_id: u64) -> String {
        manifest_entry(match_id, 1).sha256.to_string()
    }

    fn entry_text(match_id: u64, game_version: u32) -> String {
        manifest_entry(match_id, game_version).to_manifest_text()
    }

    #[test]
    fn an_entry_reads_back_from_its_manifest_text() -> TestResult {
        let manifest_entry = manifest_entry(109_177_814, 6726);
        let manifest = Manifest::parse(&manifest_entry.to_manifest_text())?;
        assert_eq!(manifest.demos, [manifest_entry]);
        Ok(())
    }

    #[test]
    fn the_newest_demo_of_each_version_has_its_snapshots_tracked() -> TestResult {
        let text = entry_text(1, 6821) + &entry_text(3, 6821) + &entry_text(2, 6726);
        let manifest = Manifest::parse(&text)?;
        let tracking: Vec<(u64, SnapshotTracking)> = manifest
            .demos
            .iter()
            .map(|manifest_entry| (manifest_entry.match_id.0, manifest_entry.snapshot_tracking))
            .collect();
        assert_eq!(
            tracking,
            [
                (1, SnapshotTracking::Untracked),
                (3, SnapshotTracking::Tracked),
                (2, SnapshotTracking::Tracked)
            ]
        );
        Ok(())
    }

    #[test]
    fn a_demo_file_is_named_after_its_match() -> TestResult {
        let manifest = Manifest::parse(&entry_text(109_177_814, 6726))?;
        assert_eq!(manifest.demos[0].file_name(), "109177814.dem");
        Ok(())
    }

    #[test]
    fn duplicate_match_ids_are_rejected() {
        let text = entry_text(1, 6821) + &entry_text(1, 6821);
        assert!(matches!(
            Manifest::parse(&text),
            Err(CorpusError::DuplicateMatchId {
                match_id: MatchId(1)
            })
        ));
    }

    #[test]
    fn a_demo_listed_twice_is_rejected() {
        let text = entry_text(1, 6821) + &entry_text(2, 6821).replace(&sha256_of(2), &sha256_of(1));
        assert!(matches!(
            Manifest::parse(&text),
            Err(CorpusError::DuplicateSha256 {
                match_id: MatchId(2)
            })
        ));
    }

    #[test]
    fn invalid_hashes_are_rejected() {
        let text = entry_text(1, 6821).replace(&sha256_of(1), "ABC");
        assert!(matches!(
            Manifest::parse(&text),
            Err(CorpusError::InvalidManifest { .. })
        ));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        for extra_line in [
            "unexpected = 1",
            "snapshots = \"tracked\"",
            "file_name = \"1.dem\"",
        ] {
            let text = format!("{}{extra_line}\n", entry_text(1, 6821));
            assert!(
                matches!(
                    Manifest::parse(&text),
                    Err(CorpusError::InvalidManifest { path: None, .. })
                ),
                "{extra_line}"
            );
        }
    }

    #[test]
    fn game_versions_are_sorted_and_distinct() -> TestResult {
        let text = entry_text(1, 6821) + &entry_text(2, 6726) + &entry_text(3, 6821);
        let manifest = Manifest::parse(&text)?;
        assert_eq!(
            manifest.game_versions(),
            vec![GameVersion(6726), GameVersion(6821)]
        );
        Ok(())
    }
}
