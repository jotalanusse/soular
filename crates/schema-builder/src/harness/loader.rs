#![expect(
    unsafe_code,
    reason = "loading libraries and querying the process goes through the Windows API"
)]

use std::ffi::{CStr, OsStr, c_void};
use std::num::NonZeroUsize;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::error::SchemaBuilderError;
use crate::image::Rva;
use crate::library::{GameLibrary, STEAM_CLIENT_LIBRARY_NAMES, STEAM_LIBRARY_NAMES};
use crate::module_list::{module_count, module_file_name, module_name_units};

const STUB_MARKER_EXPORT: &CStr = c"soular_stub_marker";
const MAX_MODULES: usize = 1024;
#[expect(
    clippy::cast_possible_truncation,
    reason = "the assertion before the cast holds"
)]
const MODULE_LIST_BYTES: u32 = {
    let bytes = size_of::<*mut c_void>() * MAX_MODULES;
    assert!(bytes <= u32::MAX as usize);
    bytes as u32
};
const MAX_PATH_UNITS: u32 = 1024;
const MEMORY_COMMITTED: u32 = 0x1000;
const PAGE_NO_ACCESS: u32 = 0x01;
const PAGE_GUARD: u32 = 0x100;
const MEMORY_RESERVE_AND_COMMIT: u32 = 0x3000;
const PAGE_READ_WRITE: u32 = 0x04;
const INERT_OBJECT_FIRST_ADDRESS: usize = 0x100_0000_0000;
const INERT_OBJECT_ALIGNMENT_BYTES: usize = 0x1_0000_0000;
const INERT_OBJECT_SIZE_BYTES: usize = 0x1_0000;
const MAX_INERT_OBJECT_ATTEMPTS: usize = 4096;

#[derive(Debug, Clone)]
pub(super) struct LoadedLibrary {
    pub(super) path: PathBuf,
    pub(super) base: NonZeroUsize,
}

impl LoadedLibrary {
    pub(super) fn load(path: &Path) -> Result<Self, SchemaBuilderError> {
        let wide = wide_path(path.as_os_str());
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0) };
        let base = NonZeroUsize::new(module as usize).ok_or_else(|| {
            SchemaBuilderError::LibraryUnloadable {
                path: path.to_path_buf(),
                code: unsafe { GetLastError() },
            }
        })?;
        Ok(Self {
            path: path.to_path_buf(),
            base,
        })
    }

    pub(super) fn at(&self, position: Rva) -> NonZeroUsize {
        self.base.saturating_add(position.0 as usize)
    }

    pub(super) fn export(&self, name: &CStr) -> Option<NonZeroUsize> {
        let address =
            unsafe { GetProcAddress(self.base.get() as *mut c_void, name.as_ptr().cast()) };
        NonZeroUsize::new(address as usize)
    }

    pub(super) fn required_export(
        &self,
        library: GameLibrary,
        name: &'static CStr,
    ) -> Result<NonZeroUsize, SchemaBuilderError> {
        self.export(name)
            .ok_or_else(|| SchemaBuilderError::MissingExport {
                library,
                name: name.to_str().unwrap_or_default(),
            })
    }
}

#[repr(C)]
struct MemoryBasicInformation {
    base_address: *mut c_void,
    allocation_base: *mut c_void,
    allocation_protect: u32,
    partition_id: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(file_name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn SetDllDirectoryW(path: *const u16) -> i32;
    fn GetLastError() -> u32;
    fn GetCurrentProcess() -> *mut c_void;
    fn K32EnumProcessModules(
        process: *mut c_void,
        modules: *mut *mut c_void,
        size_bytes: u32,
        needed_bytes: *mut u32,
    ) -> i32;
    fn GetModuleFileNameW(module: *mut c_void, file_name: *mut u16, size: u32) -> u32;
    fn VirtualAlloc(address: usize, size_bytes: usize, kind: u32, protection: u32) -> usize;
    fn VirtualQuery(
        address: *const c_void,
        information: *mut MemoryBasicInformation,
        size_bytes: usize,
    ) -> usize;
}

pub(super) fn set_library_directory(directory: &Path) -> Result<(), SchemaBuilderError> {
    let wide = wide_path(directory.as_os_str());
    if unsafe { SetDllDirectoryW(wide.as_ptr()) } == 0 {
        return Err(SchemaBuilderError::LibraryUnloadable {
            path: directory.to_path_buf(),
            code: unsafe { GetLastError() },
        });
    }
    Ok(())
}

pub(super) fn check_steam_libraries(stub_directory: &Path) -> Result<(), SchemaBuilderError> {
    let stub_prefix = format!(
        "{}\\",
        stub_directory.to_string_lossy().trim_end_matches('\\')
    )
    .to_ascii_lowercase();
    let mut stub_count = 0;
    for (module, path) in process_modules()? {
        let file_name = module_file_name(&path)?;
        if STEAM_CLIENT_LIBRARY_NAMES.contains(&file_name.as_str()) {
            return Err(SchemaBuilderError::SteamLibraryNotStub { path });
        }
        if !STEAM_LIBRARY_NAMES.contains(&file_name.as_str()) {
            continue;
        }
        let in_stub_directory = path
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with(&stub_prefix);
        let has_marker =
            !unsafe { GetProcAddress(module, STUB_MARKER_EXPORT.as_ptr().cast()) }.is_null();
        if !in_stub_directory || !has_marker {
            return Err(SchemaBuilderError::SteamLibraryNotStub { path });
        }
        stub_count += 1;
    }
    if stub_count != STEAM_LIBRARY_NAMES.len() {
        return Err(SchemaBuilderError::MissingStubs {
            directory: stub_directory.to_path_buf(),
        });
    }
    Ok(())
}

pub(super) fn allocate_inert_object(vtable: usize) -> Result<usize, SchemaBuilderError> {
    for attempt in 0..MAX_INERT_OBJECT_ATTEMPTS {
        let address = INERT_OBJECT_FIRST_ADDRESS + attempt * INERT_OBJECT_ALIGNMENT_BYTES;
        let object = unsafe {
            VirtualAlloc(
                address,
                INERT_OBJECT_SIZE_BYTES,
                MEMORY_RESERVE_AND_COMMIT,
                PAGE_READ_WRITE,
            )
        };
        if object == address {
            unsafe { (object as *mut usize).write(vtable) };
            return Ok(object);
        }
    }
    Err(SchemaBuilderError::InertObjectUnallocatable)
}

pub(super) fn is_readable(address: usize, size_bytes: usize) -> bool {
    let Some(end) = address.checked_add(size_bytes) else {
        return false;
    };
    let mut position = address;
    while position < end {
        let mut information = MemoryBasicInformation {
            base_address: std::ptr::null_mut(),
            allocation_base: std::ptr::null_mut(),
            allocation_protect: 0,
            partition_id: 0,
            region_size: 0,
            state: 0,
            protect: 0,
            kind: 0,
        };
        let written = unsafe {
            VirtualQuery(
                position as *const c_void,
                &raw mut information,
                size_of::<MemoryBasicInformation>(),
            )
        };
        if written == 0
            || information.state != MEMORY_COMMITTED
            || information.protect & (PAGE_NO_ACCESS | PAGE_GUARD) != 0
            || information.protect == 0
        {
            return false;
        }
        position = (information.base_address as usize).saturating_add(information.region_size);
    }
    true
}

fn process_modules() -> Result<Vec<(*mut c_void, PathBuf)>, SchemaBuilderError> {
    let mut modules = vec![std::ptr::null_mut(); MAX_MODULES];
    let mut needed_bytes = 0;
    let listed = unsafe {
        K32EnumProcessModules(
            GetCurrentProcess(),
            modules.as_mut_ptr(),
            MODULE_LIST_BYTES,
            &raw mut needed_bytes,
        )
    };
    if listed == 0 {
        return Err(SchemaBuilderError::ModuleListUnreadable {
            code: unsafe { GetLastError() },
        });
    }
    modules
        .into_iter()
        .take(module_count(
            needed_bytes as usize,
            MODULE_LIST_BYTES as usize,
        )?)
        .map(|module| {
            let mut name = vec![0_u16; MAX_PATH_UNITS as usize];
            let unit_count =
                unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), MAX_PATH_UNITS) };
            let units = module_name_units(&name, unit_count as usize)?;
            Ok((module, PathBuf::from(std::ffi::OsString::from_wide(units))))
        })
        .collect()
}

fn wide_path(path: &OsStr) -> Vec<u16> {
    path.encode_wide().chain(std::iter::once(0)).collect()
}
