use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use prost::Message;
use serde_json::Value;
use soular_corpus::ManifestEntry;
use soular_corpus::{DEMOS_DIRECTORY_VARIABLE, workspace_root};
use soular_demo::Demo;
use soular_demo::entities::EntityOptions;
use soular_demo::frames::CommandKind;
use soular_demo::ids::{GameTick, GameVersion, MatchId, Tick};
use soular_demo::messages::MessageSource;
use soular_demo::protos::{CDemoFileHeader, ProtoSet};
use soular_test_support::valve_names::PLAYER_PAWN_CLASS_NAME;
use soular_test_support::{DemoWriter, TemporaryDirectory};

use crate::support::{
    TemporaryCorpus, TestResult, changed_demo, empty_demo, error_code, inspect_json, json_array,
    ndjson_items, output_validator, regression_demo, run_inspect, stdout_json, stdout_lines,
};

#[test]
fn the_entity_schema_view_without_a_class_is_a_usage_error() -> TestResult {
    let output = run_inspect(&[
        "entities",
        "missing.dem",
        "--view",
        "schema",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(error_code(&output)?, "INVALID_USAGE");
    Ok(())
}

#[test]
fn the_entity_values_view_without_an_entity_index_is_a_usage_error() -> TestResult {
    let output = run_inspect(&[
        "entities",
        "missing.dem",
        "--view",
        "values",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(error_code(&output)?, "INVALID_USAGE");
    Ok(())
}

#[test]
fn an_entity_index_of_16384_or_more_is_a_usage_error() -> TestResult {
    let output = run_inspect(&[
        "entities",
        "missing.dem",
        "--entity-index",
        "16384",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(error_code(&output)?, "INVALID_USAGE");
    Ok(())
}

#[test]
fn an_unknown_entity_class_is_an_error_naming_it() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let output = run_inspect(&[
        "entities",
        &demo,
        "--view",
        "schema",
        "--class",
        "CNoSuchClass",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(1));
    let error = &stdout_json(&output)?["error"];
    assert_eq!(error["code"], "UNKNOWN_CLASS");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains("CNoSuchClass")),
        "the message names the class: {error}"
    );
    Ok(())
}

#[test]
fn entity_values_at_a_tick_show_a_pawn_position() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let pawns = inspect_json(
        "entities",
        &demo,
        &[
            "--view",
            "state",
            "--class",
            PLAYER_PAWN_CLASS_NAME,
            "--tick",
            "20000",
        ],
    )?;
    assert_eq!(pawns["data"]["total_matching"], 12);
    let entity_index = pawns["data"]["items"][0]["entity_index"]
        .as_u64()
        .ok_or("no entity index")?
        .to_string();
    let values = inspect_json(
        "entities",
        &demo,
        &[
            "--view",
            "values",
            "--entity-index",
            &entity_index,
            "--tick",
            "20000",
            "--field",
            "m_vecOrigin.m_cell",
        ],
    )?;
    assert_eq!(values["data"]["view"], "values");
    assert_eq!(values["data"]["returned"], 3);
    let fields = json_array(&values["data"]["items"])?;
    for (field, axis) in fields.iter().zip(["X", "Y", "Z"]) {
        assert_eq!(
            field["field_name"],
            format!("CBodyComponent.m_skeletonInstance.m_vecOrigin.m_cell{axis}")
        );
        assert!(field["value"].is_u64(), "cell {axis} is unsigned");
    }
    Ok(())
}

#[test]
fn entity_changes_are_paged_like_every_other_list() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let changes = |extra_arguments: &[&str]| {
        let mut arguments = vec!["--view", "changes", "--tick", "300"];
        arguments.extend_from_slice(extra_arguments);
        inspect_json("entities", &demo, &arguments)
    };
    let first_page = changes(&["--limit", "5"])?;
    let page = changes(&["--limit", "3", "--offset", "2"])?;
    assert_eq!(page["data"]["returned"], 3);
    assert_eq!(page["data"]["offset"], 2);
    assert_eq!(
        page["data"]["total_matching"],
        first_page["data"]["total_matching"]
    );
    assert!(
        first_page["data"]["total_matching"]
            .as_u64()
            .ok_or("no total")?
            > 5
    );
    assert_eq!(page["data"]["items"][0], first_page["data"]["items"][2]);
    Ok(())
}

#[test]
fn the_table_rows_view_without_a_table_is_a_usage_error() -> TestResult {
    let output = run_inspect(&[
        "string-tables",
        "missing.dem",
        "--view",
        "rows",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(error_code(&output)?, "INVALID_USAGE");
    Ok(())
}

#[test]
fn the_table_rows_view_pages_the_rows_of_one_table() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let rows = inspect_json(
        "string-tables",
        &demo,
        &[
            "--view",
            "rows",
            "--table",
            "EntityNames",
            "--limit",
            "3",
            "--offset",
            "1",
        ],
    )?;
    assert_eq!(rows["data"]["view"], "rows");
    assert_eq!(rows["data"]["table_name"], "EntityNames");
    assert_eq!(rows["data"]["returned"], 3);
    assert_eq!(rows["data"]["items"][0]["row_index"], 1);
    assert_eq!(rows["data"]["items"][0]["key"], "citadel_gamerules");
    Ok(())
}

#[test]
fn the_players_view_stops_at_the_tick_and_sees_every_player_by_the_end() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let early = inspect_json(
        "string-tables",
        &demo,
        &["--view", "players", "--tick", "1"],
    )?;
    let late = inspect_json("string-tables", &demo, &["--view", "players"])?;
    assert_eq!(early["data"]["last_tick"], 1);
    let early_player_count = json_array(&early["data"]["items"])?.len();
    let late_player_count = json_array(&late["data"]["items"])?.len();
    assert_eq!(late["data"]["total_matching"], late_player_count);
    assert!(early_player_count <= late_player_count);
    let players = json_array(&late["data"]["items"])?;
    let human_player_count = players
        .iter()
        .filter(|player| player["is_bot"] == false && player["is_source_tv"] == false)
        .count();
    let source_tv_count = players
        .iter()
        .filter(|player| player["is_source_tv"] == true)
        .count();
    assert_eq!(human_player_count, 12);
    assert_eq!(source_tv_count, 1);
    assert_eq!(late_player_count, human_player_count + source_tv_count);
    Ok(())
}

#[test]
fn the_modifiers_view_pages_every_modifier_change() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let modifiers = inspect_json(
        "string-tables",
        &demo,
        &["--view", "modifiers", "--limit", "5"],
    )?;
    assert_eq!(modifiers["data"]["returned"], 5);
    let page = inspect_json(
        "string-tables",
        &demo,
        &["--view", "modifiers", "--limit", "3", "--offset", "2"],
    )?;
    assert_eq!(
        page["data"]["total_matching"],
        modifiers["data"]["total_matching"]
    );
    assert_eq!(
        json_array(&page["data"]["items"])?.as_slice(),
        &json_array(&modifiers["data"]["items"])?[2..5]
    );
    Ok(())
}

#[test]
fn an_unknown_table_is_an_unknown_table_error() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let output = run_inspect(&[
        "string-tables",
        &demo,
        "--view",
        "rows",
        "--table",
        "no_such_table",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(error_code(&output)?, "UNKNOWN_TABLE");
    Ok(())
}

#[test]
fn an_unknown_table_in_the_changes_view_is_an_unknown_table_error() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let output = run_inspect(&[
        "string-tables",
        &demo,
        "--view",
        "changes",
        "--table",
        "no_such_table",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(error_code(&output)?, "UNKNOWN_TABLE");
    Ok(())
}

#[test]
fn an_unknown_class_is_an_error_in_every_view_that_takes_one() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    for view_arguments in [
        &["--view", "classes"][..],
        &["--view", "schema"],
        &["--view", "state"],
        &["--view", "values", "--entity-index", "1"],
        &["--view", "changes"],
    ] {
        let view = view_arguments[1];
        let arguments = [
            &[
                "entities",
                &demo,
                "--class",
                "CNoSuchClass",
                "--format",
                "json",
            ],
            view_arguments,
        ]
        .concat();
        let output = run_inspect(&arguments)?;
        assert_eq!(output.status.code(), Some(1), "--view {view}");
        assert_eq!(error_code(&output)?, "UNKNOWN_CLASS", "--view {view}");
    }
    Ok(())
}

#[test]
fn the_entity_changes_view_starts_with_the_first_entity_message() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let last_tick = GameTick(300);
    let mut reader = Demo::open(&*demo)?.into_entity_reader(EntityOptions::default());
    let (mut change_count, mut first_change_tick) = (0, None);
    while let Some(header) = reader.next_header_up_to(Tick::Game(last_tick))? {
        let message_change_count = reader.entity_changes().len();
        if message_change_count > 0 {
            first_change_tick.get_or_insert_with(|| header.tick.game_tick());
            change_count += message_change_count;
        }
    }
    let changes = inspect_json(
        "entities",
        &demo,
        &["--view", "changes", "--tick", "300", "--limit", "1"],
    )?;
    assert_eq!(changes["data"]["total_matching"], change_count);
    let first_change_tick = first_change_tick.ok_or("no entity message changes an entity")?;
    assert_eq!(
        changes["data"]["items"][0]["tick"],
        Value::from(first_change_tick.map(|tick| tick.0))
    );
    Ok(())
}

#[test]
fn the_entity_summary_at_a_tick_counts_the_entities_read_up_to_it() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let mut reader = Demo::open(&*demo)?.into_entity_reader(EntityOptions::default());
    reader.read_to_end_of(GameTick(20_000))?;
    let entities = reader.entities().ok_or("no entities at tick 20000")?;
    let dormant_entity_count = entities
        .iter()
        .filter(|entity| !entity.is_visible())
        .count();
    let visible_entity_count = entities.iter().count() - dormant_entity_count;
    let summary = inspect_json("entities", &demo, &["--view", "summary", "--tick", "20000"])?;
    assert_eq!(summary["data"]["last_tick"], 20_000);
    assert_eq!(
        summary["data"]["visible_entity_count"],
        visible_entity_count
    );
    assert_eq!(
        summary["data"]["dormant_entity_count"],
        dormant_entity_count
    );
    Ok(())
}

#[test]
fn a_tick_past_the_end_reports_the_last_tick_of_the_demo() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let commands = inspect_json("commands", &demo, &[])?;
    let state = inspect_json(
        "entities",
        &demo,
        &[
            "--view",
            "state",
            "--class",
            PLAYER_PAWN_CLASS_NAME,
            "--tick",
            "4000000000",
            "--limit",
            "0",
        ],
    )?;
    assert_eq!(state["data"]["last_tick"], commands["data"]["last_tick"]);
    Ok(())
}

#[test]
fn the_classes_view_counts_the_entities_at_the_tick() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let view = |view: &str, extra_arguments: &[&str]| {
        let arguments = [
            &["--view", view, "--class", "CNPC_Trooper", "--tick", "20000"],
            extra_arguments,
        ]
        .concat();
        inspect_json("entities", &demo, &arguments)
    };
    let classes = view("classes", &[])?;
    let state = view("state", &["--limit", "0"])?;
    assert_eq!(classes["data"]["last_tick"], state["data"]["last_tick"]);
    assert_eq!(
        classes["data"]["items"][0]["live_entity_count"],
        state["data"]["total_matching"]
    );
    Ok(())
}

#[test]
fn a_flag_the_view_does_not_use_is_a_usage_error() -> TestResult {
    for (arguments, flag) in [
        (
            &["entities", "--view", "summary", "--field", "m_"][..],
            "--field",
        ),
        (
            &["entities", "--view", "summary", "--class", "CWorld"],
            "--class",
        ),
        (
            &["entities", "--view", "classes", "--entity-index", "1"],
            "--entity-index",
        ),
        (
            &[
                "entities", "--view", "schema", "--class", "CWorld", "--tick", "1",
            ],
            "--tick",
        ),
        (
            &["string-tables", "--view", "players", "--table", "userinfo"],
            "--table",
        ),
    ] {
        let output = run_inspect(&[arguments, &["missing.dem", "--format", "json"]].concat())?;
        let case = arguments.join(" ");
        assert_eq!(output.status.code(), Some(2), "{case}");
        let error = &stdout_json(&output)?["error"];
        assert_eq!(error["code"], "INVALID_USAGE", "{case}");
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|message| message.contains(flag)),
            "{case}: the message names the flag: {error}"
        );
    }
    Ok(())
}

#[test]
fn the_values_view_refuses_an_entity_of_another_class() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let pawns = inspect_json(
        "entities",
        &demo,
        &[
            "--view",
            "state",
            "--class",
            PLAYER_PAWN_CLASS_NAME,
            "--tick",
            "20000",
            "--limit",
            "1",
        ],
    )?;
    let entity_index = pawns["data"]["items"][0]["entity_index"]
        .as_u64()
        .ok_or("no entity index")?
        .to_string();
    let output = run_inspect(&[
        "entities",
        &demo,
        "--view",
        "values",
        "--entity-index",
        &entity_index,
        "--class",
        "CNPC_Trooper",
        "--tick",
        "20000",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(error_code(&output)?, "UNKNOWN_ENTITY");
    Ok(())
}

#[test]
fn an_index_without_an_entity_is_unknown_at_the_tick() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let output = run_inspect(&[
        "entities",
        &demo,
        "--view",
        "values",
        "--entity-index",
        "16383",
        "--tick",
        "20000",
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(1));
    let error = &stdout_json(&output)?["error"];
    assert_eq!(error["code"], "UNKNOWN_ENTITY");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains("16383") && message.contains("20000")),
        "the message names the index and the tick: {error}"
    );
    Ok(())
}

#[test]
fn a_tick_before_the_first_entity_data_is_a_usage_error_naming_its_tick() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let mut reader = Demo::open(&*demo)?.into_entity_reader(EntityOptions::default());
    let mut first_entity_tick = None;
    while let Some(header) = reader.next_header()? {
        if reader.entities().is_some() {
            first_entity_tick = Some(header.tick);
            break;
        }
    }
    let first_entity_tick = first_entity_tick.ok_or("the demo has no entity data")?;
    let output = run_inspect(&[
        "entities", &demo, "--view", "state", "--tick", "0", "--format", "json",
    ])?;
    assert_eq!(output.status.code(), Some(2));
    let error = &stdout_json(&output)?["error"];
    assert_eq!(error["code"], "INVALID_USAGE");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains(&format!("tick {first_entity_tick}"))),
        "the message names the first entity tick: {error}"
    );
    Ok(())
}

#[test]
fn the_schema_view_lists_the_nested_fields_of_a_class() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let schema = inspect_json(
        "entities",
        &demo,
        &[
            "--view",
            "schema",
            "--class",
            PLAYER_PAWN_CLASS_NAME,
            "--field",
            "m_vecOrigin.m_cell",
        ],
    )?;
    assert_eq!(schema["data"]["class_name"], PLAYER_PAWN_CLASS_NAME);
    let field_names: Vec<&str> = json_array(&schema["data"]["items"])?
        .iter()
        .filter_map(|field| field["field_name"].as_str())
        .collect();
    assert_eq!(
        field_names,
        ["X", "Y", "Z"]
            .map(|axis| { format!("CBodyComponent.m_skeletonInstance.m_vecOrigin.m_cell{axis}") })
    );
    Ok(())
}

#[test]
fn a_byte_field_value_is_an_object_with_its_byte_count() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let class = PLAYER_PAWN_CLASS_NAME;
    let schema = inspect_json(
        "entities",
        &demo,
        &["--view", "schema", "--class", class, "--limit", "100000"],
    )?;
    let byte_field_name = json_array(&schema["data"]["items"])?
        .iter()
        .find(|field| field["field_type"] == "CUtlBinaryBlock")
        .and_then(|field| field["field_name"].as_str())
        .and_then(|field_name| field_name.rsplit('.').next())
        .ok_or("the pawn class has no byte field")?;
    let state = inspect_json(
        "entities",
        &demo,
        &[
            "--view", "state", "--class", class, "--tick", "20000", "--limit", "1",
        ],
    )?;
    let entity_index = state["data"]["items"][0]["entity_index"].to_string();
    let values = inspect_json(
        "entities",
        &demo,
        &[
            "--view",
            "values",
            "--entity-index",
            &entity_index,
            "--field",
            byte_field_name,
            "--tick",
            "20000",
        ],
    )?;
    let values = json_array(&values["data"]["items"])?;
    assert_ne!(values.len(), 0, "the pawn has no {byte_field_name} value");
    for value in values {
        assert!(
            value["value"]["byte_count"].is_u64(),
            "{}: a byte field is not an object with its byte count: {}",
            value["field_name"],
            value["value"]
        );
    }
    Ok(())
}

#[test]
fn the_row_changes_view_counts_the_writes_of_the_summary() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let view = |extra_arguments: &[&str]| {
        let arguments = [&["--tick", "300"], extra_arguments].concat();
        inspect_json("string-tables", &demo, &arguments)
    };
    let summary = view(&["--view", "summary"])?;
    let changes = view(&["--view", "changes", "--limit", "0"])?;
    let userinfo_changes = view(&["--view", "changes", "--table", "userinfo"])?;
    assert_eq!(
        changes["data"]["total_matching"],
        summary["data"]["row_change_count"]
    );
    let userinfo = json_array(&summary["data"]["items"])?
        .iter()
        .find(|table| table["table_name"] == "userinfo")
        .ok_or("no userinfo table")?;
    let userinfo_write_count = userinfo["created_row_count"]
        .as_u64()
        .zip(userinfo["updated_row_count"].as_u64())
        .map(|(created, updated)| created + updated)
        .ok_or("no userinfo counts")?;
    assert_eq!(
        userinfo_changes["data"]["total_matching"],
        userinfo_write_count
    );
    assert!(
        json_array(&userinfo_changes["data"]["items"])?
            .iter()
            .all(|change| change["table_name"] == "userinfo")
    );
    Ok(())
}

#[test]
fn a_manifest_that_cannot_be_read_is_unreadable() -> TestResult {
    let directory = run_inspect(&["corpus", "--manifest", "corpus", "--format", "json"])?;
    assert_eq!(directory.status.code(), Some(1));
    assert_eq!(error_code(&directory)?, "MANIFEST_UNREADABLE");
    Ok(())
}

#[test]
fn a_manifest_that_does_not_parse_is_invalid() -> TestResult {
    let syntax_error = TemporaryCorpus::new("syntax", &[], "[[demo]\n")?.run(&[])?;
    assert_eq!(syntax_error.status.code(), Some(1));
    assert_eq!(error_code(&syntax_error)?, "INVALID_MANIFEST");
    Ok(())
}

#[test]
fn missing_demo_files_are_unreadable() -> TestResult {
    let output = run_inspect(&["header", "missing.dem", "--format", "json"])?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(error_code(&output)?, "DEMO_UNREADABLE");
    Ok(())
}

#[test]
fn files_that_are_not_demos_are_invalid() -> TestResult {
    let output = run_inspect(&["commands", "Cargo.toml", "--format", "json"])?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(error_code(&output)?, "INVALID_DEMO");
    Ok(())
}

fn demo_with_header(game_version: GameVersion) -> Vec<u8> {
    let header = CDemoFileHeader {
        game_directory: Some(format!("/game/citadel_v{}", game_version.0)),
        ..CDemoFileHeader::default()
    };
    let mut writer = DemoWriter::new();
    writer.frame(
        CommandKind::FileHeader.id(),
        u32::MAX,
        &header.encode_to_vec(),
    );
    writer.into_bytes()
}

#[test]
fn the_header_command_reads_the_same_values_from_a_raw_demo_and_its_archive() -> TestResult {
    let game_version = *ProtoSet::LATEST
        .game_versions()
        .last()
        .ok_or("the newest proto set has no game version")?;
    let bytes = demo_with_header(game_version);
    let directory = TemporaryDirectory::new("demo-header")?;
    let raw = directory.path().join("test.dem");
    let archive = soular_replay_file::archive_path(&raw);
    std::fs::write(&raw, &bytes)?;
    soular_replay_file::compress(
        std::fs::File::create(&archive)?,
        bytes.as_slice(),
        bytes.len() as u64,
    )?;
    let expected = inspect_json("header", raw.to_str().ok_or("invalid demo path")?, &[])?;
    let actual = inspect_json(
        "header",
        archive.to_str().ok_or("invalid archive path")?,
        &[],
    )?;
    assert_eq!(actual["data"]["game_version"], game_version.0);
    assert_eq!(actual, expected);
    Ok(())
}

#[test]
fn a_game_version_without_a_proto_set_is_unsupported() -> TestResult {
    let game_version = (0..=u32::MAX)
        .map(GameVersion)
        .find(|game_version| ProtoSet::from_game_version(*game_version).is_none())
        .ok_or("every game version has a proto set")?;
    let directory = TemporaryDirectory::new("unsupported-game-version")?;
    let demo = directory.path().join("unsupported.dem");
    std::fs::write(&demo, demo_with_header(game_version))?;
    let output = run_inspect(&[
        "header",
        demo.to_str().ok_or("the demo path is not UTF-8")?,
        "--format",
        "json",
    ])?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(error_code(&output)?, "UNSUPPORTED_GAME_VERSION");
    Ok(())
}

#[test]
fn usage_errors_exit_with_code_two_and_a_json_error() -> TestResult {
    let output = run_inspect(&["no-such-command", "--format", "json"])?;
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(error_code(&output)?, "INVALID_USAGE");
    Ok(())
}

#[test]
fn usage_errors_follow_the_last_format_before_the_option_terminator() -> TestResult {
    for arguments in [
        &["--format=json", "events", "--format", "human"][..],
        &["events", "--bad-option", "--", "--format=json"][..],
    ] {
        let output = run_inspect(arguments)?;
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(output.stdout, b"");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Usage:"));
    }
    let output = run_inspect(&["--format=human", "events", "--format=ndjson"])?;
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(error_code(&output)?, "INVALID_USAGE");
    assert_eq!(String::from_utf8_lossy(&output.stdout).lines().count(), 1);
    Ok(())
}

#[test]
fn warnings_have_no_colour_when_stderr_is_not_a_terminal() -> TestResult {
    let output = Command::new(env!("CARGO_BIN_EXE_soular-inspect"))
        .args([
            "corpus",
            "--demos-directory",
            "no-such-demos-directory",
            "--format",
            "json",
        ])
        .current_dir(workspace_root())
        .env_remove("NO_COLOR")
        .output()?;
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("some demos are missing"), "{stderr}");
    assert!(
        !stderr.contains('\u{1b}'),
        "an escape code on stderr: {stderr:?}"
    );
    Ok(())
}

#[test]
fn a_reader_that_closes_the_pipe_ends_the_output_quietly() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    for format in ["human", "ndjson"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_soular-inspect"))
            .args([
                "string-tables",
                &demo,
                "--view",
                "changes",
                "--limit",
                "100000",
            ])
            .args(["--format", format])
            .current_dir(workspace_root())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut first_line = String::new();
        BufReader::new(child.stdout.take().ok_or("no stdout")?).read_line(&mut first_line)?;
        let output = child.wait_with_output()?;
        assert!(!first_line.is_empty(), "{format}: no output");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "", "{format}");
        assert_eq!(output.status.code(), Some(0), "{format}");
    }
    Ok(())
}

#[test]
fn a_json_error_that_cannot_reach_stdout_is_one_line_on_stderr() -> TestResult {
    for format in ["json", "ndjson"] {
        let (reader, writer) = std::io::pipe()?;
        drop(reader);
        let output = Command::new(env!("CARGO_BIN_EXE_soular-inspect"))
            .args(["header", "missing.dem", "--format", format])
            .current_dir(workspace_root())
            .stdout(writer)
            .output()?;
        assert_eq!(output.status.code(), Some(1), "{format}");
        let stderr = String::from_utf8(output.stderr)?;
        assert!(
            stderr.starts_with("error [DEMO_UNREADABLE]: "),
            "{format}: {stderr}"
        );
        assert_eq!(stderr.lines().count(), 1, "{format}: {stderr}");
    }
    Ok(())
}

#[test]
fn human_errors_go_to_stderr() -> TestResult {
    let output = run_inspect(&["header", "missing.dem"])?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"");
    assert!(String::from_utf8_lossy(&output.stderr).contains("DEMO_UNREADABLE"));
    Ok(())
}

#[test]
fn json_output_uses_the_envelope_describe_lists() -> TestResult {
    let output = run_inspect(&["describe", "--format", "json"])?;
    assert_eq!(output.status.code(), Some(0));
    let document = stdout_json(&output)?;
    let mut envelope_fields: Vec<&str> = document
        .as_object()
        .ok_or("the document is not an object")?
        .keys()
        .map(String::as_str)
        .collect();
    envelope_fields.sort_unstable();
    assert_eq!(
        envelope_fields,
        ["data", "game_version", "soular_version", "subcommand"]
    );
    let described_fields: Vec<&str> = json_array(&document["data"]["envelope_fields"])?
        .iter()
        .filter_map(|field| field.as_str())
        .collect();
    assert_eq!(described_fields, envelope_fields);
    assert_eq!(document["subcommand"], "describe");
    let ndjson_lines = stdout_lines(&run_inspect(&["describe", "--format", "ndjson"])?)?;
    let described_ndjson_fields: Vec<&str> =
        json_array(&document["data"]["ndjson_envelope_fields"])?
            .iter()
            .filter_map(Value::as_str)
            .collect();
    for line in &ndjson_lines {
        let mut line_fields: Vec<&str> = line
            .as_object()
            .ok_or("an NDJSON line is not an object")?
            .keys()
            .map(String::as_str)
            .collect();
        line_fields.sort_unstable();
        assert_eq!(line_fields, described_ndjson_fields);
    }
    Ok(())
}

#[test]
fn describe_lists_every_subcommand_with_an_output_schema() -> TestResult {
    let document = stdout_json(&run_inspect(&["describe", "--format", "json"])?)?;
    for subcommand in json_array(&document["data"]["subcommands"])? {
        let name = &subcommand["name"];
        assert!(
            subcommand["output_schema"].is_object(),
            "{name}: the subcommand has an output schema"
        );
        output_validator(name.as_str().ok_or("a described subcommand has no name")?)?;
    }
    insta::with_settings!({
        prepend_module_to_snapshot => false,
        omit_expression => true,
        sort_maps => true,
    }, {
        insta::assert_json_snapshot!("describe", document);
    });
    Ok(())
}

#[test]
fn no_described_flag_without_a_value_lists_possible_values() -> TestResult {
    let document = stdout_json(&run_inspect(&["describe", "--format", "json"])?)?;
    let mut arguments = Vec::new();
    described_arguments(&document["data"], &mut arguments);
    assert_ne!(arguments.len(), 0, "describe lists no argument");
    for argument in arguments {
        if argument["has_value"] == false {
            assert!(
                argument.get("possible_values").is_none(),
                "{}: a flag without a value lists possible values",
                argument["flag"]
            );
        }
    }
    Ok(())
}

fn described_arguments<'document>(value: &'document Value, arguments: &mut Vec<&'document Value>) {
    match value {
        Value::Object(fields) => {
            if fields.contains_key("has_value") {
                arguments.push(value);
            }
            for field in fields.values() {
                described_arguments(field, arguments);
            }
        }
        Value::Array(values) => {
            for element in values {
                described_arguments(element, arguments);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[test]
fn advertised_output_schemas_reject_missing_and_mistyped_required_fields() -> TestResult {
    let document = stdout_json(&run_inspect(&["corpus", "--format", "json"])?)?;
    let validator = output_validator("corpus")?;
    let mut missing = document["data"].clone();
    missing
        .as_object_mut()
        .ok_or("corpus data is not an object")?
        .remove("demo_count");
    assert!(
        !validator.is_valid(&missing),
        "a required field was removed"
    );
    let mut mistyped = document["data"].clone();
    mistyped["demo_count"] = Value::String("not an integer".to_owned());
    assert!(
        !validator.is_valid(&mistyped),
        "an integer field became a string"
    );
    Ok(())
}

#[test]
fn every_subcommand_writes_the_items_of_its_json_output_as_ndjson_lines() -> TestResult {
    assert_eq!(ndjson_items(&["corpus", "--limit", "3"])?.len(), 3);
    assert_ne!(ndjson_items(&["describe"])?.len(), 0);
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    assert_eq!(
        ndjson_items(&["header", &demo])?.len(),
        0,
        "header: the summary line holds the whole header"
    );
    for arguments in [
        &["commands"][..],
        &["messages"],
        &["events", "--limit", "5"],
        &[
            "string-tables",
            "--view",
            "rows",
            "--table",
            "EntityNames",
            "--limit",
            "5",
        ],
        &[
            "entities", "--view", "state", "--tick", "300", "--limit", "5",
        ],
    ] {
        let items = ndjson_items(&[arguments, &[&demo]].concat())?;
        assert!(!items.is_empty(), "{}: no NDJSON line", arguments.join(" "));
    }
    Ok(())
}

#[test]
fn ndjson_prints_one_envelope_per_line() -> TestResult {
    let lines = stdout_lines(&run_inspect(&[
        "corpus", "--format", "ndjson", "--limit", "3",
    ])?)?;
    assert_eq!(lines.len(), 4);
    assert!(lines.iter().all(|line| line["subcommand"] == "corpus"));
    Ok(())
}

#[test]
fn ndjson_ends_with_a_summary_of_the_page() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let document = inspect_json("events", &demo, &[])?;
    let lines = stdout_lines(&run_inspect(&["events", &demo, "--format", "ndjson"])?)?;
    let (summary, items) = lines.split_last().ok_or("no NDJSON line")?;
    assert_eq!(summary["record"], "summary");
    assert_eq!(
        summary["data"]["total_matching"],
        document["data"]["total_matching"]
    );
    assert_eq!(document["data"]["returned"], items.len());
    assert!(items.iter().all(|item| item["record"] == "item"));
    Ok(())
}

#[test]
fn the_corpus_defaults_are_found_from_any_working_directory() -> TestResult {
    let corpus_from = |directory: PathBuf| {
        Command::new(env!("CARGO_BIN_EXE_soular-inspect"))
            .args(["corpus", "--format", "json", "--limit", "0"])
            .current_dir(directory)
            .env_remove(DEMOS_DIRECTORY_VARIABLE)
            .output()
    };
    let from_a_crate = corpus_from(workspace_root().join("crates"))?;
    assert_eq!(from_a_crate.status.code(), Some(0));
    let from_the_root = corpus_from(workspace_root())?;
    assert_eq!(
        stdout_json(&from_a_crate)?["data"],
        stdout_json(&from_the_root)?["data"]
    );
    Ok(())
}

#[test]
fn corpus_listing_respects_limit_and_offset() -> TestResult {
    let listing = stdout_json(&run_inspect(&[
        "corpus", "--format", "json", "--limit", "2", "--offset", "1",
    ])?)?;
    assert_eq!(listing["data"]["returned"], 2);
    assert_eq!(listing["data"]["offset"], 1);
    Ok(())
}

#[test]
fn a_demo_with_the_wrong_size_fails_the_corpus_check() -> TestResult {
    let corpus = TemporaryCorpus::new(
        "size",
        &[("1.dem", b"abc")],
        &ManifestEntry {
            size_bytes: 10,
            ..empty_demo(1)
        }
        .to_manifest_text(),
    )?;
    let output = corpus.run(&[])?;
    assert_eq!(output.status.code(), Some(3));
    let data = &stdout_json(&output)?["data"];
    assert_eq!(data["size_mismatch_demo_count"], 1);
    assert_eq!(data["items"][0]["status"], "size_mismatch");
    assert_eq!(data["items"][0]["actual_size_bytes"], 3);
    Ok(())
}

#[test]
fn a_changed_demo_is_only_caught_when_hashes_are_checked() -> TestResult {
    let corpus = TemporaryCorpus::new(
        "hash",
        &[("1.dem", b"")],
        &changed_demo(1).to_manifest_text(),
    )?;
    let without_hashes = corpus.run(&[])?;
    assert_eq!(without_hashes.status.code(), Some(0));

    let with_hashes = corpus.run(&["--check-hashes"])?;
    assert_eq!(with_hashes.status.code(), Some(3));
    let demo = &stdout_json(&with_hashes)?["data"]["items"][0];
    assert_eq!(demo["hash_check"], "mismatch");
    assert_eq!(demo["actual_sha256"], empty_demo(1).sha256.to_string());
    Ok(())
}

#[test]
fn the_hash_check_covers_demos_outside_the_page() -> TestResult {
    let manifest = empty_demo(1).to_manifest_text() + &changed_demo(2).to_manifest_text();
    let corpus = TemporaryCorpus::new("hash-page", &[("1.dem", b""), ("2.dem", b"")], &manifest)?;
    let output = corpus.run(&["--check-hashes", "--limit", "1"])?;
    assert_eq!(output.status.code(), Some(3));
    let data = &stdout_json(&output)?["data"];
    assert_eq!(data["hash_mismatch_demo_count"], 1);
    assert_eq!(data["items"][0]["hash_check"], "match");
    Ok(())
}

#[test]
fn an_unchanged_demo_passes_the_hash_check() -> TestResult {
    let corpus = TemporaryCorpus::new(
        "match",
        &[("1.dem", b"")],
        &empty_demo(1).to_manifest_text(),
    )?;
    let output = corpus.run(&["--check-hashes"])?;
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout_json(&output)?["data"]["items"][0]["hash_check"],
        "match"
    );
    Ok(())
}

#[test]
fn corpus_reports_the_archive_name_and_checks_the_original_demo_bytes() -> TestResult {
    let bytes = b"demo content";
    let entry = ManifestEntry::from_content(MatchId(1), GameVersion(6821), bytes);
    let mut archive = Vec::new();
    soular_replay_file::compress(&mut archive, bytes.as_slice(), entry.size_bytes)?;
    let corpus = TemporaryCorpus::new(
        "archive",
        &[("1.dem.zst", &archive)],
        &entry.to_manifest_text(),
    )?;
    let output = corpus.run(&["--check-hashes"])?;
    assert_eq!(output.status.code(), Some(0));
    let item = &stdout_json(&output)?["data"]["items"][0];
    assert_eq!(item["file_name"], "1.dem.zst");
    assert_eq!(item["size_bytes"], bytes.len());
    assert_eq!(item["status"], "present");
    assert_eq!(item["hash_check"], "match");
    Ok(())
}

#[test]
fn a_missing_demo_is_reported_without_failing() -> TestResult {
    let corpus = TemporaryCorpus::new("missing", &[], &empty_demo(1).to_manifest_text())?;
    let output = corpus.run(&[])?;
    assert_eq!(output.status.code(), Some(0));
    let data = &stdout_json(&output)?["data"];
    assert_eq!(data["missing_demo_count"], 1);
    assert_eq!(data["items"][0]["status"], "missing");
    Ok(())
}

#[test]
fn an_invalid_manifest_is_a_structured_error() -> TestResult {
    let duplicate = empty_demo(1).to_manifest_text().repeat(2);
    let corpus = TemporaryCorpus::new("invalid", &[], &duplicate)?;
    let output = corpus.run(&[])?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(error_code(&output)?, "INVALID_MANIFEST");
    Ok(())
}

#[test]
fn human_header_and_commands_output_are_text_tables() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let demo: &str = &demo;
    let header = run_inspect(&["header", demo])?;
    assert_eq!(header.status.code(), Some(0));
    let header_text = String::from_utf8(header.stdout)?;
    assert!(header_text.starts_with("FIELD"));
    assert!(header_text.contains("game version"));
    assert!(header_text.contains("SourceTV Demo"));

    let commands = run_inspect(&["commands", demo])?;
    assert_eq!(commands.status.code(), Some(0));
    let commands_text = String::from_utf8(commands.stdout)?;
    assert!(commands_text.contains("end: stopped"));
    assert!(commands_text.contains("full_packet"));
    Ok(())
}

#[test]
fn commands_ndjson_prints_one_line_per_command_kind() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let demo: &str = &demo;
    let commands_json = inspect_json("commands", demo, &[])?;
    let command_kind_count = json_array(&commands_json["data"]["command_kinds"])?.len();
    let lines = stdout_lines(&run_inspect(&["commands", demo, "--format", "ndjson"])?)?;
    let (summary, items) = lines.split_last().ok_or("no NDJSON line")?;
    assert_eq!(items.len(), command_kind_count);
    assert!(lines.iter().all(|line| line["subcommand"] == "commands"));
    assert!(items.iter().all(|line| line["data"]["kind"].is_string()));
    assert_eq!(
        summary["data"]["frame_count"],
        commands_json["data"]["frame_count"]
    );
    Ok(())
}

#[test]
fn events_default_to_the_gameplay_messages_without_net_ticks() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let first_page = inspect_json("events", &demo, &["--limit", "5"])?;
    let type_names: Vec<&str> = json_array(&first_page["data"]["type_names"])?
        .iter()
        .filter_map(|type_name| type_name.as_str())
        .collect();
    assert!(!type_names.contains(&"CNETMsg_Tick"));
    assert!(type_names.contains(&"CCitadelUserMsg_HeroKilled"));
    assert_eq!(
        first_page["data"]["items"][0]["type_name"],
        "CSVCMsg_ServerInfo"
    );
    assert_eq!(first_page["data"]["items"][0]["message_id"], 40);
    Ok(())
}

#[test]
fn events_respect_limit_and_offset() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let first_page = inspect_json("events", &demo, &["--limit", "5"])?;
    assert_eq!(first_page["data"]["returned"], 5);
    let total_matching = first_page["data"]["total_matching"]
        .as_u64()
        .ok_or("no total")?;
    let offset = (total_matching - 2).to_string();
    let tail = inspect_json("events", &demo, &["--offset", &offset])?;
    assert_eq!(tail["data"]["returned"], 2);
    Ok(())
}

#[test]
fn events_filter_by_several_message_types() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let document = inspect_json(
        "events",
        &demo,
        &[
            "--type-name",
            "CCitadelUserMsg_HeroKilled,CCitadelUserMsg_PostMatchDetails",
            "--limit",
            "1000",
        ],
    )?;
    let events = json_array(&document["data"]["items"])?;
    assert!(events.iter().all(|event| {
        event["type_name"] == "CCitadelUserMsg_HeroKilled"
            || event["type_name"] == "CCitadelUserMsg_PostMatchDetails"
    }));
    let last = events.last().ok_or("no events")?;
    assert_eq!(last["type_name"], "CCitadelUserMsg_PostMatchDetails");
    assert!(
        last["fields"]["match_details"]["match_info"]["match_id"].is_u64(),
        "the post-match bytes decode"
    );
    Ok(())
}

#[test]
fn unknown_and_unqualified_message_types_have_distinct_errors() -> TestResult {
    for (type_name, expected) in [
        ("CExplosions", "UNKNOWN_MESSAGE_TYPE"),
        ("CCitadelUserMsg_ChatEvent", "UNQUALIFIED_MESSAGE_TYPE"),
    ] {
        let output = run_inspect(&[
            "events",
            "x.dem",
            "--type-name",
            type_name,
            "--format",
            "json",
        ])?;
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(error_code(&output)?, expected);
    }
    Ok(())
}
