use soular_definitions::{
    NativeLeafObservation, NativeOracleCase, NativeOracleMode, NativeOracleRequest,
    NativeOracleResult,
};
use soular_ids::GameVersion;
use soular_schema_builder::{GameLibrary, NativeOraclePilot};
use soular_test_support::{
    QualificationComponent, TemporaryDirectory, TestResult, write_qualification_report,
};

use crate::library_store::{LibraryStore, MissingGame};
use crate::paths::{workspace_root, workspace_stores};
use crate::schema_builder::SchemaBuilder;

use crate::error::{SchemaImportError, XtaskError};

#[test]
#[ignore = "requires verified source libraries and the isolated Wine harness; a full run selects this"]
fn the_coherent_native_oracle_checks_factory_identity_and_canonical_wire() -> TestResult {
    let pilot = NativeOraclePilot::read()?;
    let scratch = TemporaryDirectory::new("native-protobuf-oracle")?;
    let root = workspace_root();
    let store = LibraryStore::new(workspace_stores().root());
    if is_skipped(&store, pilot.qualification_game_version)? {
        return Ok(());
    }
    let linked = scratch.path().join("libraries");
    let depot = store.link_version(pilot.qualification_game_version, &linked)?;
    assert_eq!(depot.library_manifest_id, pilot.library_manifest_id);
    let builder = SchemaBuilder::prepare(&root, soular_jobs::Pool::shared()?.limits())?;
    let mut request = NativeOracleRequest {
        mode: NativeOracleMode::FactoryIdentity,
        libraries: pilot.libraries,
        cases: vec![
            case("ping-wheel", 312, "CCitadelUserMsg_PingWheel", &[]),
            case("hero-killed", 319, "CCitadelUserMsg_HeroKilled", &[]),
        ],
    };
    let identity =
        builder.run_native_oracle(&linked, &scratch.path().join("identity"), &request)?;
    assert_eq!(identity.libraries, request.libraries);
    assert_eq!(identity.cases.len(), request.cases.len());
    for (actual, expected) in identity.cases.iter().zip(&request.cases) {
        assert_eq!(actual.message_id, expected.message_id);
        assert_eq!(actual.payload_type, expected.payload_type);
        assert_eq!(actual.result, NativeOracleResult::FactoryIdentity);
    }
    request.cases[0].payload_type = request.cases[1].payload_type.clone();
    let wrong = builder.run_native_oracle(&linked, &scratch.path().join("wrong"), &request);
    assert!(matches!(
        wrong,
        Err(XtaskError::SchemaImport(
            SchemaImportError::SchemaBuildFailed { .. }
        ))
    ));
    let wrong_log = std::fs::read_to_string(scratch.path().join("wrong/build.log"))?;
    assert!(
        wrong_log.contains("found 0 qualified payload candidates"),
        "{wrong_log}"
    );

    request.mode = NativeOracleMode::CanonicalWire;
    request.cases = vec![
        case(
            "ping-values",
            312,
            "CCitadelUserMsg_PingWheel",
            &[0x20, 0, 0x18, 2, 0x10, 0x96, 0x81, 0],
        ),
        case(
            "hero-presence",
            319,
            "CCitadelUserMsg_HeroKilled",
            &[0x50, 0, 0x18, 23, 0x08, 19],
        ),
        case(
            "ping-truncated",
            312,
            "CCitadelUserMsg_PingWheel",
            &[0x10, 0x80],
        ),
    ];
    let values = builder.run_native_oracle(&linked, &scratch.path().join("wire"), &request)?;
    let actual: Vec<_> = values
        .cases
        .iter()
        .map(|case| case.result.clone())
        .collect();
    assert_eq!(
        actual,
        [
            NativeOracleResult::ParsedCanonicalWire {
                wire: vec![0x10, 0x96, 1, 0x18, 1, 0x20, 0]
            },
            NativeOracleResult::ParsedCanonicalWire {
                wire: vec![0x08, 19, 0x18, 23, 0x50, 0]
            },
            NativeOracleResult::ParseRejected,
        ]
    );
    assert_leaf_words(&values.leaf_codecs);
    write_qualification_report(
        QualificationComponent::NativeOracles,
        &serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "game_version": pilot.qualification_game_version,
            "depot_manifest": pilot.library_manifest_id,
            "libraries": values.libraries,
            "source_family_sha256": values.source_family_sha256,
            "factory_identity_cases": identity.cases,
            "canonical_wire_cases": values.cases,
            "wrong_association": "rejected_before_loading",
            "reflection_values": "not_run",
        "entity_leaf_codecs": values.leaf_codecs,
        }))?,
    )?;
    Ok(())
}

fn is_skipped(store: &LibraryStore, game_version: GameVersion) -> TestResult<bool> {
    let missing = MissingGame::from_environment();
    Ok(store
        .stored_copies([game_version], GameLibrary::Engine, missing)?
        .is_none())
}

fn assert_leaf_words(leaves: &[NativeLeafObservation]) {
    let leaf_words: Vec<_> = leaves
        .iter()
        .map(|observation| {
            (
                observation.case_name.as_str(),
                observation.value_words.as_slice(),
                observation.consumed_bits,
            )
        })
        .collect();
    assert_eq!(
        leaf_words,
        [
            ("quantized-interior", &[0x3b80_8081][..], 16),
            ("quantized-retry", &[0x38d9_0f79][..], 20),
            ("quantized-endpoint", &[0.0005_f32.to_bits()][..], 1),
            ("normal-vector", &[0x3f20_1402, 0, 0x3f47_c700][..], 15),
            ("precise-angle-zero-width", &[0x39b0_0000, 0, 0][..], 23),
            (
                "precise-angle-fixed",
                &[0, 0x42b4_0000, 0x4334_0000][..],
                33
            ),
            ("pitch-yaw-raw", &[0x8000_0000, 0x7fc1_2345, 0][..], 64),
        ]
    );
}

fn case(name: &str, message_id: u32, payload: &str, wire: &[u8]) -> NativeOracleCase {
    NativeOracleCase {
        name: name.to_owned(),
        library_name: "server.dll".to_owned(),
        message_id,
        payload_type: payload.to_owned(),
        wire: wire.to_vec(),
    }
}
