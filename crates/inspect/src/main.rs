mod cli;
mod commands_command;
mod corpus_command;
mod describe_command;
mod entities_command;
mod error;
mod events_command;
mod header_command;
mod messages_command;
mod output;
mod string_tables_command;
mod subcommand;

use std::ffi::OsString;
use std::io::IsTerminal;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{Parser, ValueEnum};

use crate::cli::{Cli, OutputFormat};
use crate::error::{ErrorCode, ExitStatus, InspectError};

fn main() -> ExitCode {
    let should_use_colour = std::io::stderr().is_terminal()
        && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty());
    tracing_subscriber::fmt()
        .with_ansi(should_use_colour)
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::WARN)
        .try_init()
        .ok();

    let arguments: Vec<OsString> = std::env::args_os().collect();
    let cli = match Cli::try_parse_from(&arguments) {
        Ok(cli) => cli,
        Err(parse_error) => return report_parse_error(&parse_error, requested_format(&arguments)),
    };
    let exit_status = subcommand::run(&cli).unwrap_or_else(|error| {
        output::write_error(cli.format, &error);
        error.exit_status()
    });
    exit_status.into()
}

fn report_parse_error(parse_error: &clap::Error, format: OutputFormat) -> ExitCode {
    let is_help_or_version = matches!(
        parse_error.kind(),
        ErrorKind::DisplayHelp
            | ErrorKind::DisplayVersion
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
    );
    if is_help_or_version || format == OutputFormat::Human {
        parse_error.print().ok();
        let status = if parse_error.use_stderr() {
            ExitStatus::UsageError
        } else {
            ExitStatus::Success
        };
        return ExitCode::from(status.code());
    }
    let message = parse_error.render().to_string().trim().to_owned();
    let usage_error = InspectError::new(ErrorCode::InvalidUsage, message);
    output::write_error(format, &usage_error);
    usage_error.exit_status().into()
}

fn requested_format(arguments: &[OsString]) -> OutputFormat {
    let mut format = OutputFormat::Human;
    let mut words = arguments.iter().skip(1).peekable();
    while let Some(word) = words.next() {
        if word == "--" {
            break;
        }
        let value = if word == "--format" {
            words.peek().and_then(|value| value.to_str())
        } else {
            word.to_str()
                .and_then(|word| word.strip_prefix("--format="))
        };
        if let Some(value) = value
            && let Ok(requested) = OutputFormat::from_str(value, false)
        {
            format = requested;
        }
    }
    format
}
