use clap::{CommandFactory, ValueEnum};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::cli::{Cli, OutputFormat};
use crate::error::{ErrorCode, ExitStatus, InspectError};
use crate::output::{Envelope, ErrorEnvelope, Record, SOULAR_VERSION, TextTable};
use crate::subcommand::{SubcommandKind, SubcommandOutput, SubcommandReport};

const HIDDEN_ARGUMENTS: [&str; 2] = ["help", "version"];

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DescribeOutput {
    tool: &'static str,
    soular_version: &'static str,
    formats: Vec<String>,
    envelope_fields: Vec<String>,
    ndjson_envelope_fields: Vec<String>,
    error_envelope_fields: Vec<String>,
    global_arguments: Vec<ArgumentDescription>,
    subcommands: Vec<SubcommandDescription>,
    exit_codes: Vec<ExitCodeDescription>,
    error_codes: Vec<ErrorCodeDescription>,
}

impl SubcommandOutput for DescribeOutput {
    const KIND: SubcommandKind = SubcommandKind::Describe;

    fn render_human(&self) -> String {
        let mut table = TextTable::new(vec!["SUBCOMMAND", "DESCRIPTION"]);
        for subcommand in &self.subcommands {
            table.push_row(vec![subcommand.name.clone(), subcommand.about.clone()]);
        }
        let mut text = format!(
            "{} {}\n\n{}",
            self.tool,
            self.soular_version,
            table.render()
        );
        text.push_str(
            "\nuse --format json for every argument, output schema, exit code and error code\n",
        );
        text
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(
    description = "`ndjson_item_field` names the list field of `output_schema` that NDJSON writes one element per\nline; the last line holds the other fields."
)]
struct SubcommandDescription {
    name: String,
    about: String,
    arguments: Vec<ArgumentDescription>,
    output_schema: Option<Value>,
    ndjson_item_field: Option<&'static str>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(description = "`possible_values` is absent when the argument takes no value.")]
struct ArgumentDescription {
    name: String,
    flag: Option<String>,
    is_positional: bool,
    is_required: bool,
    required_by: Vec<RequirementDescription>,
    has_value: bool,
    value_name: Option<String>,
    value_delimiter: Option<char>,
    help: String,
    default_values: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    possible_values: Option<Vec<PossibleValueDescription>>,
    environment_variable: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(description = "A `--view` value that requires the argument.")]
struct RequirementDescription {
    view: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct PossibleValueDescription {
    name: String,
    help: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ExitCodeDescription {
    exit_code: u8,
    meaning: &'static str,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ErrorCodeDescription {
    #[schemars(with = "String")]
    code: ErrorCode,
    exit_code: u8,
    meaning: &'static str,
}

pub(crate) fn run() -> SubcommandReport<DescribeOutput> {
    SubcommandReport::success(None, build_output())
}

fn build_output() -> DescribeOutput {
    let cli = Cli::command();
    let sample_error = InspectError::new(ErrorCode::InvalidUsage, String::new());
    DescribeOutput {
        tool: "soular-inspect",
        soular_version: SOULAR_VERSION,
        formats: OutputFormat::value_variants()
            .iter()
            .filter_map(ValueEnum::to_possible_value)
            .map(|format| format.get_name().to_owned())
            .collect(),
        envelope_fields: field_names(&Envelope::new("", None, None, &()), ""),
        ndjson_envelope_fields: field_names(&Envelope::new("", None, Some(Record::Item), &()), ""),
        error_envelope_fields: field_names(
            &ErrorEnvelope {
                error: &sample_error,
            },
            "",
        ),
        global_arguments: describe_arguments(&cli, None),
        subcommands: cli.get_subcommands().map(describe_subcommand).collect(),
        exit_codes: ExitStatus::ALL
            .iter()
            .map(|status| ExitCodeDescription {
                exit_code: status.code(),
                meaning: status.meaning(),
            })
            .collect(),
        error_codes: ErrorCode::ALL
            .iter()
            .map(|code| ErrorCodeDescription {
                code: *code,
                exit_code: code.exit_status().code(),
                meaning: code.meaning(),
            })
            .collect(),
    }
}

fn field_names(sample: &impl Serialize, prefix: &str) -> Vec<String> {
    let Ok(Value::Object(mut fields)) = serde_json::to_value(sample) else {
        return Vec::new();
    };
    fields.sort_keys();
    fields
        .iter()
        .flat_map(|(name, value)| {
            let path = format!("{prefix}{name}");
            if value.is_object() {
                field_names(value, &format!("{path}."))
            } else {
                vec![path]
            }
        })
        .collect()
}

fn describe_subcommand(subcommand: &clap::Command) -> SubcommandDescription {
    let name = subcommand.get_name().to_owned();
    let kind = SubcommandKind::ALL
        .into_iter()
        .find(|kind| kind.name() == name);
    SubcommandDescription {
        about: subcommand.get_about().map_or_default(ToString::to_string),
        arguments: describe_arguments(subcommand, kind),
        output_schema: kind.and_then(SubcommandKind::output_schema),
        ndjson_item_field: kind.and_then(SubcommandKind::ndjson_item_field),
        name,
    }
}

fn describe_arguments(
    command: &clap::Command,
    kind: Option<SubcommandKind>,
) -> Vec<ArgumentDescription> {
    command
        .get_arguments()
        .filter(|argument| !HIDDEN_ARGUMENTS.contains(&argument.get_id().as_str()))
        .map(|argument| {
            let flag = argument
                .get_long()
                .map(|long_name| format!("--{long_name}"));
            let has_value = argument.get_action().takes_values();
            ArgumentDescription {
                name: argument.get_id().to_string(),
                is_positional: argument.is_positional(),
                is_required: argument.is_required_set(),
                required_by: kind
                    .zip(flag.as_deref())
                    .map_or_default(|(kind, flag)| kind.views_requiring(flag))
                    .into_iter()
                    .map(|view| RequirementDescription { view })
                    .collect(),
                has_value,
                value_name: has_value.then(|| {
                    argument
                        .get_value_names()
                        .and_then(<[_]>::first)
                        .map_or_else(
                            || argument.get_id().as_str().to_uppercase(),
                            ToString::to_string,
                        )
                }),
                value_delimiter: argument.get_value_delimiter(),
                help: argument.get_help().map_or_default(ToString::to_string),
                default_values: argument
                    .get_default_values()
                    .iter()
                    .map(|value| value.to_string_lossy().into_owned())
                    .collect(),
                possible_values: has_value.then(|| {
                    argument
                        .get_possible_values()
                        .iter()
                        .map(|value| PossibleValueDescription {
                            name: value.get_name().to_owned(),
                            help: value.get_help().map(ToString::to_string),
                        })
                        .collect()
                }),
                environment_variable: argument
                    .get_env()
                    .map(|name| name.to_string_lossy().into_owned()),
                flag,
            }
        })
        .collect()
}
