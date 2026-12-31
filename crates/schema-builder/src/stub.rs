use std::collections::BTreeSet;
use std::path::Path;

use crate::error::SchemaBuilderError;
use crate::image::{Import, LibraryImage};
use crate::library::{GameLibrary, STEAM_LIBRARY_NAMES, STEAM_NAME_PART};

pub fn missing_stub_exports(
    game_root: &Path,
    stub_exports: &str,
) -> Result<Vec<Import>, SchemaBuilderError> {
    let exports = parse_stub_exports(stub_exports)?;
    let mut missing = Vec::new();
    for library in GameLibrary::SCHEMA {
        let image = LibraryImage::open(&game_root.join(library.relative_path()))?;
        missing.extend(missing_imports(image.imports(), &exports));
    }
    Ok(missing)
}

fn missing_imports(imports: &[Import], exports: &BTreeSet<(String, &str)>) -> Vec<Import> {
    imports
        .iter()
        .filter(|import| {
            let library_name = import.library_name.to_ascii_lowercase();
            let is_stubbed = STEAM_LIBRARY_NAMES.contains(&library_name.as_str());
            (is_stubbed || library_name.contains(STEAM_NAME_PART))
                && !(is_stubbed && exports.contains(&(library_name, import.name.as_str())))
        })
        .cloned()
        .collect()
}

fn parse_stub_exports(stub_exports: &str) -> Result<BTreeSet<(String, &str)>, SchemaBuilderError> {
    stub_exports
        .lines()
        .enumerate()
        .map(|(index, line)| {
            let words: Vec<&str> = line.split_whitespace().collect();
            match words.as_slice() {
                [library_name, function_name] => {
                    Ok((library_name.to_ascii_lowercase(), *function_name))
                }
                _ => Err(SchemaBuilderError::InvalidStubExport {
                    line_number: index + 1,
                    line: line.to_owned(),
                }),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;
    use crate::image::Rva;

    #[test]
    fn a_stub_export_line_without_two_words_is_refused() {
        assert!(parse_stub_exports("steam_api64.dll SteamAPI_Init\n").is_ok());
        assert!(matches!(
            parse_stub_exports("steam_api64.dll SteamAPI_Init\nsteam_api64.dll\n"),
            Err(SchemaBuilderError::InvalidStubExport { line_number: 2, .. })
        ));
        assert!(parse_stub_exports("a b c\n").is_err());
    }

    #[test]
    fn an_import_from_a_steam_library_the_stub_does_not_replace_is_reported() -> TestResult {
        let exports = parse_stub_exports("steam_api64.dll SteamAPI_Init\n")?;
        let imports = [
            ("STEAM_API64.dll", "SteamAPI_Init"),
            ("steamclient64.dll", "CreateInterface"),
            ("kernel32.dll", "LoadLibraryW"),
        ]
        .map(|(library_name, name)| Import {
            library_name: library_name.to_owned(),
            name: name.to_owned(),
            slot: Rva(0x1000),
        });
        assert_eq!(missing_imports(&imports, &exports), [imports[1].clone()]);
        Ok(())
    }
}
