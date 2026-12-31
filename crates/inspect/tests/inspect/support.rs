use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::OnceLock;

use serde_json::Value;
use soular_corpus::{
    AdmittedDemo, Corpus, CorpusDemo, DemoSelection, ManifestEntry, workspace_root,
};
use soular_demo::ids::{GameVersion, MatchId, Sha256};
pub(crate) use soular_test_support::TestResult;

pub(crate) const VERSION_PLACEHOLDER: &str = "[soular_version]";

pub(crate) struct TemporaryCorpus {
    directory: PathBuf,
}

impl TemporaryCorpus {
    pub(crate) fn new(
        name: &str,
        demos: &[(&str, &[u8])],
        manifest: &str,
    ) -> std::io::Result<Self> {
        let directory =
            std::env::temp_dir().join(format!("soular-inspect-{name}-{}", std::process::id()));
        std::fs::create_dir_all(directory.join("demos"))?;
        for (file_name, contents) in demos {
            std::fs::write(directory.join("demos").join(file_name), contents)?;
        }
        std::fs::write(directory.join("manifest.toml"), manifest)?;
        Ok(Self { directory })
    }

    pub(crate) fn run(&self, extra_arguments: &[&str]) -> std::io::Result<Output> {
        let manifest = self.directory.join("manifest.toml");
        let demos = self.directory.join("demos");
        let mut arguments = vec![
            "corpus",
            "--format",
            "json",
            "--manifest",
            manifest.to_str().unwrap_or_default(),
            "--demos-directory",
            demos.to_str().unwrap_or_default(),
        ];
        arguments.extend_from_slice(extra_arguments);
        run_inspect(&arguments)
    }
}

impl Drop for TemporaryCorpus {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.directory).ok();
    }
}

pub(crate) struct RegressionDemo(AdmittedDemo);

impl std::ops::Deref for RegressionDemo {
    type Target = str;

    fn deref(&self) -> &str {
        self.0.path.to_str().unwrap_or_default()
    }
}

pub(crate) fn run_inspect(arguments: &[&str]) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_soular-inspect"))
        .args(arguments)
        .current_dir(workspace_root())
        .env("NO_COLOR", "1")
        .output()
}

pub(crate) fn stdout_json(output: &Output) -> TestResult<Value> {
    let document: Value = serde_json::from_slice(&output.stdout)?;
    if let Some(subcommand) = document["subcommand"].as_str() {
        output_validator(subcommand)?
            .validate(&document["data"])
            .map_err(|error| {
                format!("{subcommand} output violates its advertised schema: {error}")
            })?;
    }
    Ok(document)
}

pub(crate) fn output_validator(subcommand: &str) -> TestResult<&'static jsonschema::Validator> {
    static VALIDATORS: OnceLock<Result<BTreeMap<String, jsonschema::Validator>, String>> =
        OnceLock::new();
    let validators = VALIDATORS
        .get_or_init(|| {
            let output = run_inspect(&["describe", "--format", "json"])
                .map_err(|error| error.to_string())?;
            if !output.status.success() {
                return Err("describe failed while loading output schemas".to_owned());
            }
            let document: Value =
                serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
            let subcommands = document["data"]["subcommands"]
                .as_array()
                .ok_or("describe has no subcommands")?;
            subcommands
                .iter()
                .map(|subcommand| {
                    let name = subcommand["name"]
                        .as_str()
                        .ok_or("a described subcommand has no name")?;
                    let validator = jsonschema::validator_for(&subcommand["output_schema"])
                        .map_err(|error| format!("{name} has an invalid output schema: {error}"))?;
                    Ok((name.to_owned(), validator))
                })
                .collect()
        })
        .as_ref()
        .map_err(Clone::clone)?;
    Ok(validators
        .get(subcommand)
        .ok_or_else(|| format!("{subcommand} has no advertised output schema"))?)
}

pub(crate) fn stdout_lines(output: &Output) -> serde_json::Result<Vec<Value>> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(serde_json::from_str)
        .collect()
}

pub(crate) fn ndjson_items(arguments: &[&str]) -> TestResult<Vec<Value>> {
    let case = arguments.join(" ");
    let lines = stdout_lines(&run_inspect(
        &[arguments, &["--format", "ndjson"]].concat(),
    )?)?;
    let document = stdout_json(&run_inspect(&[arguments, &["--format", "json"]].concat())?)?;
    assert!(
        lines
            .iter()
            .all(|line| line["subcommand"] == document["subcommand"]),
        "{case}: every line names the subcommand"
    );
    let (summary, item_lines) = lines.split_last().ok_or("no NDJSON line")?;
    assert_eq!(summary["record"], "summary", "{case}: the last line");
    assert!(
        item_lines.iter().all(|line| line["record"] == "item"),
        "{case}: every line before the summary is an item"
    );
    let items: Vec<Value> = item_lines.iter().map(|line| line["data"].clone()).collect();
    let data = &document["data"];
    let mut rebuilt = summary["data"].clone();
    let item_field = data
        .as_object()
        .and_then(|fields| fields.keys().find(|field| rebuilt.get(field).is_none()));
    if let Some(item_field) = item_field {
        rebuilt[item_field] = Value::from(items.clone());
    }
    assert_eq!(
        &rebuilt, data,
        "{case}: the NDJSON lines do not rebuild the JSON document"
    );
    Ok(items)
}

pub(crate) fn inspect_json(
    command: &str,
    demo: &str,
    extra_arguments: &[&str],
) -> TestResult<Value> {
    let mut arguments = vec![command, demo, "--format", "json"];
    arguments.extend_from_slice(extra_arguments);
    let output = run_inspect(&arguments)?;
    if !output.status.success() {
        return Err(format!(
            "{command} failed: {}",
            String::from_utf8_lossy(&output.stdout)
        )
        .into());
    }
    stdout_json(&output)
}

pub(crate) fn error_code(output: &Output) -> TestResult<String> {
    let document = stdout_json(output)?;
    Ok(document["error"]["code"]
        .as_str()
        .ok_or("the output has no error code")?
        .to_owned())
}

pub(crate) fn json_array(value: &Value) -> TestResult<&Vec<Value>> {
    Ok(value.as_array().ok_or("the value is not an array")?)
}

pub(crate) fn empty_demo(match_id: u64) -> ManifestEntry {
    ManifestEntry::from_content(MatchId(match_id), GameVersion(6821), b"")
}

pub(crate) fn changed_demo(match_id: u64) -> ManifestEntry {
    ManifestEntry {
        sha256: Sha256::from_bytes([0; 32]),
        ..empty_demo(match_id)
    }
}

pub(crate) fn tracked_demos() -> TestResult<Vec<CorpusDemo>> {
    Ok(Corpus::open_workspace()?.present_demos(DemoSelection::Tracked)?)
}

pub(crate) fn demo_path(demo: &CorpusDemo) -> TestResult<&str> {
    Ok(demo.path.to_str().ok_or("a demo path is not UTF-8")?)
}

pub(crate) fn regression_demo() -> TestResult<Option<RegressionDemo>> {
    let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(None);
    };
    demo_path(&demo)?;
    Ok(Some(RegressionDemo(demo)))
}
