#[cfg(feature = "extract")]
mod extract {
    use std::collections::BTreeMap;
    use std::error::Error;
    use std::fs::{self, File};
    use std::io::{self, BufWriter, Write as _};
    use std::path::{Path, PathBuf};

    use serde::Serialize;
    use soular_game_data::PackageDirectory;
    use soular_ids::Sha256;

    #[derive(Debug, Serialize)]
    struct Asset<'path> {
        path: &'path str,
        archive: &'path str,
        offset_bytes: u64,
        size_bytes: u32,
        preload_bytes: usize,
        crc32: u32,
        #[serde(rename = "extent_available")]
        is_extent_available: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        sha256: Option<Sha256>,
    }

    fn archive_name(
        index_name: &str,
        archive_index: Option<u16>,
    ) -> Result<String, Box<dyn Error>> {
        let Some(archive_index) = archive_index else {
            return Ok(index_name.to_owned());
        };
        let prefix = index_name
            .strip_suffix("_dir.vpk")
            .ok_or("a split VPK index must end in _dir.vpk")?;
        Ok(format!("{prefix}_{archive_index:03}.vpk"))
    }

    fn file_size(path: &Path) -> Result<Option<u64>, io::Error> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(metadata.is_file().then_some(metadata.len())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn inventory(index: &Path, paths: &[&str]) -> Result<(), Box<dyn Error>> {
        let index_name = index
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("expected a UTF-8 VPK file name")?;
        let bytes = fs::read(index)?;
        let directory = if paths.is_empty() {
            PackageDirectory::read_all(&bytes)?
        } else {
            PackageDirectory::read(&bytes, paths)?
        };
        let mut archives = BTreeMap::new();
        let mut output = BufWriter::new(io::stdout().lock());
        for (path, member) in directory.members() {
            let (archive, size_bytes) = match archives.entry(member.archive_index) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let archive = archive_name(index_name, member.archive_index)?;
                    let size_bytes = file_size(&index.with_file_name(&archive))?;
                    entry.insert((archive, size_bytes))
                }
            };
            let is_extent_available = member.size_bytes == 0
                || size_bytes.is_some_and(|size_bytes| member.end_bytes() <= size_bytes);
            let sha256 = if paths.is_empty() {
                None
            } else {
                let source = File::open(index.with_file_name(archive.as_str()))?;
                Some(Sha256::from_content(&member.reconstruct(source)?))
            };
            serde_json::to_writer(
                &mut output,
                &Asset {
                    path,
                    archive,
                    offset_bytes: member.offset_bytes,
                    size_bytes: member.size_bytes,
                    preload_bytes: member.preload.len(),
                    crc32: member.crc32,
                    is_extent_available,
                    sha256,
                },
            )?;
            output.write_all(b"\n")?;
        }
        output.flush()?;
        Ok(())
    }

    pub(super) fn run() -> Result<(), Box<dyn Error>> {
        let mut arguments = std::env::args_os().skip(1);
        let index = PathBuf::from(
            arguments
                .next()
                .ok_or("usage: asset_inventory VPK_INDEX [MEMBER ...]")?,
        );
        let members = arguments.collect::<Vec<_>>();
        let paths = members
            .iter()
            .map(|path| path.to_str().ok_or("expected a UTF-8 VPK member path"))
            .collect::<Result<Vec<_>, _>>()?;
        inventory(&index, &paths)
    }
}

#[cfg(feature = "extract")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    extract::run()
}

#[cfg(not(feature = "extract"))]
fn main() -> Result<(), &'static str> {
    Err("enable the extract feature to inventory VPK assets")
}
