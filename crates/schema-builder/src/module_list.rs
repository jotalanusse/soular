use std::path::Path;

use crate::address::POINTER_SIZE_BYTES;
use crate::error::{SchemaBuilderError, SchemaBuilderLimitKind};

pub(crate) fn module_count(
    needed_bytes: usize,
    capacity_bytes: usize,
) -> Result<usize, SchemaBuilderError> {
    if needed_bytes > capacity_bytes {
        return Err(SchemaBuilderError::LimitExceeded {
            kind: SchemaBuilderLimitKind::ProcessModules,
            value: needed_bytes / POINTER_SIZE_BYTES,
            limit: capacity_bytes / POINTER_SIZE_BYTES,
        });
    }
    Ok(needed_bytes / POINTER_SIZE_BYTES)
}

pub(crate) fn module_name_units(
    name: &[u16],
    unit_count: usize,
) -> Result<&[u16], SchemaBuilderError> {
    match name.get(..unit_count) {
        Some(units) if unit_count > 0 && unit_count < name.len() => Ok(units),
        _ => Err(SchemaBuilderError::ModuleNameUnreadable {
            name: String::from_utf16_lossy(name.get(..unit_count).unwrap_or(name)),
        }),
    }
}

pub(crate) fn module_file_name(path: &Path) -> Result<String, SchemaBuilderError> {
    path.file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .ok_or_else(|| SchemaBuilderError::ModuleNameUnreadable {
            name: path.to_string_lossy().into_owned(),
        })
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn a_library_list_larger_than_its_buffer_is_refused() -> TestResult {
        assert_eq!(module_count(8_192, 8_192)?, 1_024);
        assert!(matches!(
            module_count(16_400, 8_192),
            Err(SchemaBuilderError::LimitExceeded {
                kind: SchemaBuilderLimitKind::ProcessModules,
                value: 2_050,
                limit: 1_024,
            })
        ));
        Ok(())
    }

    #[test]
    fn a_library_name_that_is_empty_or_cut_is_refused() -> TestResult {
        let name = [u16::from(b'a'); 8];
        assert_eq!(module_name_units(&name, 3)?, &name[..3]);
        for unit_count in [0, name.len()] {
            assert!(
                matches!(
                    module_name_units(&name, unit_count),
                    Err(SchemaBuilderError::ModuleNameUnreadable { .. })
                ),
                "{unit_count}"
            );
        }
        assert!(matches!(
            module_file_name(Path::new("")),
            Err(SchemaBuilderError::ModuleNameUnreadable { .. })
        ));
        Ok(())
    }
}
