use soular_definitions::NativeOracleCase;
use soular_ids::Sha256;
use soular_test_support::TestResult;

use super::*;

fn request() -> NativeOracleRequest {
    NativeOracleRequest {
        mode: NativeOracleMode::FactoryIdentity,
        libraries: GameLibrary::SCHEMA
            .into_iter()
            .map(|library| {
                (
                    library.file_name().to_owned(),
                    Sha256::from_content(b"fixture"),
                )
            })
            .collect(),
        cases: vec![NativeOracleCase {
            name: "identity".to_owned(),
            library_name: "server.dll".to_owned(),
            message_id: 312,
            payload_type: "CCitadelUserMsg_PingWheel".to_owned(),
            wire: Vec::new(),
        }],
    }
}

#[test]
fn fixtures_require_explicit_modes_source_hashes_and_unique_bounded_names() -> TestResult {
    let original = request();
    validate_request(&original)?;
    let mut changed = original.clone();
    changed.libraries.remove("server.dll");
    assert!(matches!(
        validate_request(&changed),
        Err(SchemaBuilderError::NativeOracleRequest {
            problem: NativeOracleProblem::LibraryHashes,
        })
    ));
    let mut changed = original.clone();
    changed.cases.push(changed.cases[0].clone());
    assert!(matches!(
        validate_request(&changed),
        Err(SchemaBuilderError::NativeOracle {
            problem: NativeOracleProblem::CaseName,
            ..
        })
    ));
    let mut changed = original.clone();
    changed.cases[0].wire.push(0);
    assert!(matches!(
        validate_request(&changed),
        Err(SchemaBuilderError::NativeOracle {
            problem: NativeOracleProblem::IdentityHasWire,
            ..
        })
    ));
    let mut changed = original;
    changed.cases[0].library_name = "engine2.dll".to_owned();
    assert!(matches!(
        validate_request(&changed),
        Err(SchemaBuilderError::NativeOracle {
            problem: NativeOracleProblem::UnsupportedLibrary { .. },
            ..
        })
    ));
    Ok(())
}

#[test]
fn a_problem_of_the_whole_request_names_no_case() {
    let mut changed = request();
    changed.cases.clear();
    assert_eq!(
        validate_request(&changed).unwrap_err().to_string(),
        "native-oracle request: at least one fixture case is required"
    );
}

#[test]
fn canonical_wire_cases_have_an_exact_input_byte_limit() -> TestResult {
    let mut changed = request();
    changed.mode = NativeOracleMode::CanonicalWire;
    changed.cases[0].wire.resize(MAX_ORACLE_INPUT_SIZE_BYTES, 0);
    validate_request(&changed)?;
    changed.cases[0].wire.push(0);
    assert!(
        matches!(validate_request(&changed), Err(SchemaBuilderError::LimitExceeded { kind: SchemaBuilderLimitKind::OracleBytes, value, limit }) if value == MAX_ORACLE_INPUT_SIZE_BYTES + 1 && limit == MAX_ORACLE_INPUT_SIZE_BYTES)
    );
    Ok(())
}
