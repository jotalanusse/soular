use std::path::{Path, PathBuf};

use crate::{ManifestEntry, SnapshotTracking};

pub const TRACKED_SNAPSHOTS_DIRECTORY: &str = "corpus/snapshots";
const SNAPSHOT_EXTENSION: &str = "snap";

/// A snapshot every tracked demo has in its [`snapshot_directory`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DemoSnapshot {
    Header,
    Commands,
    Messages,
    HeroKills,
    StringTables,
    Entities,
}

impl DemoSnapshot {
    pub const ALL: [Self; 6] = [
        Self::Header,
        Self::Commands,
        Self::Messages,
        Self::HeroKills,
        Self::StringTables,
        Self::Entities,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Header => "header",
            Self::Commands => "commands",
            Self::Messages => "messages",
            Self::HeroKills => "hero_kills",
            Self::StringTables => "string_tables",
            Self::Entities => "entities",
        }
    }

    /// The name of its file, as `insta` writes it.
    pub fn file_name(self) -> String {
        snapshot_file_name(self.name())
    }
}

/// The directory the snapshots of one demo are stored in; `None` when it has none.
pub fn snapshot_directory(
    workspace_root: &Path,
    manifest_entry: &ManifestEntry,
) -> Option<PathBuf> {
    match manifest_entry.snapshot_tracking {
        SnapshotTracking::Tracked => Some(
            workspace_root
                .join(TRACKED_SNAPSHOTS_DIRECTORY)
                .join(manifest_entry.match_id.to_string()),
        ),
        SnapshotTracking::Untracked => None,
    }
}

fn snapshot_file_name(name: &str) -> String {
    format!("{name}.{SNAPSHOT_EXTENSION}")
}

#[cfg(test)]
mod tests {
    use soular_ids::{GameVersion, MatchId};

    use super::*;

    fn manifest_entry(snapshot_tracking: SnapshotTracking) -> ManifestEntry {
        ManifestEntry {
            snapshot_tracking,
            ..ManifestEntry::from_content(MatchId(7), GameVersion(6821), b"")
        }
    }

    #[test]
    fn only_tracked_demos_have_a_snapshot_directory() {
        let workspace_root = Path::new("/repo");
        assert_eq!(
            snapshot_directory(workspace_root, &manifest_entry(SnapshotTracking::Tracked)),
            Some(PathBuf::from("/repo/corpus/snapshots/7"))
        );
        assert_eq!(
            snapshot_directory(workspace_root, &manifest_entry(SnapshotTracking::Untracked)),
            None
        );
    }
}
