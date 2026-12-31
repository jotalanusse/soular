use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::path::Path;

use soular_corpus::{
    Corpus, DemoSnapshot, SnapshotTracking, snapshot_directory, try_in_parallel, workspace_root,
};
use soular_demo::Demo;
use soular_demo::tables::{Player, StringTableOptions};

use crate::support::{
    TestResult, VERSION_PLACEHOLDER, demo_path, inspect_json, json_array, run_inspect, stdout_json,
    tracked_demos,
};

const MIN_MATCHED_NAME_CHARACTERS: usize = 4;
const SNAPSHOT_HEADER_END: &str = "\n---\n";

#[derive(Debug, Default)]
struct PrivatePlayerData {
    names: HashSet<String>,
    ids: HashSet<u64>,
}

impl PrivatePlayerData {
    fn read(path: &Path) -> TestResult<Self> {
        let mut reader = Demo::open(path)?.into_string_table_reader(StringTableOptions::default());
        let mut data = Self::default();
        while reader.next_header()?.is_some() {
            data.add(
                reader
                    .string_tables()
                    .player_changes(reader.row_changes())?,
            );
        }
        data.add(reader.string_tables().players()?);
        Ok(data)
    }

    fn add(&mut self, players: Vec<Player>) {
        for player in players {
            if player.is_bot || player.is_source_tv {
                continue;
            }
            if player.name.chars().count() >= MIN_MATCHED_NAME_CHARACTERS {
                self.names.insert(player.name);
            }
            if let Some(steam_id) = player.steam_id {
                self.ids.insert(steam_id.0);
                self.ids.insert(u64::from(steam_id.account_id().0));
            }
        }
    }

    fn match_count(&self, value: &serde_json::Value) -> usize {
        match value {
            serde_json::Value::String(text) => usize::from(self.matches_text(text)),
            serde_json::Value::Number(number) => {
                usize::from(number.as_u64().is_some_and(|id| self.ids.contains(&id)))
            }
            serde_json::Value::Array(values) => {
                values.iter().map(|value| self.match_count(value)).sum()
            }
            serde_json::Value::Object(entries) => entries
                .iter()
                .map(|(key, value)| usize::from(self.matches_text(key)) + self.match_count(value))
                .sum(),
            serde_json::Value::Null | serde_json::Value::Bool(_) => 0,
        }
    }

    fn matches_text(&self, text: &str) -> bool {
        self.names.contains(text) || text.parse::<u64>().is_ok_and(|id| self.ids.contains(&id))
    }
}

fn snapshot_command(snapshot: DemoSnapshot) -> (&'static str, &'static [&'static str]) {
    match snapshot {
        DemoSnapshot::Header => ("header", &[]),
        DemoSnapshot::Commands => ("commands", &[]),
        DemoSnapshot::Messages => ("messages", &[]),
        DemoSnapshot::HeroKills => (
            "events",
            &[
                "--type-name",
                "CCitadelUserMsg_HeroKilled",
                "--limit",
                "1000",
            ],
        ),
        DemoSnapshot::StringTables => ("string-tables", &[]),
        DemoSnapshot::Entities => ("entities", &["--limit", "1000"]),
    }
}

#[test]
fn tracked_snapshots_hold_no_player_name_or_account_id() -> TestResult {
    let root = workspace_root();
    try_in_parallel(&tracked_demos()?, |demo| -> TestResult {
        let file_name = &demo.file_name();
        let private_data = PrivatePlayerData::read(&demo.path)?;
        assert!(
            !private_data.names.is_empty() && !private_data.ids.is_empty(),
            "{file_name}: the userinfo table names no player"
        );
        let snapshot_directory = snapshot_directory(&root, &demo.manifest_entry)
            .ok_or_else(|| format!("{file_name}: the demo has no snapshots"))?;
        for snapshot in DemoSnapshot::ALL {
            let path = snapshot_directory.join(snapshot.file_name());
            let text = std::fs::read_to_string(&path)?;
            let (_, body) = text
                .split_once(SNAPSHOT_HEADER_END)
                .ok_or_else(|| format!("{}: no snapshot header", path.display()))?;
            let match_count = private_data.match_count(&serde_json::from_str(body)?);
            assert_eq!(
                match_count,
                0,
                "{}: {match_count} keys or values are a player name or account id",
                path.display()
            );
        }
        Ok(())
    })?;
    Ok(())
}

#[test]
fn tracked_demos_match_their_snapshots() -> TestResult {
    let root = workspace_root();
    let mismatches = try_in_parallel(&tracked_demos()?, |demo| -> TestResult<Vec<String>> {
        let path = demo_path(demo)?;
        let file_name = &demo.file_name();
        let snapshot_directory = snapshot_directory(&root, &demo.manifest_entry)
            .ok_or_else(|| format!("{file_name}: the demo has no snapshots"))?;
        let mut mismatches = Vec::new();
        for snapshot in DemoSnapshot::ALL {
            let (command, extra_arguments) = snapshot_command(snapshot);
            let mut document = inspect_json(command, path, extra_arguments)?;
            if let Some(total_matching) = document["data"].get("total_matching") {
                assert_eq!(
                    &document["data"]["returned"], total_matching,
                    "{file_name}: the {command} snapshot holds every item"
                );
            }
            document["soular_version"] = serde_json::Value::from(VERSION_PLACEHOLDER);
            let is_equal = std::panic::catch_unwind(AssertUnwindSafe(|| {
                insta::with_settings!({
                    snapshot_path => &snapshot_directory,
                    prepend_module_to_snapshot => false,
                    omit_expression => true,
                    sort_maps => true,
                    description => format!("soular-inspect {command} {file_name} {}", extra_arguments.join(" ")).trim_end().to_owned(),
                }, {
                    insta::assert_json_snapshot!(snapshot.name(), document);
                });
            }))
            .is_ok();
            if !is_equal {
                mismatches.push(format!("{file_name} {}", snapshot.name()));
            }
        }
        Ok(mismatches)
    })?
    .concat();
    assert!(
        mismatches.is_empty(),
        "{} snapshots differ: {}",
        mismatches.len(),
        mismatches.join(", ")
    );
    Ok(())
}

#[test]
fn the_corpus_listing_counts_the_demos_of_the_manifest() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let manifest = corpus.manifest();
    let listing = stdout_json(&run_inspect(&["corpus", "--format", "json"])?)?;
    let data = &listing["data"];
    assert_eq!(data["demo_count"], manifest.demos.len());
    let tracked_demo_count = manifest
        .demos
        .iter()
        .filter(|manifest_entry| manifest_entry.snapshot_tracking == SnapshotTracking::Tracked)
        .count();
    assert_eq!(data["tracked_demo_count"], tracked_demo_count);
    let listed_versions: Vec<u64> = json_array(&data["game_versions"])?
        .iter()
        .filter_map(|version| version["game_version"].as_u64())
        .collect();
    let manifest_versions: Vec<u64> = manifest
        .game_versions()
        .into_iter()
        .map(|game_version| u64::from(game_version.0))
        .collect();
    assert_eq!(listed_versions, manifest_versions);
    let listed_demo_count: u64 = json_array(&data["game_versions"])?
        .iter()
        .filter_map(|version| version["demo_count"].as_u64())
        .sum();
    assert_eq!(data["demo_count"], listed_demo_count);
    Ok(())
}

#[test]
fn every_subcommand_that_reads_a_demo_has_a_snapshot() -> TestResult {
    let document = stdout_json(&run_inspect(&["describe", "--format", "json"])?)?;
    for subcommand in json_array(&document["data"]["subcommands"])? {
        let reads_a_demo = json_array(&subcommand["arguments"])?
            .iter()
            .any(|argument| argument["name"] == "demo" && argument["is_positional"] == true);
        if reads_a_demo {
            let name = subcommand["name"]
                .as_str()
                .ok_or("a subcommand has no name")?;
            assert!(
                DemoSnapshot::ALL
                    .into_iter()
                    .any(|snapshot| snapshot_command(snapshot).0 == name),
                "{name} reads a demo but has no snapshot"
            );
        }
    }
    Ok(())
}
