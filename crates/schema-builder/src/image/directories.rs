use crate::error::ImageProblem;

use super::{Import, Rva, file_u32, file_u32s, image_c_string, read_array, rva_of};

const EXPORT_DIRECTORY_SIZE_BYTES: usize = 40;
const EXPORT_TABLES_POSITION: usize = 20;
const IMPORT_DESCRIPTOR_SIZE_BYTES: usize = 20;
const IMPORT_NAME_POSITION: usize = 12;
const IMPORT_BY_ORDINAL_FLAG: u64 = 1 << 63;
const IMPORT_HINT_NAME_MASK: u64 = 0x7fff_ffff;
const IMPORT_HINT_SIZE_BYTES: usize = 2;
const RUNTIME_FUNCTION_SIZE_BYTES: usize = 12;
const UNWIND_CHAIN_INFO_FLAG: u8 = 0x4;
const UNWIND_FLAGS_SHIFT: u8 = 3;
const UNWIND_CODE_COUNT_POSITION: usize = 2;
const UNWIND_CODE_SIZE_BYTES: usize = 2;
const UNWIND_INFO_HEADER_SIZE_BYTES: usize = 4;
const MAX_UNWIND_CHAIN_ENTRIES: usize = 32;
const RELOCATION_BLOCK_HEADER_SIZE_BYTES: usize = 8;
const RELOCATION_BLOCK_SIZE_POSITION: usize = 4;
const RELOCATION_TYPE_SHIFT: u16 = 12;
const RELOCATION_OFFSET_MASK: u16 = 0xfff;
const RELOCATION_TYPE_DIR64: u16 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuntimeFunction {
    pub(crate) start: Rva,
    pub(crate) end: Rva,
    pub(crate) function_start: Rva,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RelocatedPointer {
    pub(crate) slot: Rva,
    pub(crate) target: Rva,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DataDirectory {
    pub(super) position: usize,
    pub(super) size_bytes: usize,
}

#[derive(Debug, Clone, Copy)]
struct UnwindEntry {
    start: u32,
    end: u32,
    unwind_info: u32,
}

pub(super) fn read_exports(
    bytes: &[u8],
    directory: DataDirectory,
) -> Result<Vec<String>, ImageProblem> {
    if directory.position == 0 || directory.size_bytes == 0 {
        return Ok(Vec::new());
    }
    if directory.size_bytes < EXPORT_DIRECTORY_SIZE_BYTES {
        return Err(ImageProblem::Truncated);
    }
    let [function_count, name_count, functions, names, ordinals] =
        file_u32s(bytes, directory.position + EXPORT_TABLES_POSITION)?.map(|value| value as usize);
    let table_fits = |position_bytes: usize, entry_count: usize, entry_size_bytes: usize| {
        entry_count
            .checked_mul(entry_size_bytes)
            .and_then(|size_bytes| position_bytes.checked_add(size_bytes))
            .is_some_and(|end| end <= bytes.len())
    };
    if !table_fits(functions, function_count, 4)
        || !table_fits(names, name_count, 4)
        || !table_fits(ordinals, name_count, 2)
    {
        return Err(ImageProblem::Truncated);
    }
    let mut exports = Vec::with_capacity(name_count);
    for index in 0..name_count {
        let ordinal = usize::from(u16::from_le_bytes(
            read_array(bytes, ordinals + index * 2).ok_or(ImageProblem::Truncated)?,
        ));
        if ordinal >= function_count {
            return Err(ImageProblem::Truncated);
        }
        let function = file_u32(bytes, functions + ordinal * 4)? as usize;
        if function == 0 || function >= bytes.len() {
            return Err(ImageProblem::Truncated);
        }
        let name = file_u32(bytes, names + index * 4)? as usize;
        exports.push(image_c_string(bytes, name)?);
    }
    Ok(exports)
}

pub(super) fn read_imports(
    bytes: &[u8],
    directory: DataDirectory,
) -> Result<Vec<Import>, ImageProblem> {
    let mut imports = Vec::new();
    if directory.size_bytes == 0 {
        return Ok(imports);
    }
    let end = directory
        .position
        .checked_add(directory.size_bytes)
        .ok_or(ImageProblem::Truncated)?;
    let mut descriptor = directory.position;
    while descriptor + IMPORT_DESCRIPTOR_SIZE_BYTES <= end {
        let lookup_table = file_u32(bytes, descriptor)? as usize;
        let [name_position, address_table] =
            file_u32s(bytes, descriptor + IMPORT_NAME_POSITION)?.map(|value| value as usize);
        if name_position == 0 {
            return Ok(imports);
        }
        let library_name = image_c_string(bytes, name_position)?;
        let names_table = if lookup_table == 0 {
            address_table
        } else {
            lookup_table
        };
        for index in 0.. {
            let entry = read_array(bytes, names_table + index * 8)
                .map(u64::from_le_bytes)
                .ok_or(ImageProblem::Truncated)?;
            if entry == 0 {
                break;
            }
            if entry & IMPORT_BY_ORDINAL_FLAG != 0 {
                continue;
            }
            let hint_name = usize::try_from(entry & IMPORT_HINT_NAME_MASK)
                .map_err(|_| ImageProblem::Truncated)?;
            let name = image_c_string(bytes, hint_name + IMPORT_HINT_SIZE_BYTES)?;
            let slot = rva_of(address_table + index * 8).ok_or(ImageProblem::Truncated)?;
            imports.push(Import {
                library_name: library_name.clone(),
                name,
                slot,
            });
        }
        descriptor += IMPORT_DESCRIPTOR_SIZE_BYTES;
    }
    Ok(imports)
}

pub(super) fn read_runtime_functions(
    bytes: &[u8],
    directory: DataDirectory,
) -> Result<Vec<RuntimeFunction>, ImageProblem> {
    let function_count = directory.size_bytes / RUNTIME_FUNCTION_SIZE_BYTES;
    let table_size_bytes = function_count * RUNTIME_FUNCTION_SIZE_BYTES;
    if table_size_bytes > bytes.len().saturating_sub(directory.position) {
        return Err(ImageProblem::Truncated);
    }
    let mut entries = Vec::with_capacity(function_count);
    for index in 0..function_count {
        let entry = read_unwind_entry(
            bytes,
            directory.position + index * RUNTIME_FUNCTION_SIZE_BYTES,
        )
        .ok_or(ImageProblem::Truncated)?;
        if entry.start != 0 {
            entries.push(entry);
        }
    }
    entries.sort_by_key(|entry| entry.start);
    Ok(entries
        .iter()
        .map(|entry| RuntimeFunction {
            start: Rva(entry.start),
            end: Rva(entry.end),
            function_start: Rva(first_part(bytes, &entries, *entry).start),
        })
        .collect())
}

pub(super) fn read_relocated_pointers(
    bytes: &[u8],
    preferred_base: u64,
    directory: DataDirectory,
) -> Result<Vec<RelocatedPointer>, ImageProblem> {
    let mut pointers = Vec::new();
    let end = directory
        .position
        .checked_add(directory.size_bytes)
        .ok_or(ImageProblem::Truncated)?;
    let mut block = directory.position;
    while block + RELOCATION_BLOCK_HEADER_SIZE_BYTES <= end {
        let page = file_u32(bytes, block)?;
        let block_size = file_u32(bytes, block + RELOCATION_BLOCK_SIZE_POSITION)? as usize;
        let block_end = block
            .checked_add(block_size)
            .filter(|block_end| *block_end <= end)
            .ok_or(ImageProblem::Truncated)?;
        if block_size < RELOCATION_BLOCK_HEADER_SIZE_BYTES {
            return Err(ImageProblem::Truncated);
        }
        for entry_position in (block + RELOCATION_BLOCK_HEADER_SIZE_BYTES..block_end).step_by(2) {
            let entry = read_array(bytes, entry_position)
                .map(u16::from_le_bytes)
                .ok_or(ImageProblem::Truncated)?;
            if entry >> RELOCATION_TYPE_SHIFT != RELOCATION_TYPE_DIR64 {
                continue;
            }
            let slot = page
                .checked_add(u32::from(entry & RELOCATION_OFFSET_MASK))
                .ok_or(ImageProblem::Truncated)?;
            let address = read_array(bytes, slot as usize)
                .map(u64::from_le_bytes)
                .ok_or(ImageProblem::Truncated)?;
            let Some(target) = address
                .checked_sub(preferred_base)
                .and_then(|offset| u32::try_from(offset).ok())
            else {
                continue;
            };
            pointers.push(RelocatedPointer {
                slot: Rva(slot),
                target: Rva(target),
            });
        }
        block = block_end;
    }
    pointers.sort_unstable();
    Ok(pointers)
}

fn first_part(bytes: &[u8], entries: &[UnwindEntry], entry: UnwindEntry) -> UnwindEntry {
    let mut part = entry;
    for _ in 0..MAX_UNWIND_CHAIN_ENTRIES {
        let Some(parent) = chained_entry(bytes, part) else {
            return part;
        };
        part = entry_containing(entries, parent.start).unwrap_or(parent);
    }
    part
}

fn chained_entry(bytes: &[u8], entry: UnwindEntry) -> Option<UnwindEntry> {
    let info = usize::try_from(entry.unwind_info).ok()?;
    let flags = bytes.get(info)? >> UNWIND_FLAGS_SHIFT;
    if flags & UNWIND_CHAIN_INFO_FLAG == 0 {
        return None;
    }
    let code_count = usize::from(*bytes.get(info + UNWIND_CODE_COUNT_POSITION)?);
    let chained = info
        + UNWIND_INFO_HEADER_SIZE_BYTES
        + code_count.next_multiple_of(2) * UNWIND_CODE_SIZE_BYTES;
    read_unwind_entry(bytes, chained)
}

fn entry_containing(entries: &[UnwindEntry], position: u32) -> Option<UnwindEntry> {
    let index = entries.partition_point(|entry| entry.start <= position);
    let entry = *entries.get(index.checked_sub(1)?)?;
    (position < entry.end).then_some(entry)
}

fn read_unwind_entry(bytes: &[u8], position: usize) -> Option<UnwindEntry> {
    let [start, end, unwind_info] = file_u32s(bytes, position).ok()?;
    Some(UnwindEntry {
        start,
        end,
        unwind_info,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exported_functions() -> (Vec<u8>, DataDirectory) {
        let mut bytes = vec![0_u8; 0x120];
        for (position, value) in [
            (0x34, 2_u32),
            (0x38, 2),
            (0x3c, 0x80),
            (0x40, 0x90),
            (0x44, 0xa0),
            (0x80, 0x100),
            (0x84, 0x108),
            (0x90, 0xc0),
            (0x94, 0xd0),
        ] {
            bytes[position..position + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[0xa2..0xa4].copy_from_slice(&1_u16.to_le_bytes());
        bytes[0xc0..0xce].copy_from_slice(b"SteamAPI_Init\0");
        bytes[0xd0..0xe3].copy_from_slice(b"soular_stub_marker\0");
        (
            bytes,
            DataDirectory {
                position: 0x20,
                size_bytes: 40,
            },
        )
    }

    #[test]
    fn named_exports_resolve_through_their_function_ordinals() -> Result<(), ImageProblem> {
        let (bytes, directory) = exported_functions();
        assert_eq!(
            read_exports(&bytes, directory)?,
            ["SteamAPI_Init", "soular_stub_marker"]
        );
        Ok(())
    }

    #[test]
    fn invalid_export_tables_and_missing_function_entries_are_refused() {
        let (bytes, directory) = exported_functions();
        for (position, replacement) in [
            (0x38, u32::MAX.to_le_bytes().to_vec()),
            (0x40, u32::MAX.to_le_bytes().to_vec()),
            (0xa2, 2_u16.to_le_bytes().to_vec()),
            (0x84, 0_u32.to_le_bytes().to_vec()),
            (0x94, u32::MAX.to_le_bytes().to_vec()),
        ] {
            let mut damaged = bytes.clone();
            damaged[position..position + replacement.len()].copy_from_slice(&replacement);
            assert_eq!(
                read_exports(&damaged, directory),
                Err(ImageProblem::Truncated)
            );
        }
    }

    #[test]
    fn runtime_functions_that_fit_the_image_are_read_in_address_order() {
        let mut bytes = vec![0_u8; 0x28];
        for (position, value) in [
            (0x10, 0x300_u32),
            (0x14, 0x340),
            (0x1c, 0x100),
            (0x20, 0x180),
        ] {
            bytes[position..position + 4].copy_from_slice(&value.to_le_bytes());
        }
        let directory = DataDirectory {
            position: 0x10,
            size_bytes: 2 * RUNTIME_FUNCTION_SIZE_BYTES,
        };
        assert_eq!(
            read_runtime_functions(&bytes, directory),
            Ok(vec![
                RuntimeFunction {
                    start: Rva(0x100),
                    end: Rva(0x180),
                    function_start: Rva(0x100),
                },
                RuntimeFunction {
                    start: Rva(0x300),
                    end: Rva(0x340),
                    function_start: Rva(0x300),
                },
            ])
        );
    }

    #[test]
    fn an_exception_directory_past_the_image_is_refused_before_anything_is_allocated() {
        let bytes = vec![0_u8; 0x40];
        for size_bytes in [
            usize::MAX,
            bytes.len() + RUNTIME_FUNCTION_SIZE_BYTES,
            bytes.len() - 0x10 + RUNTIME_FUNCTION_SIZE_BYTES,
        ] {
            let directory = DataDirectory {
                position: 0x10,
                size_bytes,
            };
            assert_eq!(
                read_runtime_functions(&bytes, directory),
                Err(ImageProblem::Truncated),
                "{size_bytes}"
            );
        }
    }

    #[test]
    fn a_relocation_block_gives_its_dir64_pointers_relative_to_the_base() {
        let base = 0x1_8000_0000_u64;
        let mut bytes = vec![0_u8; 0x2000];
        bytes[0x1010..0x1018].copy_from_slice(&(base + 0x1234).to_le_bytes());
        bytes[0x1020..0x1028].copy_from_slice(&(base + 0x40).to_le_bytes());
        let block = 0x100;
        bytes[block..block + 4].copy_from_slice(&0x1000_u32.to_le_bytes());
        bytes[block + 4..block + 8].copy_from_slice(&14_u32.to_le_bytes());
        bytes[block + 8..block + 10].copy_from_slice(&0xa010_u16.to_le_bytes());
        bytes[block + 10..block + 12].copy_from_slice(&0x0000_u16.to_le_bytes());
        bytes[block + 12..block + 14].copy_from_slice(&0xa020_u16.to_le_bytes());
        let pointers = read_relocated_pointers(
            &bytes,
            base,
            DataDirectory {
                position: block,
                size_bytes: 14,
            },
        );
        assert_eq!(
            pointers,
            Ok(vec![
                RelocatedPointer {
                    slot: Rva(0x1010),
                    target: Rva(0x1234),
                },
                RelocatedPointer {
                    slot: Rva(0x1020),
                    target: Rva(0x40),
                },
            ])
        );
    }

    fn relocation_block(page: u32, block_size: u32, entry: u16) -> Vec<u8> {
        let mut bytes = vec![0_u8; 0x40];
        bytes[0x10..0x14].copy_from_slice(&page.to_le_bytes());
        bytes[0x14..0x18].copy_from_slice(&block_size.to_le_bytes());
        bytes[0x18..0x1a].copy_from_slice(&entry.to_le_bytes());
        bytes
    }

    #[test]
    fn a_relocation_page_at_the_top_of_the_address_space_is_refused() {
        for page in [0xffff_f000, 0xffff_f800] {
            let bytes = relocation_block(page, 10, 0xafff);
            let directory = DataDirectory {
                position: 0x10,
                size_bytes: 10,
            };
            assert_eq!(
                read_relocated_pointers(&bytes, 0, directory),
                Err(ImageProblem::Truncated),
                "{page:#x}"
            );
        }
    }

    #[test]
    fn a_relocation_block_that_ends_past_its_directory_is_refused() {
        let bytes = relocation_block(0, 0x20, 0);
        let directory = DataDirectory {
            position: 0x10,
            size_bytes: 10,
        };
        assert_eq!(
            read_relocated_pointers(&bytes, 0, directory),
            Err(ImageProblem::Truncated)
        );
    }

    #[test]
    fn import_descriptors_past_the_end_of_their_directory_are_not_read() {
        let mut bytes = vec![0_u8; 0x100];
        for (descriptor, name) in [(0x10, 0xc0_u32), (0x24, 0xe0)] {
            bytes[descriptor..descriptor + 4].copy_from_slice(&0x80_u32.to_le_bytes());
            bytes[descriptor + 12..descriptor + 16].copy_from_slice(&name.to_le_bytes());
            bytes[descriptor + 16..descriptor + 20].copy_from_slice(&0x90_u32.to_le_bytes());
        }
        bytes[0x80..0x88].copy_from_slice(&0xd0_u64.to_le_bytes());
        bytes[0xc0..0xca].copy_from_slice(b"first.dll\0");
        bytes[0xd2..0xd9].copy_from_slice(b"Create\0");
        bytes[0xe0..0xeb].copy_from_slice(b"second.dll\0");
        let directory = DataDirectory {
            position: 0x10,
            size_bytes: IMPORT_DESCRIPTOR_SIZE_BYTES,
        };
        assert_eq!(
            read_imports(&bytes, directory),
            Ok(vec![Import {
                library_name: "first.dll".to_owned(),
                name: "Create".to_owned(),
                slot: Rva(0x90),
            }])
        );
    }
}
