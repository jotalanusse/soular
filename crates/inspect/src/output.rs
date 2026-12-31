use std::convert::Infallible;
use std::io::{BufWriter, ErrorKind, Write};

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;
use soular_demo::ids::{GameTick, GameVersion, Tick};

use crate::cli::{OutputFormat, PageArguments};
use crate::error::{ErrorCode, InspectError};
use crate::subcommand::SubcommandOutput;

pub(crate) const SOULAR_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const EMPTY_CELL: &str = "-";
const COLUMN_GAP_CHARACTERS: usize = 2;

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct Page<Item> {
    pub(crate) offset: usize,
    pub(crate) limit: usize,
    pub(crate) returned: usize,
    pub(crate) total_matching: usize,
    pub(crate) items: Vec<Item>,
}

impl<Item> Page<Item> {
    pub(crate) fn from_items(
        items: impl IntoIterator<Item = Item>,
        arguments: PageArguments,
    ) -> Self {
        let mut collector = PageCollector::new(arguments);
        for item in items {
            collector.offer(|| item);
        }
        collector.finish()
    }

    pub(crate) fn summary_text(&self) -> String {
        format!(
            "showing {} of {} from offset {}",
            self.returned, self.total_matching, self.offset
        )
    }
}

#[derive(Debug)]
pub(crate) struct PageCollector<Item> {
    arguments: PageArguments,
    total_matching: usize,
    items: Vec<Item>,
}

impl<Item> PageCollector<Item> {
    pub(crate) fn new(arguments: PageArguments) -> Self {
        Self {
            arguments,
            total_matching: 0,
            items: Vec::new(),
        }
    }

    pub(crate) fn offer(&mut self, build: impl FnOnce() -> Item) {
        let Ok(()) = self.try_offer(|| Ok::<_, Infallible>(build()));
    }

    pub(crate) fn try_offer<Error>(
        &mut self,
        build: impl FnOnce() -> Result<Item, Error>,
    ) -> Result<(), Error> {
        let position = self.total_matching;
        self.total_matching = self.total_matching.saturating_add(1);
        if position >= self.arguments.offset && self.items.len() < self.arguments.limit {
            self.items.push(build()?);
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Page<Item> {
        Page {
            offset: self.arguments.offset,
            limit: self.arguments.limit,
            returned: self.items.len(),
            total_matching: self.total_matching,
            items: self.items,
        }
    }
}

#[derive(Debug)]
pub(crate) struct TextTable {
    headers: Vec<&'static str>,
    rows: Vec<Vec<String>>,
}

impl TextTable {
    pub(crate) fn new(headers: Vec<&'static str>) -> Self {
        Self {
            headers,
            rows: Vec::new(),
        }
    }

    pub(crate) fn push_row(&mut self, row: Vec<String>) {
        self.rows.push(row);
    }

    pub(crate) fn render(&self) -> String {
        let column_widths: Vec<usize> = self
            .headers
            .iter()
            .enumerate()
            .map(|(column_index, header)| {
                self.rows
                    .iter()
                    .filter_map(|row| row.get(column_index))
                    .map(String::as_str)
                    .chain(std::iter::once(*header))
                    .map(|cell| cell.chars().count())
                    .max()
                    .unwrap_or_default()
            })
            .collect();
        let header_cells: Vec<String> = self
            .headers
            .iter()
            .map(|header| (*header).to_owned())
            .collect();
        std::iter::once(&header_cells)
            .chain(self.rows.iter())
            .map(|row| render_row(row, &column_widths))
            .collect()
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Envelope<'data, Data: Serialize> {
    subcommand: &'static str,
    soular_version: &'static str,
    game_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    record: Option<Record>,
    data: &'data Data,
}

impl<'data, Data: Serialize> Envelope<'data, Data> {
    pub(crate) fn new(
        subcommand: &'static str,
        game_version: Option<GameVersion>,
        record: Option<Record>,
        data: &'data Data,
    ) -> Self {
        Self {
            subcommand,
            soular_version: SOULAR_VERSION,
            game_version: game_version.map(|version| version.0),
            record,
            data,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Record {
    Item,
    Summary,
}

#[derive(Debug, Serialize)]
pub(crate) struct ErrorEnvelope<'error> {
    pub(crate) error: &'error InspectError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JsonLayout {
    Pretty,
    Compact,
}

pub(crate) fn write_output<Output: SubcommandOutput>(
    format: OutputFormat,
    game_version: Option<GameVersion>,
    subcommand_output: &Output,
) -> Result<(), InspectError> {
    let subcommand = Output::KIND.name();
    match format {
        OutputFormat::Json => {
            let envelope = Envelope::new(subcommand, game_version, None, subcommand_output);
            let mut text = to_json(&envelope, JsonLayout::Pretty)?;
            text.push('\n');
            end_output(write_stdout(&text))
        }
        OutputFormat::Ndjson => {
            let mut summary: Value =
                serde_json::from_str(&to_json(subcommand_output, JsonLayout::Compact)?)
                    .map_err(|error| output_unwritable(&error))?;
            let items = Output::KIND
                .ndjson_item_field()
                .and_then(|field| summary.as_object_mut()?.remove(field));
            let items = match items {
                Some(Value::Array(items)) => items,
                _ => Vec::new(),
            };
            let lines = items
                .iter()
                .map(|item| (Record::Item, item))
                .chain(std::iter::once((Record::Summary, &summary)));
            let mut output = BufWriter::new(std::io::stdout().lock());
            let write_lines = || -> std::io::Result<()> {
                for (record, data) in lines {
                    let envelope = Envelope::new(subcommand, game_version, Some(record), data);
                    serde_json::to_writer(&mut output, &envelope)?;
                    output.write_all(b"\n")?;
                }
                output.flush()
            };
            end_output(write_lines())
        }
        OutputFormat::Human => end_output(write_stdout(&subcommand_output.render_human())),
    }
}

pub(crate) fn write_error(format: OutputFormat, error: &InspectError) {
    match format {
        OutputFormat::Json | OutputFormat::Ndjson => {
            let layout = if format == OutputFormat::Json {
                JsonLayout::Pretty
            } else {
                JsonLayout::Compact
            };
            let is_written = to_json(&ErrorEnvelope { error }, layout).is_ok_and(|mut text| {
                text.push('\n');
                write_stdout(&text).is_ok()
            });
            if !is_written {
                write_error_line(error);
            }
        }
        OutputFormat::Human => write_error_line(error),
    }
}

pub(crate) fn game_tick(tick: Tick) -> Option<u32> {
    tick.game_tick().map(|tick| tick.0)
}

pub(crate) fn tick_text(tick: Option<u32>) -> String {
    tick.map_or(Tick::Signon, |game_tick| Tick::Game(GameTick(game_tick)))
        .to_string()
}

pub(crate) fn cell_or_dash<Cell: ToString>(cell: Option<Cell>) -> String {
    cell.map_or_else(|| EMPTY_CELL.to_owned(), |cell| cell.to_string())
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "it formats the bool it is given"
)]
pub(crate) fn yes_no(value: bool) -> String {
    if value { "yes" } else { "no" }.to_owned()
}

pub(crate) fn output_unwritable(error: &impl std::error::Error) -> InspectError {
    InspectError::with_sources(ErrorCode::OutputUnwritable, error)
}

fn write_error_line(error: &InspectError) {
    let line = format!("error [{}]: {}\n", error.code.as_str(), error.message);
    std::io::stderr().lock().write_all(line.as_bytes()).ok();
}

fn to_json<Serialized: Serialize>(
    value: &Serialized,
    layout: JsonLayout,
) -> Result<String, InspectError> {
    let text = match layout {
        JsonLayout::Pretty => serde_json::to_string_pretty(value),
        JsonLayout::Compact => serde_json::to_string(value),
    };
    text.map_err(|error| output_unwritable(&error))
}

fn write_stdout(text: &str) -> std::io::Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
}

fn end_output(written: std::io::Result<()>) -> Result<(), InspectError> {
    match written {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(output_unwritable(&error)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn render_row(row: &[String], column_widths: &[usize]) -> String {
    let mut line = String::new();
    for (cell, width) in row.iter().zip(column_widths) {
        line.push_str(cell);
        let padding = width.saturating_sub(cell.chars().count()) + COLUMN_GAP_CHARACTERS;
        line.extend(std::iter::repeat_n(' ', padding));
    }
    line.truncate(line.trim_end().len());
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_wider_than_a_format_width_is_rendered_whole() {
        let wide_cell = "x".repeat(usize::from(u16::MAX) + 1);
        let mut table = TextTable::new(vec!["WIDE", "NEXT"]);
        table.push_row(vec![wide_cell.clone(), "y".to_owned()]);
        let rendered = table.render();
        let rows: Vec<&str> = rendered.lines().collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].find("NEXT"), Some(wide_cell.len() + 2));
        assert_eq!(rows[1], format!("{wide_cell}  y"));
    }

    #[test]
    fn a_cell_that_is_not_ascii_keeps_its_columns_aligned() {
        let mut table = TextTable::new(vec!["NAME", "NEXT"]);
        table.push_row(vec!["Ñandú Çé".to_owned(), "y".to_owned()]);
        table.push_row(vec!["plain".to_owned(), "z".to_owned()]);
        assert_eq!(table.render(), "NAME      NEXT\nÑandú Çé  y\nplain     z\n");
    }
}
