use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use soular_ids::{DepotManifestId, GameVersion, Sha256};

use crate::error::SchemaBuilderError;

pub(crate) const PILOT: &str = include_str!("../data/native-oracle-pilot.json");

/// The source set the native oracle is qualified on, from `data/native-oracle-pilot.json`.
/// It ignores the harness's lifecycle fields, which the harness reads and checks.
#[derive(Debug, Deserialize)]
pub struct NativeOraclePilot {
    pub qualification_game_version: GameVersion,
    #[serde(rename = "depot_manifest")]
    pub library_manifest_id: DepotManifestId,
    pub libraries: BTreeMap<String, Sha256>,
}

impl NativeOraclePilot {
    pub fn read() -> Result<Self, SchemaBuilderError> {
        read_pilot(PILOT)
    }
}

pub(crate) fn read_pilot<Pilot: DeserializeOwned>(text: &str) -> Result<Pilot, SchemaBuilderError> {
    serde_json::from_str(text)
        .map_err(|source| SchemaBuilderError::NativeOraclePilotUnreadable { source })
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;
    use crate::GameLibrary;

    #[test]
    fn the_pilot_names_every_schema_library() -> TestResult {
        let pilot = NativeOraclePilot::read()?;
        let names: Vec<_> = pilot.libraries.keys().map(String::as_str).collect();
        let mut expected: Vec<_> = GameLibrary::SCHEMA
            .iter()
            .map(|library| library.file_name())
            .collect();
        expected.sort_unstable();
        assert_eq!(names, expected);
        Ok(())
    }

    #[test]
    fn a_pilot_that_does_not_parse_keeps_the_parse_error() {
        let error = read_pilot::<NativeOraclePilot>("{}").unwrap_err();
        assert!(matches!(
            error,
            SchemaBuilderError::NativeOraclePilotUnreadable { .. }
        ));
        assert!(std::error::Error::source(&error).is_some());
    }
}
