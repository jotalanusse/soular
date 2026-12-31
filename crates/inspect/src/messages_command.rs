use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;
use soular_demo::Demo;
use soular_demo::ids::MessageId;

use crate::cli::DemoArguments;
use crate::error::InspectError;
use crate::output::{TextTable, cell_or_dash};
use crate::subcommand::{SubcommandKind, SubcommandOutput, SubcommandReport};

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct MessagesOutput {
    message_count: u64,
    total_size_bytes: u64,
    distinct_message_id_count: usize,
    unknown_message_ids: Vec<u32>,
    messages: Vec<MessageCountOutput>,
}

impl SubcommandOutput for MessagesOutput {
    const KIND: SubcommandKind = SubcommandKind::Messages;

    fn render_human(&self) -> String {
        let mut lines = vec![
            format!(
                "{} messages, {} bytes, {} distinct ids, {} unknown",
                self.message_count,
                self.total_size_bytes,
                self.distinct_message_id_count,
                self.unknown_message_ids.len()
            ),
            String::new(),
        ];
        let mut table = TextTable::new(vec!["ID", "NAME", "FAMILY", "COUNT", "BYTES"]);
        for message in &self.messages {
            table.push_row(vec![
                message.message_id.to_string(),
                cell_or_dash(message.value_name),
                cell_or_dash(message.family),
                message.message_count.to_string(),
                message.size_bytes.to_string(),
            ]);
        }
        lines.push(table.render());
        lines.join("\n")
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct MessageCountOutput {
    message_id: u32,
    value_name: Option<&'static str>,
    family: Option<&'static str>,
    type_name: Option<&'static str>,
    message_count: u64,
    size_bytes: u64,
}

#[derive(Debug, Default)]
struct Totals {
    message_count: u64,
    size_bytes: u64,
}

pub(crate) fn run(
    arguments: &DemoArguments,
) -> Result<SubcommandReport<MessagesOutput>, InspectError> {
    let demo = Demo::open(&arguments.path)?;
    let game_version = demo.info().game_version;
    let proto_set = demo.info().proto_set;
    let mut reader = demo.into_message_reader();
    let mut totals: BTreeMap<MessageId, Totals> = BTreeMap::new();
    while let Some(header) = reader.next_header()? {
        let message_totals = totals.entry(header.message_id).or_default();
        message_totals.message_count += 1;
        message_totals.size_bytes += header.size_bytes as u64;
    }
    let messages: Vec<MessageCountOutput> = totals
        .into_iter()
        .map(|(message_id, id_totals)| {
            let description = proto_set.describe_message(message_id);
            MessageCountOutput {
                message_id: message_id.0,
                value_name: description.map(|description| description.value_name),
                family: description.map(|description| description.family.as_str()),
                type_name: description.and_then(|description| description.type_name),
                message_count: id_totals.message_count,
                size_bytes: id_totals.size_bytes,
            }
        })
        .collect();
    let subcommand_output = MessagesOutput {
        message_count: messages.iter().map(|message| message.message_count).sum(),
        total_size_bytes: messages.iter().map(|message| message.size_bytes).sum(),
        distinct_message_id_count: messages.len(),
        unknown_message_ids: messages
            .iter()
            .filter(|message| message.value_name.is_none())
            .map(|message| message.message_id)
            .collect(),
        messages,
    };
    Ok(SubcommandReport::success(
        Some(game_version),
        subcommand_output,
    ))
}
