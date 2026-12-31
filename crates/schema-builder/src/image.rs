mod directories;
mod rtti;

use std::ops::Range;
use std::path::{Path, PathBuf};

use soular_ids::Sha256;

use crate::error::{ImageProblem, SchemaBuilderError};
use directories::{
    DataDirectory, read_exports, read_imports, read_relocated_pointers, read_runtime_functions,
};

pub(crate) use directories::{RelocatedPointer, RuntimeFunction};
pub(crate) use rtti::{RttiCandidate, RttiClass, RttiSubobject};

const DOS_SIGNATURE: &[u8; 2] = b"MZ";
const PE_SIGNATURE: &[u8; 4] = b"PE\0\0";
const PE_HEADER_OFFSET_POSITION: usize = 0x3c;
const FILE_HEADER_SIZE_BYTES: usize = 20;
const MACHINE_X86_64: u16 = 0x8664;
const SECTION_COUNT_POSITION: usize = 2;
const OPTIONAL_HEADER_SIZE_POSITION: usize = 16;
const OPTIONAL_HEADER_MAGIC_PE32_PLUS: u16 = 0x20b;
const IMAGE_BASE_POSITION: usize = 24;
const IMAGE_SIZES_POSITION: usize = 56;
const DATA_DIRECTORIES_POSITION: usize = 112;
const DATA_DIRECTORY_SIZE_BYTES: usize = 8;
const EXPORT_DIRECTORY_INDEX: usize = 0;
const IMPORT_DIRECTORY_INDEX: usize = 1;
const EXCEPTION_DIRECTORY_INDEX: usize = 3;
const RELOCATION_DIRECTORY_INDEX: usize = 5;
const THREAD_LOCAL_STORAGE_DIRECTORY_INDEX: usize = 9;
const SECTION_HEADER_SIZE_BYTES: usize = 40;
const SECTION_NAME_SIZE_BYTES: usize = 8;
const SECTION_SIZES_POSITION: usize = 8;
const SECTION_CHARACTERISTICS_POSITION: usize = 36;
const SECTION_EXECUTABLE_FLAG: u32 = 0x2000_0000;
const TLS_DIRECTORY_SIZE_BYTES: usize = 40;
const TLS_RAW_DATA_END_POSITION: u32 = 8;
const TLS_INDEX_POSITION: u32 = 16;
const TLS_ZERO_FILL_SIZE_POSITION: usize = 32;
const MAX_IMAGE_SIZE_BYTES: usize = 512 * 1024 * 1024;

#[expect(
    clippy::cast_possible_truncation,
    reason = "a pointer is 8 bytes, far below u32::MAX"
)]
const POINTER_SIZE_BYTES: u32 = crate::address::POINTER_SIZE_BYTES as u32;

const READ_ONLY_DATA_SECTION_NAME: &str = ".rdata";
const DATA_SECTION_NAME: &str = ".data";

/// A position in a library as loaded, relative to its base address (Windows' RVA).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rva(pub u32);

impl Rva {
    pub fn checked_add(self, size_bytes: u32) -> Option<Self> {
        self.0.checked_add(size_bytes).map(Self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub library_name: String,
    pub name: String,
    pub slot: Rva,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataSection {
    pub start: Rva,
    pub size_bytes: usize,
}

/// A Windows x64 library read from its file and laid out as the loader would map it,
/// so positions are the same as in the loaded library. Nothing is loaded or run.
#[derive(Debug, Clone)]
pub struct LibraryImage {
    path: PathBuf,
    source_sha256: Sha256,
    bytes: Vec<u8>,
    sections: Vec<Section>,
    exports: Vec<String>,
    imports: Vec<Import>,
    runtime_functions: Vec<RuntimeFunction>,
    pointers_by_slot: Vec<RelocatedPointer>,
    pointers_by_target: Vec<RelocatedPointer>,
    tls_directory: Option<Rva>,
}

impl LibraryImage {
    pub fn open(path: &Path) -> Result<Self, SchemaBuilderError> {
        let file = std::fs::read(path).map_err(|source| SchemaBuilderError::FileUnreadable {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_file_bytes(path, &file).map_err(|problem| SchemaBuilderError::InvalidImage {
            path: path.to_path_buf(),
            problem,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn source_sha256(&self) -> Sha256 {
        self.source_sha256
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn imports(&self) -> &[Import] {
        &self.imports
    }

    pub fn exports(&self) -> &[String] {
        &self.exports
    }

    pub(crate) fn import_slot(&self, library_name: &str, name: &str) -> Option<Rva> {
        self.imports
            .iter()
            .find(|import| {
                import.library_name.eq_ignore_ascii_case(library_name) && import.name == name
            })
            .map(|import| import.slot)
    }

    pub(crate) fn find_c_strings(&self, text: &str) -> Vec<Rva> {
        let Some(data) = self.section_range(READ_ONLY_DATA_SECTION_NAME) else {
            return Vec::new();
        };
        let mut needle = Vec::with_capacity(text.len() + 2);
        needle.push(0);
        needle.extend_from_slice(text.as_bytes());
        needle.push(0);
        positions_of(&self.bytes[data.clone()], &needle)
            .into_iter()
            .filter_map(|offset| rva_of(data.start + offset + 1))
            .collect()
    }

    pub(crate) fn rtti_vtables(&self, class_name: &str) -> Vec<Rva> {
        let name = format!(".?AV{class_name}@@");
        self.named_rtti_vtables(&name)
    }

    pub(crate) fn named_rtti_vtables(&self, name: &str) -> Vec<Rva> {
        let mut vtables: Vec<_> = self
            .rtti_candidates(name)
            .into_iter()
            .filter(|candidate| candidate.name == name)
            .filter_map(|candidate| candidate.class.ok())
            .flat_map(|class| class.subobjects)
            .filter(|subobject| {
                subobject.offset_bytes == 0 && subobject.constructor_displacement_bytes == 0
            })
            .map(|subobject| subobject.vtable)
            .collect();
        vtables.sort_unstable();
        vtables.dedup();
        vtables
    }

    pub(crate) fn vtable_functions(&self, vtable: Rva) -> Vec<Rva> {
        let mut functions = Vec::new();
        let mut slot = vtable;
        while let Some(target) = self.pointer_in_slot(slot)
            && self.is_executable(target)
        {
            functions.push(target);
            let Some(next) = slot.checked_add(POINTER_SIZE_BYTES) else {
                break;
            };
            slot = next;
        }
        functions
    }

    pub(crate) fn is_executable(&self, position: Rva) -> bool {
        let position = position.0 as usize;
        self.sections
            .iter()
            .any(|section| section.is_executable && section.range.contains(&position))
    }

    pub(crate) fn is_writable_data(&self, position: Rva) -> bool {
        self.section_range(DATA_SECTION_NAME)
            .is_some_and(|range| range.contains(&(position.0 as usize)))
    }

    pub fn data_section(&self) -> Option<DataSection> {
        let range = self.section_range(DATA_SECTION_NAME)?;
        Some(DataSection {
            start: rva_of(range.start)?,
            size_bytes: range.len(),
        })
    }

    pub fn runtime_function_ranges(
        &self,
        function: Rva,
    ) -> impl Iterator<Item = Range<usize>> + '_ {
        self.runtime_functions
            .iter()
            .filter(move |part| part.function_start == function)
            .map(|part| part.start.0 as usize..part.end.0 as usize)
    }

    pub(crate) fn runtime_functions(&self) -> &[RuntimeFunction] {
        &self.runtime_functions
    }

    pub(crate) fn relocated_pointers(&self) -> &[RelocatedPointer] {
        &self.pointers_by_slot
    }

    pub(crate) fn executable_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.sections
            .iter()
            .filter(|section| section.is_executable)
            .map(|section| section.range.clone())
    }

    pub(crate) fn file_backed_bytes(&self, position: Rva, size_bytes: usize) -> Option<&[u8]> {
        let start = usize::try_from(position.0).ok()?;
        let end = start.checked_add(size_bytes)?;
        let mut sections = self.sections.iter().filter(|section| {
            section.file_backed_range.start <= start && end <= section.file_backed_range.end
        });
        sections.next()?;
        if sections.next().is_some() {
            return None;
        }
        self.bytes.get(start..end)
    }

    pub(crate) fn c_string(&self, position: Rva, max_size_bytes: usize) -> Option<&str> {
        let start = usize::try_from(position.0).ok()?;
        let section = self
            .sections
            .iter()
            .find(|section| section.file_backed_range.contains(&start))?;
        let end = start
            .checked_add(max_size_bytes)?
            .min(section.file_backed_range.end);
        let bytes = self.bytes.get(start..end)?;
        let size_bytes = bytes.iter().position(|byte| *byte == 0)?;
        std::str::from_utf8(&bytes[..size_bytes]).ok()
    }

    pub(crate) fn thread_local_storage(&self) -> Option<ThreadLocalStorage> {
        let directory = self.tls_directory?;
        let record = self.file_backed_bytes(directory, TLS_DIRECTORY_SIZE_BYTES)?;
        let template = self.pointer_in_slot(directory)?;
        let template_end =
            self.pointer_in_slot(directory.checked_add(TLS_RAW_DATA_END_POSITION)?)?;
        let index = self.pointer_in_slot(directory.checked_add(TLS_INDEX_POSITION)?)?;
        let index_end = index.0.checked_add(4)? as usize;
        if !self.sections.iter().any(|section| {
            !section.is_executable
                && section.range.start <= index.0 as usize
                && index_end <= section.range.end
        }) {
            return None;
        }
        let size_bytes = template_end.0.checked_sub(template.0)?;
        self.file_backed_bytes(template, usize::try_from(size_bytes).ok()?)?;
        Some(ThreadLocalStorage {
            directory,
            template,
            index,
            size_bytes,
            zero_fill_size_bytes: read_array(record, TLS_ZERO_FILL_SIZE_POSITION)
                .map(u32::from_le_bytes)?,
        })
    }

    pub(crate) fn pointer_in_slot(&self, slot: Rva) -> Option<Rva> {
        let index = self
            .pointers_by_slot
            .binary_search_by_key(&slot, |pointer| pointer.slot)
            .ok()?;
        Some(self.pointers_by_slot[index].target)
    }

    pub(crate) fn pointers_to(&self, target: Rva) -> &[RelocatedPointer] {
        let start = self
            .pointers_by_target
            .partition_point(|pointer| pointer.target < target);
        let end = self
            .pointers_by_target
            .partition_point(|pointer| pointer.target <= target);
        &self.pointers_by_target[start..end]
    }

    fn section_range(&self, name: &str) -> Option<Range<usize>> {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .map(|section| section.range.clone())
    }

    fn from_file_bytes(path: &Path, file: &[u8]) -> Result<Self, ImageProblem> {
        if file.get(..DOS_SIGNATURE.len()) != Some(DOS_SIGNATURE.as_slice()) {
            return Err(ImageProblem::NotWindowsLibrary);
        }
        let pe_header = file_u32(file, PE_HEADER_OFFSET_POSITION)? as usize;
        let file_header = pe_header + PE_SIGNATURE.len();
        if file.get(pe_header..file_header) != Some(PE_SIGNATURE.as_slice()) {
            return Err(ImageProblem::NotWindowsLibrary);
        }
        let machine = file_u16(file, file_header)?;
        if machine != MACHINE_X86_64 {
            return Err(ImageProblem::UnsupportedMachine { machine });
        }
        let section_count = usize::from(file_u16(file, file_header + SECTION_COUNT_POSITION)?);
        let optional_header_size =
            usize::from(file_u16(file, file_header + OPTIONAL_HEADER_SIZE_POSITION)?);
        let optional_header = file_header + FILE_HEADER_SIZE_BYTES;
        if file_u16(file, optional_header)? != OPTIONAL_HEADER_MAGIC_PE32_PLUS {
            return Err(ImageProblem::Not64Bit);
        }
        let preferred_base = file_u64(file, optional_header + IMAGE_BASE_POSITION)?;
        let [image_size, headers_size] =
            file_u32s(file, optional_header + IMAGE_SIZES_POSITION)?.map(|size| size as usize);
        if image_size == 0 || image_size > MAX_IMAGE_SIZE_BYTES {
            return Err(ImageProblem::InvalidImageSize {
                size_bytes: image_size,
                limit: MAX_IMAGE_SIZE_BYTES,
            });
        }
        let mut bytes = vec![0; image_size];
        copy_into(&mut bytes, 0, file, 0..headers_size.min(file.len()))?;
        let section_table = optional_header + optional_header_size;
        let mut sections = Vec::with_capacity(section_count);
        for index in 0..section_count {
            let header = section_table + index * SECTION_HEADER_SIZE_BYTES;
            let name_bytes = file
                .get(header..header + SECTION_NAME_SIZE_BYTES)
                .ok_or(ImageProblem::Truncated)?;
            let name = String::from_utf8_lossy(name_bytes)
                .trim_end_matches('\0')
                .to_owned();
            let [virtual_size, virtual_address, raw_size, raw_position] =
                file_u32s(file, header + SECTION_SIZES_POSITION)?.map(|size| size as usize);
            let characteristics = file_u32(file, header + SECTION_CHARACTERISTICS_POSITION)?;
            let copied_size = raw_size.min(virtual_size);
            let raw_end = raw_position
                .checked_add(copied_size)
                .ok_or(ImageProblem::Truncated)?;
            let file_backed_end = virtual_address
                .checked_add(copied_size)
                .ok_or(ImageProblem::Truncated)?;
            copy_into(&mut bytes, virtual_address, file, raw_position..raw_end)?;
            let end = virtual_address
                .checked_add(virtual_size)
                .ok_or(ImageProblem::Truncated)?
                .min(image_size);
            sections.push(Section {
                name,
                range: virtual_address..end,
                file_backed_range: virtual_address..file_backed_end,
                is_executable: characteristics & SECTION_EXECUTABLE_FLAG != 0,
            });
        }
        let directories = optional_header + DATA_DIRECTORIES_POSITION;
        let directory = |index: usize| -> Result<DataDirectory, ImageProblem> {
            let [position, size_bytes] =
                file_u32s(file, directories + index * DATA_DIRECTORY_SIZE_BYTES)?;
            Ok(DataDirectory {
                position: position as usize,
                size_bytes: size_bytes as usize,
            })
        };
        let exports = read_exports(&bytes, directory(EXPORT_DIRECTORY_INDEX)?)?;
        let imports = read_imports(&bytes, directory(IMPORT_DIRECTORY_INDEX)?)?;
        let runtime_functions =
            read_runtime_functions(&bytes, directory(EXCEPTION_DIRECTORY_INDEX)?)?;
        let pointers_by_slot = read_relocated_pointers(
            &bytes,
            preferred_base,
            directory(RELOCATION_DIRECTORY_INDEX)?,
        )?;
        let mut pointers_by_target = pointers_by_slot.clone();
        pointers_by_target.sort_unstable_by_key(|pointer| (pointer.target, pointer.slot));
        Ok(Self {
            path: path.to_path_buf(),
            source_sha256: Sha256::from_content(file),
            bytes,
            sections,
            exports,
            imports,
            runtime_functions,
            pointers_by_slot,
            pointers_by_target,
            tls_directory: {
                let directory = directory(THREAD_LOCAL_STORAGE_DIRECTORY_INDEX)?;
                (directory.size_bytes >= TLS_DIRECTORY_SIZE_BYTES)
                    .then(|| rva_of(directory.position))
                    .flatten()
            },
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ThreadLocalStorage {
    pub(crate) directory: Rva,
    pub(crate) template: Rva,
    pub(crate) index: Rva,
    pub(crate) size_bytes: u32,
    pub(crate) zero_fill_size_bytes: u32,
}

#[derive(Debug, Clone)]
struct Section {
    name: String,
    range: Range<usize>,
    file_backed_range: Range<usize>,
    is_executable: bool,
}

fn positions_of(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let Some((&first, _)) = needle.split_first() else {
        return Vec::new();
    };
    let mut positions = Vec::new();
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        let Some(offset) = haystack[start..=haystack.len() - needle.len()]
            .iter()
            .position(|byte| *byte == first)
        else {
            break;
        };
        let candidate = start + offset;
        if haystack[candidate..candidate + needle.len()] == *needle {
            positions.push(candidate);
        }
        start = candidate + 1;
    }
    positions
}

fn image_c_string(bytes: &[u8], position: usize) -> Result<String, ImageProblem> {
    let rest = bytes.get(position..).ok_or(ImageProblem::Truncated)?;
    let size_bytes = rest
        .iter()
        .position(|byte| *byte == 0)
        .ok_or(ImageProblem::Truncated)?;
    Ok(String::from_utf8_lossy(&rest[..size_bytes]).into_owned())
}

fn copy_into(
    image: &mut [u8],
    destination: usize,
    file: &[u8],
    source: Range<usize>,
) -> Result<(), ImageProblem> {
    let size_bytes = source.len();
    let source = file.get(source).ok_or(ImageProblem::Truncated)?;
    let target = image
        .get_mut(destination..destination + size_bytes)
        .ok_or(ImageProblem::Truncated)?;
    target.copy_from_slice(source);
    Ok(())
}

fn rva_of(position: usize) -> Option<Rva> {
    u32::try_from(position).ok().map(Rva)
}

fn read_array<const SIZE: usize>(bytes: &[u8], position: usize) -> Option<[u8; SIZE]> {
    bytes
        .get(position..position.checked_add(SIZE)?)?
        .try_into()
        .ok()
}

fn file_u16(file: &[u8], position: usize) -> Result<u16, ImageProblem> {
    read_array(file, position)
        .map(u16::from_le_bytes)
        .ok_or(ImageProblem::Truncated)
}

fn file_u32(file: &[u8], position: usize) -> Result<u32, ImageProblem> {
    read_array(file, position)
        .map(u32::from_le_bytes)
        .ok_or(ImageProblem::Truncated)
}

fn file_u64(file: &[u8], position: usize) -> Result<u64, ImageProblem> {
    read_array(file, position)
        .map(u64::from_le_bytes)
        .ok_or(ImageProblem::Truncated)
}

fn file_u32s<const COUNT: usize>(
    file: &[u8],
    position: usize,
) -> Result<[u32; COUNT], ImageProblem> {
    let mut values = [0; COUNT];
    for (index, value) in values.iter_mut().enumerate() {
        *value = file_u32(file, position + index * size_of::<u32>())?;
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_occurrence_of_a_needle_is_found_including_overlapping_ones() {
        assert_eq!(positions_of(b"aaab aab", b"aa"), vec![0, 1, 5]);
        assert_eq!(positions_of(b"abc", b"abcd"), Vec::<usize>::new());
        assert_eq!(positions_of(b"abc", b""), Vec::<usize>::new());
    }
}
