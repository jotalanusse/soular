use std::collections::BTreeMap;

use clap::{Args, ValueEnum};
use schemars::JsonSchema;
use serde::Serialize;
use soular_demo::ids::{EntityIndex, GameTick, PlayerSlot, Tick};
use soular_demo::tables::{
    ModifierChange, Player, RowChange, RowChangeKind, StringTableError, StringTableOptions,
    StringTables,
};
use soular_demo::{Demo, DemoError};

use crate::cli::{DemoArguments, PageArguments, ViewFlag, check_view_flags, parse_game_tick};
use crate::error::{ErrorCode, InspectError};
use crate::output::{Page, PageCollector, TextTable, cell_or_dash, game_tick, tick_text, yes_no};
use crate::subcommand::{SubcommandKind, SubcommandOutput, SubcommandReport, next_header_up_to};

pub(crate) const VIEW_FLAGS: [ViewFlag<StringTablesArguments, StringTablesView>; 1] = [ViewFlag {
    flag: "--table",
    is_given: |arguments| arguments.table_name.is_some(),
    used_by: &[StringTablesView::Rows, StringTablesView::Changes],
    required_by: &[StringTablesView::Rows],
}];

#[derive(Debug, Args)]
pub(crate) struct StringTablesArguments {
    #[command(flatten)]
    pub(crate) demo: DemoArguments,
    #[arg(long, value_enum, default_value_t = StringTablesView::Summary, help = "What to show")]
    pub(crate) view: StringTablesView,
    #[arg(
        long = "table",
        id = "table",
        value_name = "TABLE",
        help = "Only this table, such as userinfo. Required by --view rows; filters --view changes"
    )]
    pub(crate) table_name: Option<String>,
    #[arg(
        long = "tick",
        id = "tick",
        value_name = "TICK",
        value_parser = parse_game_tick,
        help = "Read up to the end of this game tick, included. Default: the whole demo"
    )]
    pub(crate) last_tick: Option<GameTick>,
    #[command(flatten)]
    pub(crate) page: PageArguments,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum StringTablesView {
    #[value(help = "Every table with its row and write counts, and the number of players")]
    Summary,
    #[value(help = "Rows of the table named by --table")]
    Rows,
    #[value(help = "Every row write, with the previous and new value sizes")]
    Changes,
    #[value(help = "Last player seen in each userinfo slot, with their last known details")]
    Players,
    #[value(help = "Every modifier applied, refreshed or removed")]
    Modifiers,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct StringTablesOutput {
    last_tick: Option<u32>,
    #[serde(flatten)]
    view: StringTablesViewOutput,
}

impl SubcommandOutput for StringTablesOutput {
    const KIND: SubcommandKind = SubcommandKind::StringTables;

    fn render_human(&self) -> String {
        let tick = tick_text(self.last_tick);
        match &self.view {
            StringTablesViewOutput::Summary {
                row_change_count,
                seen_slot_count,
                tables,
            } => format!(
                "{} string tables at {tick}, {row_change_count} row changes, {seen_slot_count} player slots seen, {}\n\n{}",
                tables.total_matching,
                tables.summary_text(),
                render_summary(&tables.items)
            ),
            StringTablesViewOutput::Rows { table_name, rows } => format!(
                "{table_name}: {} rows at {tick}, {}\n\n{}",
                rows.total_matching,
                rows.summary_text(),
                render_rows(&rows.items)
            ),
            StringTablesViewOutput::Changes { changes, .. } => format!(
                "{} row changes at {tick}, {}\n\n{}",
                changes.total_matching,
                changes.summary_text(),
                render_changes(&changes.items)
            ),
            StringTablesViewOutput::Players { players } => format!(
                "{} players seen at {tick}, {}\n\n{}",
                players.total_matching,
                players.summary_text(),
                render_players(&players.items)
            ),
            StringTablesViewOutput::Modifiers { changes } => format!(
                "{} modifier changes at {tick}, {}\n\n{}",
                changes.total_matching,
                changes.summary_text(),
                render_modifiers(&changes.items)
            ),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "view", rename_all = "snake_case")]
enum StringTablesViewOutput {
    Summary {
        row_change_count: u64,
        seen_slot_count: usize,
        #[serde(flatten)]
        tables: Page<TableSummaryOutput>,
    },
    Rows {
        table_name: String,
        #[serde(flatten)]
        rows: Page<RowOutput>,
    },
    Changes {
        table_name: Option<String>,
        #[serde(flatten)]
        changes: Page<RowChangeOutput>,
    },
    Players {
        #[serde(flatten)]
        players: Page<PlayerOutput>,
    },
    Modifiers {
        #[serde(flatten)]
        changes: Page<ModifierChangeOutput>,
    },
}

#[derive(Debug, Default, Serialize, JsonSchema)]
struct TableSummaryOutput {
    table_id: u32,
    table_name: String,
    row_count: usize,
    message_count: u64,
    created_row_count: u64,
    updated_row_count: u64,
    total_value_size_bytes: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RowOutput {
    row_index: u32,
    key: Option<String>,
    value_size_bytes: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RowChangeOutput {
    tick: Option<u32>,
    table_name: String,
    row_index: u32,
    change_kind: &'static str,
    key: Option<String>,
    previous_key: Option<String>,
    value_size_bytes: Option<usize>,
    previous_value_size_bytes: Option<usize>,
    is_unchanged: bool,
}

impl RowChangeOutput {
    fn new(change: &RowChange, table_name: String, tick: Tick) -> Self {
        let previous = change.previous.as_ref();
        Self {
            tick: game_tick(tick),
            table_name,
            row_index: change.row_index.0,
            change_kind: change.kind().as_str(),
            key: change.current.key().map(str::to_owned),
            previous_key: previous.and_then(|row| row.key()).map(str::to_owned),
            value_size_bytes: change.current.value().map(<[u8]>::len),
            previous_value_size_bytes: previous.and_then(|row| row.value()).map(<[u8]>::len),
            is_unchanged: change.is_unchanged(),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct PlayerOutput {
    player_slot: u32,
    name: String,
    steam_id: Option<u64>,
    account_id: Option<u32>,
    user_id: Option<i32>,
    is_bot: bool,
    is_source_tv: bool,
    is_present_at_last_tick: bool,
}

impl PlayerOutput {
    fn new(player: &Player, present_players: &[Player]) -> Self {
        Self {
            player_slot: player.player_slot.0,
            name: player.name.clone(),
            steam_id: player.steam_id.map(|steam_id| steam_id.0),
            account_id: player.steam_id.map(|steam_id| steam_id.account_id().0),
            user_id: player.user_id.map(|user_id| user_id.0),
            is_bot: player.is_bot,
            is_source_tv: player.is_source_tv,
            is_present_at_last_tick: present_players
                .iter()
                .any(|present_player| present_player.player_slot == player.player_slot),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct ModifierChangeOutput {
    tick: Option<u32>,
    change_kind: &'static str,
    row_index: u32,
    serial_number: u32,
    parent_entity_index: Option<u32>,
    caster_entity_index: Option<u32>,
    subclass: u32,
    ability_subclass: u32,
    stack_count: i32,
    duration_seconds: Option<f32>,
    creation_game_time_seconds: f32,
}

impl ModifierChangeOutput {
    fn new(change: &ModifierChange, tick: Tick) -> Self {
        let modifier = &change.modifier;
        Self {
            tick: game_tick(tick),
            change_kind: change.kind.as_str(),
            row_index: modifier.row_index.0,
            serial_number: modifier.modifier_serial_number,
            parent_entity_index: modifier.parent.entity_index().map(EntityIndex::as_u32),
            caster_entity_index: modifier.caster.entity_index().map(EntityIndex::as_u32),
            subclass: modifier.subclass.0,
            ability_subclass: modifier.ability_subclass.0,
            stack_count: modifier.stack_count,
            duration_seconds: modifier.duration_seconds,
            creation_game_time_seconds: modifier.creation_game_time_seconds,
        }
    }
}

#[derive(Debug, Default)]
struct TableCounts {
    message_count: u64,
    created_row_count: u64,
    updated_row_count: u64,
}

struct StringTablesCollector<'arguments> {
    arguments: &'arguments StringTablesArguments,
    table_counts: BTreeMap<u32, TableCounts>,
    players: BTreeMap<PlayerSlot, Player>,
    changes: PageCollector<RowChangeOutput>,
    modifier_changes: PageCollector<ModifierChangeOutput>,
}

impl<'arguments> StringTablesCollector<'arguments> {
    fn new(arguments: &'arguments StringTablesArguments) -> Self {
        Self {
            arguments,
            table_counts: BTreeMap::new(),
            players: BTreeMap::new(),
            changes: PageCollector::new(arguments.page),
            modifier_changes: PageCollector::new(arguments.page),
        }
    }

    fn collect(
        &mut self,
        tables: &StringTables,
        row_changes: &[RowChange],
        tick: Tick,
    ) -> Result<(), StringTableError> {
        let mut written_tables = Vec::new();
        for change in row_changes {
            let counts = self.table_counts.entry(change.table_id.0).or_default();
            match change.kind() {
                RowChangeKind::Created => counts.created_row_count += 1,
                RowChangeKind::Updated => counts.updated_row_count += 1,
            }
            if !written_tables.contains(&change.table_id) {
                written_tables.push(change.table_id);
                counts.message_count += 1;
            }
            let table_name = tables
                .table(change.table_id)
                .map(|table| table.name().to_owned());
            if self.arguments.view == StringTablesView::Changes
                && self
                    .arguments
                    .table_name
                    .as_ref()
                    .is_none_or(|wanted_table| Some(wanted_table) == table_name.as_ref())
            {
                self.changes
                    .offer(|| RowChangeOutput::new(change, table_name.unwrap_or_default(), tick));
            }
        }
        if matches!(
            self.arguments.view,
            StringTablesView::Summary | StringTablesView::Players
        ) {
            for player in tables.player_changes(row_changes)? {
                self.players.insert(player.player_slot, player);
            }
        }
        if self.arguments.view == StringTablesView::Modifiers {
            for modifier_change in tables.modifier_changes(row_changes)? {
                self.modifier_changes
                    .offer(|| ModifierChangeOutput::new(&modifier_change, tick));
            }
        }
        Ok(())
    }

    fn finish(
        self,
        tables: &StringTables,
        last_read_tick: Tick,
    ) -> Result<StringTablesViewOutput, InspectError> {
        let arguments = self.arguments;
        Ok(match arguments.view {
            StringTablesView::Summary => StringTablesViewOutput::Summary {
                row_change_count: self
                    .table_counts
                    .values()
                    .map(|counts| counts.created_row_count + counts.updated_row_count)
                    .sum(),
                seen_slot_count: self.players.len(),
                tables: Page::from_items(
                    tables.iter().map(|table| {
                        let counts = self.table_counts.get(&table.id().0);
                        TableSummaryOutput {
                            table_id: table.id().0,
                            table_name: table.name().to_owned(),
                            row_count: table.rows().len(),
                            message_count: counts.map_or(0, |counts| counts.message_count),
                            created_row_count: counts.map_or(0, |counts| counts.created_row_count),
                            updated_row_count: counts.map_or(0, |counts| counts.updated_row_count),
                            total_value_size_bytes: table
                                .rows()
                                .iter()
                                .filter_map(|row| row.value().map(<[u8]>::len))
                                .sum(),
                        }
                    }),
                    arguments.page,
                ),
            },
            StringTablesView::Rows => {
                let table_name = arguments.table_name.clone().unwrap_or_default();
                let table = tables
                    .table_by_name(&table_name)
                    .ok_or_else(|| unknown_table(&table_name))?;
                let mut rows = PageCollector::new(arguments.page);
                for (row_index, row) in table.indexed_rows() {
                    rows.offer(|| RowOutput {
                        row_index: row_index.0,
                        key: row.key().map(str::to_owned),
                        value_size_bytes: row.value().map(<[u8]>::len),
                    });
                }
                StringTablesViewOutput::Rows {
                    table_name,
                    rows: rows.finish(),
                }
            }
            StringTablesView::Changes => StringTablesViewOutput::Changes {
                table_name: arguments.table_name.clone(),
                changes: self.changes.finish(),
            },
            StringTablesView::Players => {
                let present_players =
                    tables.players().map_err(|source| DemoError::StringTable {
                        tick: last_read_tick,
                        source,
                    })?;
                StringTablesViewOutput::Players {
                    players: Page::from_items(
                        self.players
                            .values()
                            .map(|player| PlayerOutput::new(player, &present_players)),
                        arguments.page,
                    ),
                }
            }
            StringTablesView::Modifiers => StringTablesViewOutput::Modifiers {
                changes: self.modifier_changes.finish(),
            },
        })
    }
}

pub(crate) fn run(
    arguments: &StringTablesArguments,
) -> Result<SubcommandReport<StringTablesOutput>, InspectError> {
    check_view_flags(arguments, &arguments.view, &VIEW_FLAGS)?;
    let demo = Demo::open(&arguments.demo.path)?;
    let game_version = demo.info().game_version;
    let mut reader = demo.into_string_table_reader(StringTableOptions::default());
    let mut collector = StringTablesCollector::new(arguments);
    let mut last_read_tick = Tick::Signon;
    let mut is_table_name_checked = false;
    while let Some(header) = next_header_up_to(&mut reader, arguments.last_tick)? {
        last_read_tick = header.tick;
        if !is_table_name_checked && header.tick.game_tick().is_some() {
            check_table_name(reader.string_tables(), arguments)?;
            is_table_name_checked = true;
        }
        if reader.row_changes().is_empty() {
            continue;
        }
        collector
            .collect(reader.string_tables(), reader.row_changes(), header.tick)
            .map_err(|source| DemoError::StringTable {
                tick: header.tick,
                source,
            })?;
    }
    if !is_table_name_checked {
        check_table_name(reader.string_tables(), arguments)?;
    }
    let subcommand_output = StringTablesOutput {
        last_tick: game_tick(last_read_tick),
        view: collector.finish(reader.string_tables(), last_read_tick)?,
    };
    Ok(SubcommandReport::success(
        Some(game_version),
        subcommand_output,
    ))
}

fn check_table_name(
    tables: &StringTables,
    arguments: &StringTablesArguments,
) -> Result<(), InspectError> {
    match &arguments.table_name {
        Some(table_name) if tables.table_by_name(table_name).is_none() => {
            Err(unknown_table(table_name))
        }
        _ => Ok(()),
    }
}

fn unknown_table(table_name: &str) -> InspectError {
    InspectError::new(
        ErrorCode::UnknownTable,
        format!("the demo has no string table named {table_name}"),
    )
}

fn render_summary(tables: &[TableSummaryOutput]) -> String {
    let mut table = TextTable::new(vec![
        "ID",
        "NAME",
        "ROWS",
        "MESSAGES",
        "CREATED",
        "UPDATED",
        "VALUE BYTES",
    ]);
    for summary in tables {
        table.push_row(vec![
            summary.table_id.to_string(),
            summary.table_name.clone(),
            summary.row_count.to_string(),
            summary.message_count.to_string(),
            summary.created_row_count.to_string(),
            summary.updated_row_count.to_string(),
            summary.total_value_size_bytes.to_string(),
        ]);
    }
    table.render()
}

fn render_rows(rows: &[RowOutput]) -> String {
    let mut table = TextTable::new(vec!["ROW", "KEY", "VALUE BYTES"]);
    for row in rows {
        table.push_row(vec![
            row.row_index.to_string(),
            cell_or_dash(row.key.as_ref()),
            cell_or_dash(row.value_size_bytes),
        ]);
    }
    table.render()
}

fn render_changes(changes: &[RowChangeOutput]) -> String {
    let mut table = TextTable::new(vec![
        "TICK",
        "TABLE",
        "ROW",
        "CHANGE",
        "KEY",
        "BYTES BEFORE",
        "BYTES AFTER",
    ]);
    for change in changes {
        table.push_row(vec![
            tick_text(change.tick),
            change.table_name.clone(),
            change.row_index.to_string(),
            change.change_kind.to_owned(),
            cell_or_dash(change.key.as_ref()),
            cell_or_dash(change.previous_value_size_bytes),
            cell_or_dash(change.value_size_bytes),
        ]);
    }
    table.render()
}

fn render_players(players: &[PlayerOutput]) -> String {
    let mut table = TextTable::new(vec![
        "SLOT",
        "NAME",
        "ACCOUNT",
        "USER ID",
        "BOT",
        "SOURCE TV",
        "PRESENT",
    ]);
    for player in players {
        table.push_row(vec![
            player.player_slot.to_string(),
            player.name.clone(),
            cell_or_dash(player.account_id),
            cell_or_dash(player.user_id),
            yes_no(player.is_bot),
            yes_no(player.is_source_tv),
            yes_no(player.is_present_at_last_tick),
        ]);
    }
    table.render()
}

fn render_modifiers(changes: &[ModifierChangeOutput]) -> String {
    let mut table = TextTable::new(vec![
        "TICK", "CHANGE", "ROW", "SERIAL", "PARENT", "CASTER", "SUBCLASS", "STACKS", "DURATION",
    ]);
    for change in changes {
        table.push_row(vec![
            tick_text(change.tick),
            change.change_kind.to_owned(),
            change.row_index.to_string(),
            change.serial_number.to_string(),
            cell_or_dash(change.parent_entity_index),
            cell_or_dash(change.caster_entity_index),
            change.subclass.to_string(),
            change.stack_count.to_string(),
            cell_or_dash(change.duration_seconds),
        ]);
    }
    table.render()
}
