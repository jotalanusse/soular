#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use soular_definitions::{NativeOracleMode, NativeOracleRequest};

use crate::error::{NativeOracleProblem, SchemaBuilderError, SchemaBuilderLimitKind};
use crate::library::GameLibrary;

pub(crate) const MAX_ORACLE_CASES: usize = 256;
pub(crate) const MAX_ORACLE_INPUT_SIZE_BYTES: usize = 65_536;
#[cfg(windows)]
pub(crate) const MAX_ORACLE_OUTPUT_SIZE_BYTES: usize = 1_048_576;
const MAX_CASE_NAME_SIZE_BYTES: usize = 128;
const MAX_PAYLOAD_NAME_SIZE_BYTES: usize = 512;

pub(crate) fn validate_request(request: &NativeOracleRequest) -> Result<(), SchemaBuilderError> {
    if request.libraries.len() != GameLibrary::SCHEMA.len()
        || GameLibrary::SCHEMA
            .iter()
            .any(|library| !request.libraries.contains_key(library.file_name()))
    {
        return Err(request_problem(NativeOracleProblem::LibraryHashes));
    }
    if request.cases.is_empty() {
        return Err(request_problem(NativeOracleProblem::EmptyCases));
    }
    check_limit(
        SchemaBuilderLimitKind::OracleCases,
        request.cases.len(),
        MAX_ORACLE_CASES,
    )?;
    let mut names = BTreeSet::new();
    for case in &request.cases {
        if case.name.is_empty()
            || case.name.len() > MAX_CASE_NAME_SIZE_BYTES
            || !names.insert(&case.name)
        {
            return Err(problem(&case.name, NativeOracleProblem::CaseName));
        }
        if !matches!(
            case.library_name.as_str(),
            "server.dll" | "networksystem.dll"
        ) {
            return Err(problem(
                &case.name,
                NativeOracleProblem::UnsupportedLibrary {
                    library_name: case.library_name.clone(),
                },
            ));
        }
        if case.payload_type.is_empty() || case.payload_type.len() > MAX_PAYLOAD_NAME_SIZE_BYTES {
            return Err(problem(&case.name, NativeOracleProblem::PayloadName));
        }
        check_limit(
            SchemaBuilderLimitKind::OracleBytes,
            case.wire.len(),
            MAX_ORACLE_INPUT_SIZE_BYTES,
        )?;
        if request.mode == NativeOracleMode::FactoryIdentity && !case.wire.is_empty() {
            return Err(problem(&case.name, NativeOracleProblem::IdentityHasWire));
        }
    }
    Ok(())
}

pub(crate) fn check_limit(
    kind: SchemaBuilderLimitKind,
    value: usize,
    limit: usize,
) -> Result<(), SchemaBuilderError> {
    if value > limit {
        return Err(SchemaBuilderError::LimitExceeded { kind, value, limit });
    }
    Ok(())
}

pub(crate) fn problem(case_name: &str, problem: NativeOracleProblem) -> SchemaBuilderError {
    SchemaBuilderError::NativeOracle {
        case_name: case_name.to_owned(),
        problem,
    }
}

pub(crate) fn request_problem(problem: NativeOracleProblem) -> SchemaBuilderError {
    SchemaBuilderError::NativeOracleRequest { problem }
}
