use clap::Args;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use soular_demo::Demo;
use soular_demo::events::{Event, LegacyKey, LegacyValue, MessageSelection, TimedEvent};
use soular_demo::protos::{Message, with_proto_set};

use crate::cli::{DemoArguments, PageArguments};
use crate::error::InspectError;
use crate::output::{
    EMPTY_CELL, Page, PageCollector, TextTable, game_tick, output_unwritable, tick_text,
};
use crate::subcommand::{SubcommandKind, SubcommandOutput, SubcommandReport};

const POST_MATCH_DETAILS_TYPE_NAME: &str = "CCitadelUserMsg_PostMatchDetails";

const DEFAULT_TYPE_NAMES: [&str; 8] = [
    "CSVCMsg_ServerInfo",
    "CCitadelUserMsg_ChatMsg",
    "CCitadelUserMessage_Damage",
    "CCitadelUserMsg_HeroKilled",
    "CCitadelUserMsg_CurrencyChanged",
    "CCitadelUserMessage_ItemPurchaseNotification",
    POST_MATCH_DETAILS_TYPE_NAME,
    "CMsgSource1LegacyGameEvent",
];

#[derive(Debug, Args)]
pub(crate) struct EventsArguments {
    #[command(flatten)]
    pub(crate) demo: DemoArguments,
    #[arg(
        long = "type-name",
        id = "type_name",
        value_name = "TYPE_NAME",
        value_delimiter = ',',
        help = "Message types to show, by Valve's names, comma separated, such as CCitadelUserMsg_HeroKilled. Default: server info, chat, damage, hero kills, currency changes, item purchases, post-match details and legacy game events"
    )]
    pub(crate) type_names: Vec<String>,
    #[command(flatten)]
    pub(crate) page: PageArguments,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EventsOutput {
    type_names: Vec<&'static str>,
    #[serde(flatten)]
    events: Page<EventOutput>,
}

impl SubcommandOutput for EventsOutput {
    const KIND: SubcommandKind = SubcommandKind::Events;

    fn render_human(&self) -> String {
        let mut lines = vec![
            format!(
                "messages of types {}: {}",
                self.type_names.join(", "),
                self.events.summary_text()
            ),
            String::new(),
        ];
        let mut table = TextTable::new(vec!["TICK", "MESSAGE ID", "TYPE NAME", "FIELDS"]);
        for event in &self.events.items {
            table.push_row(vec![
                tick_text(event.tick),
                event.message_id.to_string(),
                event.type_name.to_owned(),
                if event.fields.is_null() {
                    EMPTY_CELL.to_owned()
                } else {
                    event.fields.to_string()
                },
            ]);
        }
        lines.push(table.render());
        lines.join("\n")
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(
    description = "One message: its source wire id, Valve's type name and its protobuf fields.\nLegacy game events have `name`, `event_id` and `keys` instead, with the names from\nthe demo's event list. A post-match details message has its bytes decoded into\n`match_details` (a `CMsgMatchMetaDataContents`), `null` when they do not decode."
)]
struct EventOutput {
    tick: Option<u32>,
    message_id: u32,
    type_name: &'static str,
    fields: Value,
}

impl TryFrom<TimedEvent> for EventOutput {
    type Error = serde_json::Error;

    fn try_from(timed_event: TimedEvent) -> Result<Self, Self::Error> {
        let type_name = timed_event.event.type_name();
        let message_id = timed_event.event.message_id();
        let fields = match timed_event.event {
            Event::Message { message, .. }
                if message.type_name() == POST_MATCH_DETAILS_TYPE_NAME =>
            {
                post_match_details_fields(message)?
            }
            Event::Message { message, .. } => serde_json::to_value(&message)?,
            Event::LegacyGameEvent(legacy_event) => serde_json::json!({
                "name": legacy_event.name,
                "event_id": legacy_event.event_id.map(|event_id| event_id.0),
                "keys": legacy_event.keys.into_iter().map(legacy_key_value).collect::<Vec<_>>(),
            }),
        };
        Ok(Self {
            tick: game_tick(timed_event.tick),
            message_id: message_id.0,
            type_name,
            fields,
        })
    }
}

pub(crate) fn run(
    arguments: &EventsArguments,
) -> Result<SubcommandReport<EventsOutput>, InspectError> {
    let requested_type_names: Vec<&str> = if arguments.type_names.is_empty() {
        DEFAULT_TYPE_NAMES.to_vec()
    } else {
        arguments.type_names.iter().map(String::as_str).collect()
    };
    let selection = MessageSelection::new(requested_type_names)?;
    let type_names = selection.type_names().to_vec();
    let demo = Demo::open(&arguments.demo.path)?;
    let game_version = demo.info().game_version;
    let mut reader = demo.into_event_reader(selection);
    let mut events = PageCollector::new(arguments.page);
    while let Some(timed_event) = reader.next_event()? {
        events
            .try_offer(|| EventOutput::try_from(timed_event))
            .map_err(|error| output_unwritable(&error))?;
    }
    let subcommand_output = EventsOutput {
        type_names,
        events: events.finish(),
    };
    Ok(SubcommandReport::success(
        Some(game_version),
        subcommand_output,
    ))
}

fn post_match_details_fields(message: Message) -> Result<Value, serde_json::Error> {
    with_proto_set!(message.proto_set(), protos => {
        let Ok(protos::Message::CCitadelUserMsgPostMatchDetails(details)) =
            protos::Message::try_from(message)
        else {
            return Ok(Value::Null);
        };
        let match_details = protos::decode_match_details(&details)
            .ok()
            .map(serde_json::to_value)
            .transpose()?;
        Ok(serde_json::json!({ "match_details": match_details }))
    })
}

fn legacy_key_value(key: LegacyKey) -> Value {
    let (key_type, value) = match key.value {
        LegacyValue::String(text) => ("string", Value::from(text)),
        LegacyValue::Float(number) => ("float", Value::from(number)),
        LegacyValue::Long(number) => ("long", Value::from(number)),
        LegacyValue::Short(number) => ("short", Value::from(number)),
        LegacyValue::Byte(number) => ("byte", Value::from(number)),
        LegacyValue::Bool(flag) => ("bool", Value::from(flag)),
        LegacyValue::Uint64(number) => ("uint64", Value::from(number)),
        LegacyValue::EntityHandle(handle) => ("entity_handle", Value::from(handle.0)),
        LegacyValue::PlayerSlot(slot) => ("player_slot", Value::from(slot.map(|slot| slot.0))),
        LegacyValue::Unknown { type_code } => ("unknown", Value::from(type_code)),
    };
    serde_json::json!({ "name": key.name, "key_type": key_type, "value": value })
}
