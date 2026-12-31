use std::path::{Path, PathBuf};

use soular_codegen::{
    ProtoSetSource, TypeRenderProblem, TypeSetSource, render_proto_sets, render_type_sets,
};
use soular_definitions::{
    DataModule, EnumType, EnumValue, MessageCatalog, ProtoSetModule, ScalarType, TypeSet,
    WrapperType, normalize,
};
use soular_ids::{GameVersion, Sha256};
use soular_test_support::TestResult;

const FIRST_GAME_VERSION: GameVersion = GameVersion(99_901);
const SECOND_GAME_VERSION: GameVersion = GameVersion(99_902);

fn module(game_version: GameVersion, sha256_byte: u8) -> DataModule {
    DataModule {
        module_name: format!("v{game_version}"),
        sha256: Sha256::from_bytes([sha256_byte; 32]),
        game_versions: vec![game_version],
    }
}

fn proto_set_module(game_version: GameVersion, sha256_byte: u8) -> ProtoSetModule {
    ProtoSetModule {
        module: module(game_version, sha256_byte),
        message_catalog_sha256: Sha256::from_bytes([sha256_byte; 32]),
    }
}

fn fixture_directory(directory: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/codegen/fixture")
        .join(directory)
}

fn proto_set(directory: &str) -> TestResult<Vec<prost_types::FileDescriptorProto>> {
    Ok(normalize(&protox::compile(
        ["demo.proto", "messages.proto", "netmessages.proto"],
        [fixture_directory(directory)],
    )?))
}

fn catalog(directory: &str) -> TestResult<MessageCatalog> {
    let text = std::fs::read_to_string(fixture_directory(directory).join("catalog.json"))?;
    Ok(serde_json::from_str(&text)?)
}

fn type_set(team_value_names: &[&str]) -> TypeSet {
    let team_values: Vec<EnumValue> = (0..)
        .zip(team_value_names)
        .map(|(value, name)| EnumValue {
            name: (*name).to_owned(),
            value,
        })
        .collect();
    TypeSet {
        enums: vec![
            EnumType {
                name: "ELaneColor".to_owned(),
                integer_type: ScalarType::Uint32,
                values: vec![
                    EnumValue {
                        name: "k_ELaneColor_Invalid".to_owned(),
                        value: 0,
                    },
                    EnumValue {
                        name: "k_ELaneColor_Yellow".to_owned(),
                        value: 1,
                    },
                ],
            },
            EnumType {
                name: "Team_t".to_owned(),
                integer_type: ScalarType::Uint8,
                values: team_values,
            },
        ],
        wrappers: vec![WrapperType {
            name: "HeroID_t".to_owned(),
            value_type: ScalarType::Uint32,
        }],
    }
}

fn proto_sets() -> TestResult<[ProtoSetSource; 2]> {
    Ok([
        ProtoSetSource {
            module: proto_set_module(FIRST_GAME_VERSION, 1),
            catalog: catalog("set-1")?,
            files: proto_set("set-1")?,
        },
        ProtoSetSource {
            module: proto_set_module(SECOND_GAME_VERSION, 2),
            catalog: catalog("set-2")?,
            files: proto_set("set-2")?,
        },
    ])
}

#[test]
fn a_set_that_renumbers_an_engine_message_is_rejected() -> TestResult {
    let [first, mut second] = proto_sets()?;
    second
        .files
        .iter_mut()
        .flat_map(|file| &mut file.enum_type)
        .flat_map(|enumeration| &mut enumeration.value)
        .find(|value| value.name() == "svc_PacketEntities")
        .ok_or("fixture svc_PacketEntities")?
        .number = Some(56);
    let entry = second
        .catalog
        .entries
        .remove(&55)
        .ok_or("fixture catalog entry 55")?;
    second.catalog.entries.insert(56, entry);
    let result = render_proto_sets(&[first, second]);
    assert!(
        matches!(
            &result,
            Err(soular_codegen::CodegenError::ProtoRender(
                soular_codegen::ProtoRenderProblem::EngineMessageIdMismatch {
                    value_name: "svc_PacketEntities",
                    first_module_name,
                    second_module_name,
                }
            )) if first_module_name == "v99901" && second_module_name == "v99902"
        ),
        "{:?}",
        result.as_ref().err()
    );
    Ok(())
}

#[test]
fn a_set_without_an_engine_message_is_rejected() -> TestResult {
    let [first, mut second] = proto_sets()?;
    for file in &mut second.files {
        for enumeration in &mut file.enum_type {
            enumeration
                .value
                .retain(|value| value.name() != "svc_UpdateStringTable");
        }
    }
    second.catalog.entries.remove(&45);
    let result = render_proto_sets(&[first, second]);
    assert!(
        matches!(
            &result,
            Err(soular_codegen::CodegenError::ProtoRender(
                soular_codegen::ProtoRenderProblem::MissingEngineMessage {
                    value_name: "svc_UpdateStringTable",
                    module_name,
                }
            )) if module_name == "v99902"
        ),
        "{:?}",
        result.as_ref().err()
    );
    Ok(())
}

#[test]
fn unsupported_proto_syntax_is_rejected_before_proto2_projection() -> TestResult {
    for syntax in ["proto3", "editions"] {
        let mut files = proto_set("set-1")?;
        files[0].syntax = Some(syntax.to_owned());
        let result = render_proto_sets(&[ProtoSetSource {
            module: proto_set_module(FIRST_GAME_VERSION, 1),
            catalog: catalog("set-1")?,
            files,
        }]);
        assert!(
            matches!(result, Err(soular_codegen::CodegenError::ProtoRender(soular_codegen::ProtoRenderProblem::UnsupportedProtoSyntax { syntax: found, .. })) if found == syntax)
        );
    }
    let mut files = proto_set("set-1")?;
    files[0].syntax = None;
    render_proto_sets(&[ProtoSetSource {
        module: proto_set_module(FIRST_GAME_VERSION, 1),
        catalog: catalog("set-1")?,
        files,
    }])?;
    Ok(())
}

#[test]
fn invalid_field_declarations_fail_before_observer_generation() -> TestResult {
    for problem in 0..8 {
        let mut files = proto_set("set-1")?;
        let message = files
            .iter_mut()
            .flat_map(|file| &mut file.message_type)
            .find(|message| !message.field.is_empty())
            .ok_or("fixture message field")?;
        match problem {
            0 => message.field[0].number = Some(0),
            1 => message.field[0].number = Some(1 << 29),
            2 => message.field[0].name = None,
            3 => message.field[0].label = Some(99),
            4 => message.field[0].oneof_index = Some(-1),
            5 => message.field[0].r#type = Some(99),
            6 => message.field.push(message.field[0].clone()),
            7 => {
                message.oneof_decl.push(prost_types::OneofDescriptorProto {
                    name: Some("selection".to_owned()),
                    ..prost_types::OneofDescriptorProto::default()
                });
                message.field[0].oneof_index = Some(0);
                message.field[0].label = Some(3);
            }
            _ => unreachable!(),
        }
        let result = render_proto_sets(&[ProtoSetSource {
            module: proto_set_module(FIRST_GAME_VERSION, 1),
            catalog: catalog("set-1")?,
            files,
        }]);
        assert!(
            matches!(
                result,
                Err(soular_codegen::CodegenError::ProtoRender(
                    soular_codegen::ProtoRenderProblem::InvalidMessageField { .. }
                ))
            ),
            "field problem {problem} was accepted"
        );
    }
    Ok(())
}

#[test]
fn the_type_sets_generate_the_code_they_did() -> TestResult {
    let sets = [
        TypeSetSource {
            module: module(FIRST_GAME_VERSION, 1),
            type_set: type_set(&["TEAM_UNASSIGNED", "TEAM_SPECTATOR"]),
        },
        TypeSetSource {
            module: module(SECOND_GAME_VERSION, 2),
            type_set: type_set(&["TEAM_UNASSIGNED", "TEAM_SPECTATOR", "TEAM_AMBER"]),
        },
    ];
    let rendered = render_type_sets("crate::generated", &sets)?;
    insta::assert_snapshot!("type_sets", rendered.sets_source);
    insta::assert_snapshot!("shared_types", rendered.shared_source);
    Ok(())
}

#[test]
fn two_types_with_one_rust_name_are_refused() -> TestResult {
    let mut type_set = type_set(&["TEAM_UNASSIGNED"]);
    for name in ["Outer__EState", "Outer::EState"] {
        type_set.enums.push(EnumType {
            name: name.to_owned(),
            integer_type: ScalarType::Uint32,
            values: Vec::new(),
        });
    }
    let result = render_type_sets(
        "crate::generated",
        &[TypeSetSource {
            module: module(FIRST_GAME_VERSION, 1),
            type_set,
        }],
    );
    let Err(soular_codegen::CodegenError::TypeRender(TypeRenderProblem::DuplicateRustName {
        rust_name,
        first_type_name,
        second_type_name,
    })) = result
    else {
        return Err(
            format!("two types named Outer__EState in Rust were accepted: {result:?}").into(),
        );
    };
    assert_eq!(rust_name, "Outer__EState");
    assert_eq!(
        [first_type_name.as_str(), second_type_name.as_str()],
        ["Outer__EState", "Outer::EState"]
    );
    Ok(())
}

#[test]
fn no_proto_sets_are_refused() {
    let result = render_proto_sets(&[]);
    assert!(
        matches!(result, Err(soular_codegen::CodegenError::NoGameVersions)),
        "no proto sets gave {result:?}"
    );
}

#[test]
fn no_type_sets_are_refused() {
    let result = render_type_sets("crate::generated", &[]);
    assert!(
        matches!(result, Err(soular_codegen::CodegenError::NoGameVersions)),
        "no type sets gave {result:?}"
    );
}
