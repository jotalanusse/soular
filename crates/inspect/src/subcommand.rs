use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;
use soular_demo::DemoError;
use soular_demo::ids::{GameTick, GameVersion, Tick};
use soular_demo::messages::{MessageHeader, MessageSource};

use crate::cli::{Cli, DemoArguments, OutputFormat, views_requiring};
use crate::error::{ExitStatus, InspectError};
use crate::output;
use crate::{
    commands_command, corpus_command, describe_command, entities_command, events_command,
    header_command, messages_command, string_tables_command,
};

pub(crate) use crate::corpus_command::CorpusArguments;
pub(crate) use crate::entities_command::EntitiesArguments;
pub(crate) use crate::events_command::EventsArguments;
pub(crate) use crate::string_tables_command::StringTablesArguments;

#[derive(Debug, clap::Subcommand)]
pub(crate) enum Subcommand {
    #[command(about = "Show the demo file header: game version, server, duration")]
    Header(DemoArguments),
    #[command(about = "Show the outer command stream: counts, sizes, compression")]
    Commands(DemoArguments),
    #[command(about = "Count packet messages by type: id, name, family, count and bytes")]
    Messages(DemoArguments),
    #[command(
        about = "Decode packet messages one by one, in Valve's types (see messages for counts)"
    )]
    Events(EventsArguments),
    #[command(
        about = "Show string tables, their changes, players and modifiers",
        after_help = "Example:\n  soular-inspect string-tables <DEMO> --view rows --table userinfo"
    )]
    StringTables(StringTablesArguments),
    #[command(
        about = "Show entity classes, fields and values",
        after_help = "Example:\n  soular-inspect entities <DEMO> --view state --class CCitadelPlayerPawn --tick 20000"
    )]
    Entities(EntitiesArguments),
    #[command(about = "List the demo corpus and check files against the manifest")]
    Corpus(CorpusArguments),
    #[command(
        about = "Describe every subcommand, argument, output shape, exit code and error code"
    )]
    Describe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubcommandKind {
    Header,
    Commands,
    Messages,
    Events,
    StringTables,
    Entities,
    Corpus,
    Describe,
}

impl SubcommandKind {
    pub(crate) const ALL: [Self; 8] = [
        Self::Header,
        Self::Commands,
        Self::Messages,
        Self::Events,
        Self::StringTables,
        Self::Entities,
        Self::Corpus,
        Self::Describe,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Header => "header",
            Self::Commands => "commands",
            Self::Messages => "messages",
            Self::Events => "events",
            Self::StringTables => "string-tables",
            Self::Entities => "entities",
            Self::Corpus => "corpus",
            Self::Describe => "describe",
        }
    }

    pub(crate) fn output_schema(self) -> Option<Value> {
        match self {
            Self::Header => schema_of::<header_command::HeaderOutput>(),
            Self::Commands => schema_of::<commands_command::CommandsOutput>(),
            Self::Messages => schema_of::<messages_command::MessagesOutput>(),
            Self::Events => schema_of::<events_command::EventsOutput>(),
            Self::StringTables => schema_of::<string_tables_command::StringTablesOutput>(),
            Self::Entities => schema_of::<entities_command::EntitiesOutput>(),
            Self::Corpus => schema_of::<corpus_command::CorpusOutput>(),
            Self::Describe => schema_of::<describe_command::DescribeOutput>(),
        }
    }

    pub(crate) fn ndjson_item_field(self) -> Option<&'static str> {
        match self {
            Self::Header => None,
            Self::Commands => Some("command_kinds"),
            Self::Messages => Some("messages"),
            Self::Events | Self::StringTables | Self::Entities | Self::Corpus => Some("items"),
            Self::Describe => Some("subcommands"),
        }
    }

    pub(crate) fn views_requiring(self, flag: &str) -> Vec<String> {
        match self {
            Self::StringTables => views_requiring(&string_tables_command::VIEW_FLAGS, flag),
            Self::Entities => views_requiring(&entities_command::VIEW_FLAGS, flag),
            Self::Header
            | Self::Commands
            | Self::Messages
            | Self::Events
            | Self::Corpus
            | Self::Describe => Vec::new(),
        }
    }
}

pub(crate) trait SubcommandOutput: Serialize {
    const KIND: SubcommandKind;

    fn render_human(&self) -> String;
}

#[derive(Debug)]
pub(crate) struct SubcommandReport<Output> {
    pub(crate) game_version: Option<GameVersion>,
    pub(crate) output: Output,
    pub(crate) exit_status: ExitStatus,
}

impl<Output> SubcommandReport<Output> {
    pub(crate) fn success(game_version: Option<GameVersion>, output: Output) -> Self {
        Self {
            game_version,
            output,
            exit_status: ExitStatus::Success,
        }
    }
}

pub(crate) fn run(cli: &Cli) -> Result<ExitStatus, InspectError> {
    let format = cli.format;
    match &cli.subcommand {
        Subcommand::Header(arguments) => write_report(format, &header_command::run(arguments)?),
        Subcommand::Commands(arguments) => write_report(format, &commands_command::run(arguments)?),
        Subcommand::Messages(arguments) => write_report(format, &messages_command::run(arguments)?),
        Subcommand::Events(arguments) => write_report(format, &events_command::run(arguments)?),
        Subcommand::StringTables(arguments) => {
            write_report(format, &string_tables_command::run(arguments)?)
        }
        Subcommand::Entities(arguments) => write_report(format, &entities_command::run(arguments)?),
        Subcommand::Corpus(arguments) => write_report(format, &corpus_command::run(arguments)?),
        Subcommand::Describe => write_report(format, &describe_command::run()),
    }
}

pub(crate) fn next_header_up_to(
    reader: &mut impl MessageSource,
    last_tick: Option<GameTick>,
) -> Result<Option<MessageHeader>, DemoError> {
    match last_tick {
        Some(last_tick) => reader.next_header_up_to(Tick::Game(last_tick)),
        None => reader.next_header(),
    }
}

fn write_report<Output: SubcommandOutput>(
    format: OutputFormat,
    report: &SubcommandReport<Output>,
) -> Result<ExitStatus, InspectError> {
    output::write_output(format, report.game_version, &report.output)?;
    Ok(report.exit_status)
}

fn schema_of<Output: JsonSchema>() -> Option<Value> {
    serde_json::to_value(schemars::schema_for!(Output)).ok()
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn subcommand_kinds_match_the_clap_subcommands() {
        let clap_names: Vec<String> = Cli::command()
            .get_subcommands()
            .map(|subcommand| subcommand.get_name().to_owned())
            .collect();
        let kind_names: Vec<&str> = SubcommandKind::ALL
            .into_iter()
            .map(SubcommandKind::name)
            .collect();
        assert_eq!(clap_names, kind_names);
    }
}
