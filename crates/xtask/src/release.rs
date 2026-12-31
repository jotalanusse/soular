mod version;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use soular_release::{FEED_NAME, Manifest, ReleaseError, generate_key, verification_key};

#[derive(Debug, clap::Subcommand)]
pub(crate) enum Command {
    #[command(about = "Print the desktop version for HEAD from full first-parent history")]
    Version,
    #[command(about = "Print the desktop version and native package filenames as JSON")]
    Plan,
    #[command(about = "Create a private update key outside the checkout and print its public key")]
    Keygen {
        #[arg(long, help = "New private key file outside the checkout")]
        output: PathBuf,
    },
    #[command(about = "Sign and verify the complete native package set for HEAD")]
    Manifest {
        #[arg(long, help = "Directory holding all native packages")]
        directory: PathBuf,
        #[arg(
            long = "dry-run",
            help = "Use a disposable signing key and leave no publishable feed"
        )]
        is_dry_run: bool,
    },
    #[command(about = "Verify an existing signed feed and its packages against HEAD")]
    Verify {
        #[arg(long, help = "Directory holding all native packages")]
        directory: PathBuf,
    },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CommandError {
    #[error(transparent)]
    Contract(#[from] ReleaseError),
    #[error("desktop release file operation failed")]
    File(#[from] io::Error),
    #[error("invalid workspace release line")]
    Workspace(#[from] toml::de::Error),
    #[error(
        "release history must be complete and the workspace version must advance as major.minor.0"
    )]
    History,
    #[error("the signing key must be stored outside the repository")]
    KeyPath,
    #[error("missing {0} for signed releases")]
    MissingKey(&'static str),
    #[error("release identity or package contents changed")]
    Mismatch,
}

pub(crate) fn run(
    command: &Command,
    root: &Path,
    output: &mut impl Write,
) -> Result<(), CommandError> {
    match command {
        Command::Version => writeln!(output, "{}", version::desktop(root)?)?,
        Command::Plan => writeln!(output, "{}", plan(root)?)?,
        Command::Keygen { output: path } => {
            let parent = path.parent().ok_or(CommandError::KeyPath)?.canonicalize()?;
            if parent.starts_with(root.canonicalize()?) {
                return Err(CommandError::KeyPath);
            }
            let key = generate_key()?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            write!(file, "{key}")?;
            file.as_file().sync_all()?;
            file.persist_noclobber(path).map_err(|error| error.error)?;
            writeln!(output, "{}", verification_key(&key)?)?;
        }
        Command::Manifest {
            directory,
            is_dry_run,
        } => {
            let manifest = collect(root, directory)?;
            let (private, public) = if *is_dry_run {
                let key = generate_key()?;
                let public = verification_key(&key)?;
                (key, public)
            } else {
                (
                    required("SOULAR_UPDATE_PRIVATE_KEY")?,
                    required("SOULAR_UPDATE_PUBLIC_KEY")?,
                )
            };
            let signed = manifest.sign(&private)?;
            if Manifest::verify(signed.as_slice(), &public)? != manifest {
                return Err(CommandError::Mismatch);
            }
            if !is_dry_run {
                File::create_new(directory.join(FEED_NAME))?.write_all(&signed)?;
            }
            writeln!(
                output,
                "Verified {} native packages for Soular {}",
                manifest.packages.len(),
                manifest.version
            )?;
        }
        Command::Verify { directory } => {
            let public = required("SOULAR_UPDATE_PUBLIC_KEY")?;
            let signed = File::open(directory.join(FEED_NAME))?;
            if Manifest::verify(signed, &public)? != collect(root, directory)? {
                return Err(CommandError::Mismatch);
            }
            writeln!(output, "Verified the signed desktop release")?;
        }
    }
    Ok(())
}

fn plan(root: &Path) -> Result<serde_json::Value, CommandError> {
    let version = version::desktop(root)?;
    let packages = package_names(&version)?;
    Ok(serde_json::json!({ "version": version, "packages": packages }))
}

fn package_names(version: &str) -> Result<BTreeMap<&'static str, String>, ReleaseError> {
    let mut names = BTreeMap::new();
    for target in soular_release::TARGETS {
        names.insert(target, soular_release::package_name(version, target)?);
    }
    Ok(names)
}

fn required(name: &'static str) -> Result<String, CommandError> {
    std::env::var(name).map_err(|_| CommandError::MissingKey(name))
}

fn collect(root: &Path, directory: &Path) -> Result<Manifest, CommandError> {
    let version = version::desktop(root)?;
    let commit = version::git(root, &["rev-parse", "HEAD"])?;
    let packages = package_names(&version)?;
    let manifest = Manifest::collect(directory, &version, &commit)?;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        if name != FEED_NAME && !packages.values().any(|file| name == file.as_str()) {
            return Err(ReleaseError::Packages.into());
        }
    }
    Ok(manifest)
}
