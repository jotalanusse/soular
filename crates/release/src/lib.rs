#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair as _, UnparsedPublicKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use soular_ids::Sha256;

const WINDOWS_X64: &str = "x86_64-pc-windows-msvc";
const LINUX_X64: &str = "x86_64-unknown-linux-gnu";
pub const TARGETS: [&str; 2] = [WINDOWS_X64, LINUX_X64];
pub const FEED_NAME: &str = "soular-update.json";
pub const MAX_FEED_BYTES: u64 = 64 * 1024;
const MAX_PACKAGE_BYTES: u64 = 2_000_000_000;

#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    #[error("expected a stable major.minor.patch version")]
    Version,
    #[error("expected a full Git commit ID")]
    Commit,
    #[error("invalid Ed25519 update signing key")]
    Key,
    #[error("the update signature does not match the embedded key")]
    Signature,
    #[error("invalid or incomplete release packages")]
    Packages,
    #[error("unsupported desktop target")]
    Target,
    #[error("the downloaded package does not match its signed size and SHA-256")]
    Content,
    #[error("invalid update manifest")]
    Format(#[from] serde_json::Error),
    #[error("cannot read or write the release package")]
    File(#[from] io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub size_bytes: u64,
    pub sha256: Sha256,
}

impl Package {
    /// Writes at most one byte past the signed size. Only use the destination after success.
    pub fn download(&self, reader: impl Read, writer: impl Write) -> Result<(), ReleaseError> {
        let (digest, size) = Sha256::copy(reader.take(self.size_bytes.saturating_add(1)), writer)?;
        if digest != self.sha256 || size != self.size_bytes {
            return Err(ReleaseError::Content);
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: String,
    pub commit: String,
    pub packages: BTreeMap<String, Package>,
}

impl Manifest {
    pub fn collect(directory: &Path, version: &str, commit: &str) -> Result<Self, ReleaseError> {
        let mut packages = BTreeMap::new();
        for target in TARGETS {
            let path = directory.join(package_name(version, target)?);
            if !path.symlink_metadata()?.is_file() {
                return Err(ReleaseError::Packages);
            }
            let (sha256, size_bytes) = Sha256::from_reader(File::open(path)?)?;
            packages.insert(target.to_owned(), Package { size_bytes, sha256 });
        }
        let manifest = Self {
            version: version.to_owned(),
            commit: commit.to_owned(),
            packages,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), ReleaseError> {
        stable_version(&self.version)?;
        if self.commit.len() != 40 || !self.commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ReleaseError::Commit);
        }
        if self.packages.len() != TARGETS.len()
            || !TARGETS.iter().all(|target| {
                self.packages
                    .get(*target)
                    .is_some_and(|package| (1..=MAX_PACKAGE_BYTES).contains(&package.size_bytes))
            })
        {
            return Err(ReleaseError::Packages);
        }
        Ok(())
    }

    pub fn sign(&self, private_key: &str) -> Result<Vec<u8>, ReleaseError> {
        self.validate()?;
        let manifest = serde_json::to_string(self)?;
        let signature =
            STANDARD.encode(signing_key(private_key)?.sign(manifest.as_bytes()).as_ref());
        Ok(serde_json::to_vec(&SignedManifest {
            manifest,
            signature,
        })?)
    }

    pub fn verify(reader: impl Read, key: &str) -> Result<Self, ReleaseError> {
        let mut bytes = Vec::new();
        reader.take(MAX_FEED_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FEED_BYTES {
            return Err(ReleaseError::Packages);
        }
        let signed: SignedManifest = serde_json::from_slice(&bytes)?;
        let signature = STANDARD
            .decode(signed.signature)
            .map_err(|_| ReleaseError::Signature)?;
        UnparsedPublicKey::new(&ED25519, public_key(key)?)
            .verify(signed.manifest.as_bytes(), &signature)
            .map_err(|_| ReleaseError::Signature)?;
        let manifest: Self = serde_json::from_str(&signed.manifest)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn is_newer_than(&self, installed: &str) -> Result<bool, ReleaseError> {
        Ok(stable_version(&self.version)? > stable_version(installed)?)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedManifest {
    manifest: String,
    signature: String,
}

pub fn stable_version(text: &str) -> Result<Version, ReleaseError> {
    Version::parse(text)
        .ok()
        .filter(|version| version.pre.is_empty() && version.build.is_empty())
        .ok_or(ReleaseError::Version)
}

pub fn package_name(version: &str, target: &str) -> Result<String, ReleaseError> {
    stable_version(version)?;
    match target {
        WINDOWS_X64 => Ok(format!("soular-windows-x64-{version}.exe")),
        LINUX_X64 => Ok(format!("soular-linux-x64-{version}.appimage")),
        _ => Err(ReleaseError::Target),
    }
}

pub fn public_key(encoded: &str) -> Result<[u8; 32], ReleaseError> {
    STANDARD
        .decode(encoded)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(ReleaseError::Key)
}

pub fn generate_key() -> Result<String, ReleaseError> {
    let key =
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| ReleaseError::Key)?;
    Ok(STANDARD.encode(key.as_ref()))
}

pub fn verification_key(private_key: &str) -> Result<String, ReleaseError> {
    Ok(STANDARD.encode(signing_key(private_key)?.public_key().as_ref()))
}

fn signing_key(encoded: &str) -> Result<Ed25519KeyPair, ReleaseError> {
    let bytes = STANDARD.decode(encoded).map_err(|_| ReleaseError::Key)?;
    Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| ReleaseError::Key)
}
