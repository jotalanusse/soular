use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};

use soular_ids::{Sha256, Sha256Hasher};

use super::SourceError;
use super::bytes::Bytes;

const SIGNATURE: u32 = 0x55aa_1234;
const VERSION: u32 = 2;
const HEADER_SIZE_BYTES: usize = 28;
const INLINE_ARCHIVE: u16 = 0x7fff;
const ENTRY_TERMINATOR: u16 = 0xffff;
const MAX_MEMBER_SIZE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub struct PackageDirectory<'data> {
    members: BTreeMap<String, PackageMember<'data>>,
}

impl<'data> PackageDirectory<'data> {
    pub fn read(bytes: &'data [u8], paths: &[&str]) -> Result<Self, SourceError> {
        Self::read_selected(bytes, bytes.len() as u64, paths, |_| false)
    }

    pub fn read_extension(bytes: &'data [u8], extension: &str) -> Result<Self, SourceError> {
        Self::read_selected(bytes, bytes.len() as u64, &[], |suffix| {
            suffix == extension.as_bytes()
        })
    }

    pub fn read_all(bytes: &'data [u8]) -> Result<Self, SourceError> {
        Self::read_tree(bytes, bytes.len() as u64)
    }

    pub fn read_tree(bytes: &'data [u8], file_size_bytes: u64) -> Result<Self, SourceError> {
        Self::read_selected(bytes, file_size_bytes, &[], |_| true)
    }

    pub fn read_index(mut source: impl Read + Seek) -> Result<Vec<u8>, SourceError> {
        let mut header = [0; HEADER_SIZE_BYTES];
        source.read_exact(&mut header)?;
        let mut fields = Bytes::new(&header);
        if fields.unsigned_integer()? != SIGNATURE || fields.unsigned_integer()? != VERSION {
            return Err(SourceError::Invalid("expected a VPK version 2 directory"));
        }
        let size_bytes = u64::from(fields.unsigned_integer()?) + HEADER_SIZE_BYTES as u64;
        if size_bytes > source.seek(SeekFrom::End(0))? {
            return Err(SourceError::Invalid("truncated VPK directory tree"));
        }
        let size_bytes = usize::try_from(size_bytes)
            .map_err(|_| SourceError::Invalid("VPK directory tree exceeds the address space"))?;
        let mut bytes = vec![0; size_bytes];
        bytes[..HEADER_SIZE_BYTES].copy_from_slice(&header);
        source.seek(SeekFrom::Start(HEADER_SIZE_BYTES as u64))?;
        source.read_exact(&mut bytes[HEADER_SIZE_BYTES..])?;
        Ok(bytes)
    }

    fn read_selected(
        bytes: &'data [u8],
        file_size_bytes: u64,
        paths: &[&str],
        include_extension: impl Fn(&[u8]) -> bool,
    ) -> Result<Self, SourceError> {
        let mut header = Bytes::new(bytes);
        if header.unsigned_integer()? != SIGNATURE || header.unsigned_integer()? != VERSION {
            return Err(SourceError::Invalid("expected a VPK version 2 directory"));
        }
        let tree_size_bytes = header.unsigned_integer()? as usize;
        let inline_size_bytes = u64::from(header.unsigned_integer()?);
        header.take(HEADER_SIZE_BYTES - 16)?;
        let mut tree = Bytes::new(header.take(tree_size_bytes)?);
        let inline_offset_bytes = (HEADER_SIZE_BYTES + tree_size_bytes) as u64;
        if inline_offset_bytes + inline_size_bytes > file_size_bytes {
            return Err(SourceError::Invalid("truncated VPK inline data"));
        }
        let mut members = BTreeMap::new();
        loop {
            let extension = tree.terminated()?;
            if extension.is_empty() {
                break;
            }
            let include = include_extension(extension);
            let candidates: Vec<_> = paths
                .iter()
                .filter_map(|&path| {
                    let (stem, suffix) = path.rsplit_once('.')?;
                    let (directory, stem) = stem.rsplit_once('/').unwrap_or((" ", stem));
                    (suffix.as_bytes() == extension).then_some((
                        directory.as_bytes(),
                        stem.as_bytes(),
                        path,
                    ))
                })
                .collect();
            loop {
                let directory = tree.terminated()?;
                if directory.is_empty() {
                    break;
                }
                loop {
                    let stem = tree.terminated()?;
                    if stem.is_empty() {
                        break;
                    }
                    let mut member = PackageMember::parse(&mut tree)?;
                    let path = if include {
                        member_path(directory, stem, extension)?
                    } else if let Some((_, _, path)) = candidates
                        .iter()
                        .find(|(parent, name, _)| *parent == directory && *name == stem)
                    {
                        (*path).to_owned()
                    } else {
                        continue;
                    };
                    if member.archive_index.is_none() && member.size_bytes > 0 {
                        if member.end_bytes() > inline_size_bytes {
                            return Err(SourceError::Invalid(
                                "member extends beyond VPK inline data",
                            ));
                        }
                        member.offset_bytes += inline_offset_bytes;
                    }
                    match members.entry(path) {
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            entry.insert(member);
                        }
                        std::collections::btree_map::Entry::Occupied(entry) => {
                            return Err(SourceError::DuplicateMember(entry.key().clone()));
                        }
                    }
                }
            }
        }
        if !tree.remaining().is_empty() {
            return Err(SourceError::Invalid(
                "unexpected bytes after the VPK directory tree",
            ));
        }
        for &path in paths {
            if !members.contains_key(path) {
                return Err(SourceError::MissingMember(path.to_owned()));
            }
        }
        Ok(Self { members })
    }

    pub fn members(&self) -> impl Iterator<Item = (&str, &PackageMember<'data>)> {
        self.members
            .iter()
            .map(|(path, member)| (path.as_str(), member))
    }
}

#[derive(Debug)]
pub struct PackageMember<'data> {
    pub archive_index: Option<u16>,
    pub offset_bytes: u64,
    pub size_bytes: u32,
    pub crc32: u32,
    pub preload: &'data [u8],
}

impl<'data> PackageMember<'data> {
    fn parse(tree: &mut Bytes<'data>) -> Result<Self, SourceError> {
        let crc32 = tree.unsigned_integer()?;
        let preload_size_bytes = tree.unsigned_short()?;
        let archive = tree.unsigned_short()?;
        let offset_bytes = u64::from(tree.unsigned_integer()?);
        let size_bytes = tree.unsigned_integer()?;
        if tree.unsigned_short()? != ENTRY_TERMINATOR {
            return Err(SourceError::Invalid(
                "invalid VPK directory record terminator",
            ));
        }
        let preload = tree.take(usize::from(preload_size_bytes))?;
        let archive_index = (size_bytes > 0 && archive != INLINE_ARCHIVE).then_some(archive);
        Ok(Self {
            archive_index,
            offset_bytes,
            size_bytes,
            crc32,
            preload,
        })
    }

    pub fn end_bytes(&self) -> u64 {
        self.offset_bytes + u64::from(self.size_bytes)
    }

    pub fn reconstruct(&self, source: impl Read + Seek) -> Result<Vec<u8>, SourceError> {
        let size_bytes = self.preload.len() + self.size_bytes as usize;
        if size_bytes > MAX_MEMBER_SIZE_BYTES {
            return Err(SourceError::Invalid(
                "VPK member exceeds the supported size limit",
            ));
        }
        let mut bytes = Vec::with_capacity(size_bytes);
        self.read_verified(source, |chunk| bytes.write_all(chunk))?;
        Ok(bytes)
    }

    /// Copies the complete member and checks its CRC-32 before yielding a SHA-256.
    /// The caller discards the output when verification fails.
    pub fn copy_verified(
        &self,
        source: impl Read + Seek,
        mut output: impl Write,
    ) -> Result<Sha256, SourceError> {
        let mut digest = Sha256Hasher::default();
        self.read_verified(source, |bytes| {
            digest.update(bytes);
            output.write_all(bytes)
        })?;
        Ok(digest.into_sha256())
    }

    fn read_verified(
        &self,
        mut source: impl Read + Seek,
        mut write: impl FnMut(&[u8]) -> std::io::Result<()>,
    ) -> Result<(), SourceError> {
        let mut checksum = crc32fast::Hasher::new();
        checksum.update(self.preload);
        write(self.preload)?;
        if self.size_bytes > 0 {
            let Some(end_bytes) = self.offset_bytes.checked_add(u64::from(self.size_bytes)) else {
                return Err(SourceError::Invalid("VPK member extent overflows"));
            };
            if end_bytes > source.seek(SeekFrom::End(0))? {
                return Err(SourceError::Invalid(
                    "VPK member extends beyond its source file",
                ));
            }
            source.seek(SeekFrom::Start(self.offset_bytes))?;
            let mut buffer = [0; 16 * 1024];
            let mut remaining_bytes = self.size_bytes as usize;
            while remaining_bytes > 0 {
                let chunk_size_bytes = remaining_bytes.min(buffer.len());
                let chunk = &mut buffer[..chunk_size_bytes];
                source.read_exact(chunk)?;
                remaining_bytes -= chunk_size_bytes;
                checksum.update(chunk);
                write(chunk)?;
            }
        }
        let actual = checksum.finalize();
        if actual != self.crc32 {
            return Err(SourceError::Checksum {
                expected: self.crc32,
                actual,
            });
        }
        Ok(())
    }
}

fn member_path(directory: &[u8], stem: &[u8], extension: &[u8]) -> Result<String, SourceError> {
    let read = |bytes| {
        str::from_utf8(bytes).map_err(|_| SourceError::Invalid("invalid UTF-8 in VPK member name"))
    };
    let directory = read(directory)?;
    let stem = read(stem)?;
    let extension = read(extension)?;
    if directory == " " {
        Ok(format!("{stem}.{extension}"))
    } else {
        Ok(format!("{directory}/{stem}.{extension}"))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn a_member_joins_preload_bytes_and_validates_the_whole_crc() -> TestResult {
        let member = PackageMember {
            archive_index: Some(12),
            offset_bytes: 2,
            size_bytes: 2,
            crc32: 0xed82_cd11,
            preload: b"ab",
        };
        assert_eq!(member.reconstruct(Cursor::new(b"00cd00"))?, b"abcd");
        assert!(matches!(
            member.reconstruct(Cursor::new(b"00dc00")),
            Err(SourceError::Checksum { .. }),
        ));
        assert!(member.reconstruct(Cursor::new(b"00c")).is_err());
        Ok(())
    }

    #[test]
    fn a_large_texture_is_copied_and_hashed_without_the_gameplay_size_limit() -> TestResult {
        let bytes = vec![73; MAX_MEMBER_SIZE_BYTES + 1];
        let member = PackageMember {
            archive_index: Some(12),
            offset_bytes: 0,
            size_bytes: bytes.len().try_into()?,
            crc32: crc32fast::hash(&bytes),
            preload: &[],
        };
        assert_eq!(
            member.copy_verified(Cursor::new(&bytes), std::io::sink())?,
            Sha256::from_content(&bytes)
        );
        Ok(())
    }

    #[test]
    fn inventory_includes_each_extension_and_resolves_inline_offsets() -> TestResult {
        let mut tree = Vec::new();
        for (extension, path, stem, archive) in [
            ("vtex_c", "panorama/images", "icon", 4_u16),
            ("ttf", " ", "font", INLINE_ARCHIVE),
        ] {
            for name in [extension, path, stem] {
                tree.extend_from_slice(name.as_bytes());
                tree.push(0);
            }
            tree.extend_from_slice(&crc32fast::hash(b"ab").to_le_bytes());
            tree.extend_from_slice(&0_u16.to_le_bytes());
            tree.extend_from_slice(&archive.to_le_bytes());
            tree.extend_from_slice(&0_u32.to_le_bytes());
            tree.extend_from_slice(&2_u32.to_le_bytes());
            tree.extend_from_slice(&ENTRY_TERMINATOR.to_le_bytes());
            tree.extend_from_slice(&[0, 0]);
        }
        tree.push(0);

        let mut package = Vec::new();
        for word in [SIGNATURE, VERSION, u32::try_from(tree.len())?, 2, 0, 0, 0] {
            package.extend_from_slice(&word.to_le_bytes());
        }
        package.extend_from_slice(&tree);
        package.extend_from_slice(b"ab");

        let directory = PackageDirectory::read_all(&package)?;
        let members = directory.members().collect::<Vec<_>>();
        assert_eq!(
            members.iter().map(|(path, _)| *path).collect::<Vec<_>>(),
            ["font.ttf", "panorama/images/icon.vtex_c"]
        );
        assert_eq!(members[0].1.reconstruct(Cursor::new(&package))?, b"ab");
        assert_eq!(members[1].1.archive_index, Some(4));
        let selected = PackageDirectory::read_extension(&package, "vtex_c")?;
        assert_eq!(
            selected.members().map(|(path, _)| path).collect::<Vec<_>>(),
            ["panorama/images/icon.vtex_c"]
        );
        Ok(())
    }
}
