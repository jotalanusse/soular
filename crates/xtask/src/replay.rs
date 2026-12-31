mod download;
#[cfg(test)]
mod tests;

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::num::{NonZeroU32, NonZeroU64};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use tempfile::Builder;

use soular_container::{CommandKind, DemoEnd, FrameReader};
use soular_corpus::{Corpus, ManifestEntry};
use soular_ids::{MatchId, Sha256, Sha256Hasher};
use soular_replay_file::{archive_path, compress, import_reader, is_archive, reader};

use crate::error::{FileError, XtaskError};
use crate::files::{create_directory, write_line};

#[derive(Debug, Subcommand)]
pub(crate) enum ReplayCommand {
    #[command(about = "Import a raw demo or a complete Valve download")]
    Import {
        #[command(flatten)]
        target: Target,
        #[arg(help = "Local demo or CDN file, including .dem.bz2")]
        source: PathBuf,
    },
    #[command(about = "Fetch and verify a public Valve replay")]
    Download {
        #[command(flatten)]
        target: Target,
        #[arg(long, help = "Valve replay server number")]
        cluster: NonZeroU32,
        #[arg(long, help = "Public replay salt for this match")]
        salt: NonZeroU64,
    },
}

#[derive(Debug, Args)]
pub(crate) struct Target {
    #[arg(long, help = "Match ID used for the file name and manifest lookup")]
    match_id: NonZeroU64,
    #[arg(
        long,
        help = "Destination directory, defaulting to the configured corpus directory"
    )]
    directory: Option<PathBuf>,
    #[arg(
        long = "raw",
        help = "Store a raw .dem test fixture instead of a level 22 .dem.zst archive"
    )]
    is_raw: bool,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ReplayError {
    #[error("a replay already exists at {path}")]
    AlreadyExists { path: PathBuf },
    #[error("the download checksum does not match for match {match_id}")]
    DownloadChecksumMismatch { match_id: MatchId },
    #[error("invalid replay for match {match_id}")]
    InvalidDemo {
        match_id: MatchId,
        source: soular_container::ContainerError,
    },
    #[error("match {match_id} does not start with a demo file header")]
    MissingHeader { match_id: MatchId },
    #[error("match {match_id} has no stop frame or contains recovery frames")]
    IncompleteDemo { match_id: MatchId },
    #[error("the decoded size or SHA-256 differs from the manifest for match {match_id}")]
    ManifestMismatch { match_id: MatchId },
    #[error("the stored file does not reproduce match {match_id} exactly")]
    OutputMismatch { match_id: MatchId },
}

struct ReplayDigest<R> {
    input: R,
    hasher: Sha256Hasher,
}

impl<R: Read> Read for ReplayDigest<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let bytes_read = self.input.read(buffer)?;
        self.hasher.update(&buffer[..bytes_read]);
        Ok(bytes_read)
    }
}

pub(crate) fn run(command: &ReplayCommand, output: &mut impl Write) -> Result<(), XtaskError> {
    let corpus = Corpus::open_workspace()?;
    let target = match command {
        ReplayCommand::Import { target, .. } | ReplayCommand::Download { target, .. } => target,
    };
    let match_id = MatchId(target.match_id.get());
    let directory = target
        .directory
        .as_deref()
        .unwrap_or_else(|| corpus.demos_directory());
    let raw = directory.join(format!("{match_id}.dem"));
    let archive = archive_path(&raw);
    require_absent(&archive)?;
    let destination = if target.is_raw {
        require_absent(&raw)?;
        raw
    } else {
        archive
    };
    let expected = corpus
        .manifest()
        .demos
        .iter()
        .find(|entry| entry.match_id == match_id);
    let scratch;
    let source = match command {
        ReplayCommand::Import { source, .. } => source.clone(),
        ReplayCommand::Download { cluster, salt, .. } => {
            scratch = tempfile::tempdir().map_err(|source| FileError::FileUnwritable {
                path: std::env::temp_dir(),
                source,
            })?;
            download::fetch(scratch.path(), match_id, *cluster, *salt)?
        }
    };
    create_directory(directory)?;
    let (sha256, size_bytes) = store(&source, &destination, match_id, expected)?;
    write_line(
        output,
        &format!("match_id = {match_id}\nsize_bytes = {size_bytes}\nsha256 = \"{sha256}\""),
    )
}

fn require_absent(path: &Path) -> Result<(), XtaskError> {
    if path
        .try_exists()
        .map_err(|source| FileError::FileUnreadable {
            path: path.to_owned(),
            source,
        })?
    {
        return Err(ReplayError::AlreadyExists {
            path: path.to_owned(),
        }
        .into());
    }
    Ok(())
}

fn store(
    source: &Path,
    destination: &Path,
    match_id: MatchId,
    expected: Option<&ManifestEntry>,
) -> Result<(Sha256, u64), XtaskError> {
    let unreadable = |error| FileError::FileUnreadable {
        path: source.to_owned(),
        source: error,
    };
    let unwritable = |error| FileError::FileUnwritable {
        path: destination.to_owned(),
        source: error,
    };
    let compressed = is_archive(destination);
    let mut staged = Builder::new()
        .suffix(if compressed { ".dem.zst" } else { ".dem" })
        .tempfile_in(destination.parent().unwrap_or_else(|| Path::new(".")))
        .map_err(unwritable)?;
    let input = import_reader(source).map_err(unreadable)?;
    let identity = if compressed {
        inspect(input, match_id)?
    } else {
        Sha256::copy(input, staged.as_file_mut()).map_err(unwritable)?
    };
    if expected.is_some_and(|entry| (entry.sha256, entry.size_bytes) != identity) {
        return Err(ReplayError::ManifestMismatch { match_id }.into());
    }
    if compressed {
        let input = import_reader(source).map_err(unreadable)?;
        compress(BufWriter::new(staged.as_file_mut()), input, identity.1).map_err(unwritable)?;
    }
    staged.as_file().sync_all().map_err(unwritable)?;
    let stored = reader(staged.path()).map_err(unwritable)?;
    let verified = if compressed {
        Sha256::from_reader(stored).map_err(unwritable)?
    } else {
        inspect(stored, match_id)?
    };
    if verified != identity {
        return Err(ReplayError::OutputMismatch { match_id }.into());
    }
    staged
        .persist_noclobber(destination)
        .map_err(|error| unwritable(error.error))?;
    Ok(identity)
}

fn inspect(input: impl Read, match_id: MatchId) -> Result<(Sha256, u64), ReplayError> {
    let mut digest = ReplayDigest {
        input,
        hasher: Sha256Hasher::default(),
    };
    let invalid = |source| ReplayError::InvalidDemo { match_id, source };
    let mut frames = FrameReader::new(BufReader::with_capacity(
        Sha256::READ_BUFFER_SIZE_BYTES,
        &mut digest,
    ))
    .map_err(invalid)?;
    let first = frames.next_frame().map_err(invalid)?;
    if !matches!(first, Some(frame) if frame.kind == CommandKind::FileHeader)
        || frames.read_body().map_err(invalid)?.is_empty()
    {
        return Err(ReplayError::MissingHeader { match_id });
    }
    while let Some(frame) = frames.next_frame().map_err(invalid)? {
        if frame.kind == CommandKind::Recovery {
            return Err(ReplayError::IncompleteDemo { match_id });
        }
        frames.read_body().map_err(invalid)?;
    }
    if frames.end() != Some(DemoEnd::Stopped) {
        return Err(ReplayError::IncompleteDemo { match_id });
    }
    let size_bytes = frames.offset_bytes();
    Ok((digest.hasher.into_sha256(), size_bytes))
}
