use std::num::ParseIntError;
use std::path::PathBuf;

use clap::{Args, Parser, ValueEnum};
use soular_demo::ids::{EntityIndex, GameTick};

use crate::error::{ErrorCode, InspectError};
use crate::subcommand::Subcommand;

#[derive(Debug, Parser)]
#[command(
    name = "soular-inspect",
    version,
    subcommand_value_name = "SUBCOMMAND",
    subcommand_help_heading = "Subcommands",
    about = "Inspect Deadlock demo files",
    long_about = "Inspect Deadlock demo files. Data goes to stdout, logs to stderr. Use --format json for machine-readable output and `soular-inspect describe` for a full description of every subcommand."
)]
pub(crate) struct Cli {
    #[arg(long, value_enum, default_value_t = OutputFormat::Human, global = true, help = "Output format: human tables, one JSON document, or one JSON object per item and then one summary object (ndjson)")]
    pub(crate) format: OutputFormat,

    #[command(subcommand)]
    pub(crate) subcommand: Subcommand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum OutputFormat {
    Human,
    Json,
    Ndjson,
}

#[derive(Debug, Args)]
pub(crate) struct DemoArguments {
    #[arg(
        id = "demo",
        value_name = "DEMO",
        help = "Demo file (.dem or .dem.zst) to read"
    )]
    pub(crate) path: PathBuf,
}

#[derive(Debug, Clone, Copy, Args)]
pub(crate) struct PageArguments {
    #[arg(
        long,
        default_value_t = 100,
        help = "Show at most this many items; 0 prints only the counts"
    )]
    pub(crate) limit: usize,
    #[arg(
        long,
        default_value_t = 0,
        help = "Number of matching items to skip before showing"
    )]
    pub(crate) offset: usize,
}

pub(crate) struct ViewFlag<Arguments, View: 'static> {
    pub(crate) flag: &'static str,
    pub(crate) is_given: fn(&Arguments) -> bool,
    pub(crate) used_by: &'static [View],
    pub(crate) required_by: &'static [View],
}

pub(crate) fn parse_game_tick(text: &str) -> Result<GameTick, ParseIntError> {
    text.parse().map(GameTick)
}

pub(crate) fn parse_entity_index(text: &str) -> Result<EntityIndex, String> {
    let raw: u32 = text
        .parse()
        .map_err(|error: ParseIntError| error.to_string())?;
    EntityIndex::new(raw).ok_or_else(|| {
        format!(
            "{raw} is not an entity index, which is below {}",
            EntityIndex::COUNT
        )
    })
}

pub(crate) fn check_view_flags<Arguments, View: ValueEnum + PartialEq>(
    arguments: &Arguments,
    view: &View,
    flags: &[ViewFlag<Arguments, View>],
) -> Result<(), InspectError> {
    for flag in flags {
        let message = if (flag.is_given)(arguments) {
            if flag.used_by.contains(view) {
                continue;
            }
            let view_names: Vec<String> = flag.used_by.iter().map(view_name).collect();
            format!(
                "{} is not used by --view {}, only by --view {}",
                flag.flag,
                view_name(view),
                view_names.join(", ")
            )
        } else if flag.required_by.contains(view) {
            format!("--view {} requires {}", view_name(view), flag.flag)
        } else {
            continue;
        };
        return Err(InspectError::new(ErrorCode::InvalidUsage, message));
    }
    Ok(())
}

pub(crate) fn views_requiring<Arguments, View: ValueEnum>(
    flags: &[ViewFlag<Arguments, View>],
    flag: &str,
) -> Vec<String> {
    flags
        .iter()
        .filter(|view_flag| view_flag.flag == flag)
        .flat_map(|view_flag| view_flag.required_by.iter().map(view_name))
        .collect()
}

fn view_name<View: ValueEnum>(view: &View) -> String {
    view.to_possible_value()
        .map_or_default(|value| value.get_name().to_owned())
}
