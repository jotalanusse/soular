use std::collections::BTreeMap;

use soular_game_data::{GAMEPLAY_RESOURCE_PATHS, PackageDirectory, SourceError};

pub(super) fn required_shards(bytes: &[u8]) -> Result<BTreeMap<u16, u64>, SourceError> {
    let mut shards = BTreeMap::<u16, u64>::new();
    let package = PackageDirectory::read(bytes, GAMEPLAY_RESOURCE_PATHS)?;
    for (_, member) in package.members() {
        if let Some(index) = member.archive_index {
            let size_bytes = shards.entry(index).or_default();
            *size_bytes = (*size_bytes).max(member.end_bytes());
        }
    }
    Ok(shards)
}

#[cfg(test)]
pub(super) mod tests {
    use soular_test_support::TestResult;

    use super::*;

    const SIGNATURE: u32 = 0x55aa_1234;
    const VERSION: u32 = 2;
    const INLINE_ARCHIVE: u16 = 0x7fff;
    const ENTRY_TERMINATOR: u16 = 0xffff;

    pub(in super::super) fn example_vpk() -> TestResult<Vec<u8>> {
        let mut tree = b"vdata_c\0".to_vec();
        for directory_name in ["scripts", "stats"] {
            tree.extend_from_slice(directory_name.as_bytes());
            let entries = GAMEPLAY_RESOURCE_PATHS.iter().filter_map(|path| {
                let (directory, file_name) = path.split_once('/')?;
                (directory == directory_name).then(|| file_name.trim_end_matches(".vdata_c"))
            });
            tree.push(0);
            for (index, entry) in entries.enumerate() {
                tree.extend_from_slice(entry.as_bytes());
                tree.push(0);
                tree.extend_from_slice(&0_u32.to_le_bytes());
                tree.extend_from_slice(&1_u16.to_le_bytes());
                let (archive, size) = match index {
                    0 => (INLINE_ARCHIVE, 2_u32),
                    1 => (212, 4_u32),
                    _ => (999, 0_u32),
                };
                tree.extend_from_slice(&archive.to_le_bytes());
                tree.extend_from_slice(&1_u32.to_le_bytes());
                tree.extend_from_slice(&size.to_le_bytes());
                tree.extend_from_slice(&ENTRY_TERMINATOR.to_le_bytes());
                tree.push(7);
            }
            tree.push(0);
        }
        tree.extend_from_slice(&[0, 0]);
        let mut bytes = Vec::new();
        for field in [SIGNATURE, VERSION, u32::try_from(tree.len())?, 3, 0, 0, 0] {
            bytes.extend_from_slice(&field.to_le_bytes());
        }
        bytes.extend(tree);
        bytes.extend_from_slice(b"abc");
        Ok(bytes)
    }

    #[test]
    fn selects_only_shards_with_gameplay_data() -> TestResult {
        assert_eq!(
            required_shards(&example_vpk()?)?,
            BTreeMap::from([(212, 5)])
        );
        Ok(())
    }

    #[test]
    fn rejects_truncated_inline_data() -> TestResult {
        let mut bytes = example_vpk()?;
        bytes.pop();
        assert!(required_shards(&bytes).is_err());
        Ok(())
    }
}
