use std::fs;
use std::io::{self, BufWriter, Read as _, Write};
use std::path::Path;

use tempfile::{Builder, NamedTempFile};

use soular_corpus::{CorpusDemo, ManifestEntry};
use soular_ids::Sha256;

use super::Result;

pub(super) fn pack(demo: &CorpusDemo, directory: &Path) -> Result<()> {
    let archive = soular_replay_file::archive_path(&directory.join(demo.file_name()));
    let mut temporary = prepare(&archive, ".dem.zst")?;
    soular_replay_file::compress(
        BufWriter::new(temporary.as_file_mut()),
        soular_replay_file::reader(&demo.path)?,
        demo.manifest_entry.size_bytes,
    )?;
    decode(io::sink(), temporary.path(), &demo.manifest_entry)?;
    temporary.persist_noclobber(archive)?;
    Ok(())
}

pub(super) fn restore(archive: &Path, directory: &Path, demos: &[ManifestEntry]) -> Result<()> {
    if !soular_replay_file::is_archive(archive) {
        return Err("Expected a .dem.zst archive".into());
    }
    let entry = demos
        .iter()
        .find(|entry| archive.file_stem() == Some(entry.file_name().as_ref()))
        .ok_or_else(|| format!("No manifest entry for {}", archive.display()))?;
    let destination = directory.join(entry.file_name());
    let mut temporary = prepare(&destination, ".dem")?;
    decode(temporary.as_file_mut(), archive, entry)?;
    temporary.persist_noclobber(destination)?;
    Ok(())
}

fn prepare(destination: &Path, suffix: &str) -> io::Result<NamedTempFile> {
    if destination.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Refusing to replace {}", destination.display()),
        ));
    }
    let directory = destination.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(directory)?;
    Builder::new().suffix(suffix).tempfile_in(directory)
}

fn decode(output: impl Write, archive: &Path, entry: &ManifestEntry) -> Result<()> {
    let input = soular_replay_file::reader(archive)?.take(entry.size_bytes.saturating_add(1));
    let (sha256, size_bytes) = Sha256::copy(input, output)?;
    if size_bytes != entry.size_bytes || sha256 != entry.sha256 {
        return Err(format!(
            "Restored {} does not match the corpus manifest",
            entry.file_name()
        )
        .into());
    }
    Ok(())
}
