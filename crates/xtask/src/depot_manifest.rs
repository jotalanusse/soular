use soular_ids::{DepotId, DepotManifestId, GameVersion};
use soular_schema_builder::GameLibrary;

use crate::error::{LibraryError, XtaskError};
use crate::fork::{Fork, ForkCommit};

pub(crate) const DEPOT_ID: DepotId = DepotId(1_422_452);
const MANIFEST_DIRECTORY: &str = "manifests";
const MANIFEST_ID_PREFIX: &str = "Manifest ID / date";
const SHA1_SIZE_BYTES: usize = 20;
const SHA1_HEX_DIGIT_COUNT: usize = 2 * SHA1_SIZE_BYTES;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DepotManifest {
    pub(crate) manifest_id: DepotManifestId,
    pub(crate) files: Vec<ManifestFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestFile {
    pub(crate) library: GameLibrary,
    pub(crate) size_bytes: u64,
    pub(crate) sha1: Sha1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Sha1([u8; SHA1_SIZE_BYTES]);

impl Sha1 {
    pub(crate) fn from_digest(bytes: [u8; SHA1_SIZE_BYTES]) -> Self {
        Self(bytes)
    }

    pub(crate) fn from_content(bytes: &[u8]) -> Self {
        use sha1::Digest as _;
        Self(sha1::Sha1::digest(bytes).into())
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text.len() != SHA1_HEX_DIGIT_COUNT {
            return None;
        }
        let mut bytes = [0; SHA1_SIZE_BYTES];
        for (byte, [high, low]) in bytes.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
            *byte = (hex_digit_value(*high)? << 4) | hex_digit_value(*low)?;
        }
        Some(Self(bytes))
    }
}

impl std::fmt::Display for Sha1 {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl serde::Serialize for Sha1 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Sha1 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| {
            serde::de::Error::invalid_value(
                serde::de::Unexpected::Str(&text),
                &"40 lowercase hex digits",
            )
        })
    }
}

pub(crate) fn depot_manifest(
    fork: &Fork,
    game_version: GameVersion,
) -> Result<Option<DepotManifest>, XtaskError> {
    let commits = fork.version_commits()?;
    let commit = commits
        .get(&game_version)
        .ok_or(LibraryError::NoForkCommit { game_version })?;
    depot_manifest_at(fork, game_version, commit)
}

pub(crate) fn depot_manifest_at(
    fork: &Fork,
    game_version: GameVersion,
    commit: &ForkCommit,
) -> Result<Option<DepotManifest>, XtaskError> {
    let path = format!("{MANIFEST_DIRECTORY}/{}.txt", manifest_file_stem());
    let has_manifest = fork
        .file_names(&commit.hash, MANIFEST_DIRECTORY)?
        .contains(&path);
    if !has_manifest {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&fork.file_bytes(&commit.hash, &path)?).into_owned();
    parse_manifest(&text)
        .map(Some)
        .ok_or_else(|| LibraryError::InvalidDepotManifest { game_version }.into())
}

pub(crate) fn manifest_id(text: &str) -> Option<DepotManifestId> {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(MANIFEST_ID_PREFIX))?
        .trim_start_matches([' ', ':'])
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

pub(crate) fn parse_manifest(text: &str) -> Option<DepotManifest> {
    let manifest_id = manifest_id(text)?;
    let mut files = Vec::new();
    for library in GameLibrary::ALL {
        let name = depot_path(library, '/');
        let line = text.lines().find(|line| {
            line.split_whitespace()
                .last()
                .is_some_and(|last| last.replace('\\', "/") == name)
        })?;
        let mut columns = line.split_whitespace();
        let size_bytes = columns.next()?.parse().ok()?;
        let _chunk_count = columns.next()?;
        let sha1 = Sha1::parse(&columns.next()?.to_ascii_lowercase())?;
        files.push(ManifestFile {
            library,
            size_bytes,
            sha1,
        });
    }
    Some(DepotManifest { manifest_id, files })
}

pub(crate) fn manifest_file_stem() -> String {
    format!("manifest_{DEPOT_ID}")
}

pub(crate) fn depot_path(library: GameLibrary, separator: char) -> String {
    let mut path = library.directories().join(&separator.to_string());
    path.push(separator);
    path.push_str(library.file_name());
    path
}

fn hex_digit_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn a_sha1_is_40_lowercase_hex_digits() {
        let text = "62bea9a523523ecca9713ed3e57fa7fca86d6d25";
        assert_eq!(
            Sha1::parse(text).map(|sha1| sha1.to_string()),
            Some(text.to_owned())
        );
        assert_eq!(Sha1::parse(&text.to_ascii_uppercase()), None);
        assert_eq!(Sha1::parse(&text[..39]), None);
        assert_eq!(Sha1::parse(&format!("{}g", &text[..39])), None);
    }

    #[test]
    fn a_sha1_is_computed_from_the_content() {
        assert_eq!(
            Sha1::from_content(b"abc").to_string(),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }

    const MANIFEST: &str = "Content Manifest for Depot 1422452 \n\nManifest ID / date     : 2693602205848239566 / 11/06/2026 00:43:03 \nTotal number of files  : 107 \n\n          Size Chunks File SHA                                 Flags Name\n       9302680      9 0bc12517a8ee4173867d54081a6d26527ab62672     0 game\\bin\\win64\\animationsystem.dll\n       2837144      3 a9d4feaf473c5be6db2c8170898ea163d71a9d0c     0 game\\bin\\win64\\networksystem.dll\n        445592      1 254d25128e6b90797750f81bf1ede081aa3c7b4c     0 game\\bin\\win64\\schemasystem.dll\n       3980440      4 17f59cbdcd2d6446f80ba5e8e5acce2396681a94     0 game\\bin\\win64\\tier0.dll\n             9      1 ffffffffffffffffffffffffffffffffffffffff     0 game\\bin\\win64\\engine2.dll\n      64616088     62 62bea9a523523ecca9713ed3e57fa7fca86d6d25     0 game\\citadel\\bin\\win64\\server.dll\n";

    #[test]
    fn the_manifest_id_and_every_library_are_read() -> TestResult {
        let manifest = parse_manifest(MANIFEST);
        assert_eq!(
            manifest.as_ref().map(|manifest| manifest.manifest_id.get()),
            Some(2_693_602_205_848_239_566)
        );
        assert_eq!(
            manifest.map(|manifest| manifest.files[4].clone()),
            Some(ManifestFile {
                library: GameLibrary::Server,
                size_bytes: 64_616_088,
                sha1: Sha1::parse("62bea9a523523ecca9713ed3e57fa7fca86d6d25")
                    .ok_or("not a SHA-1")?,
            })
        );
        Ok(())
    }

    #[test]
    fn a_listing_with_forward_slashes_is_read_the_same() {
        let listing = MANIFEST.replace('\\', "/");
        assert_eq!(parse_manifest(&listing), parse_manifest(MANIFEST));
        assert!(parse_manifest(&listing).is_some());
    }

    #[test]
    fn a_manifest_without_a_library_is_refused() {
        for library in GameLibrary::ALL {
            let incomplete = MANIFEST
                .lines()
                .filter(|line| !line.ends_with(library.file_name()))
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(parse_manifest(&incomplete), None, "missing {library}");
        }
    }
}
