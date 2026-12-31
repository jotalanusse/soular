use std::collections::BTreeMap;

use clap::{Args, ValueEnum};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use soular_demo::entities::{
    ChangeView, Changes, ClassFilter, Entities, EntityOptions, EntityView, FieldKind, FieldValue,
    Schema, Serializer,
};
use soular_demo::ids::{EntityIndex, GameTick, Tick};
use soular_demo::{Demo, DemoError};

use crate::cli::{
    DemoArguments, PageArguments, ViewFlag, check_view_flags, parse_entity_index, parse_game_tick,
};
use crate::error::{ErrorCode, InspectError};
use crate::output::{Page, PageCollector, TextTable, cell_or_dash, game_tick, tick_text, yes_no};
use crate::subcommand::{SubcommandKind, SubcommandOutput, SubcommandReport, next_header_up_to};

const MAX_NESTED_FIELD_DEPTH: usize = 6;
const ELEMENT_PLACEHOLDER: &str = "N";

pub(crate) const VIEW_FLAGS: [ViewFlag<EntitiesArguments, EntitiesView>; 4] = {
    use EntitiesView as View;
    [
        ViewFlag {
            flag: "--class",
            is_given: |arguments| arguments.filter.class_name.is_some(),
            used_by: &[
                View::Classes,
                View::Schema,
                View::State,
                View::Values,
                View::Changes,
            ],
            required_by: &[View::Schema],
        },
        ViewFlag {
            flag: "--entity-index",
            is_given: |arguments| arguments.filter.entity_index.is_some(),
            used_by: &[View::State, View::Values, View::Changes],
            required_by: &[View::Values],
        },
        ViewFlag {
            flag: "--field",
            is_given: |arguments| arguments.filter.field_name_part.is_some(),
            used_by: &[View::Schema, View::Values, View::Changes],
            required_by: &[],
        },
        ViewFlag {
            flag: "--tick",
            is_given: |arguments| arguments.last_tick.is_some(),
            used_by: &[
                View::Summary,
                View::Classes,
                View::State,
                View::Values,
                View::Changes,
            ],
            required_by: &[],
        },
    ]
};

#[derive(Debug, Args)]
pub(crate) struct EntitiesArguments {
    #[command(flatten)]
    pub(crate) demo: DemoArguments,
    #[arg(long, value_enum, default_value_t = EntitiesView::Summary, help = "What to show")]
    pub(crate) view: EntitiesView,
    #[command(flatten)]
    pub(crate) filter: EntityFilter,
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

#[derive(Debug, Args)]
pub(crate) struct EntityFilter {
    #[arg(
        long = "class",
        id = "class",
        value_name = "CLASS",
        help = "Only this class, such as CCitadelPlayerPawn. Required by --view schema; filters every other view but summary, and decodes only this class"
    )]
    pub(crate) class_name: Option<String>,
    #[arg(
        long,
        value_parser = parse_entity_index,
        help = "Only this entity index. Required by --view values"
    )]
    pub(crate) entity_index: Option<EntityIndex>,
    #[arg(
        long = "field",
        id = "field",
        value_name = "TEXT",
        help = "Only fields whose name contains this text, such as m_vecOrigin"
    )]
    pub(crate) field_name_part: Option<String>,
}

impl EntityFilter {
    fn matches_class(&self, class_name: &str) -> bool {
        self.class_name
            .as_ref()
            .is_none_or(|wanted_class_name| wanted_class_name == class_name)
    }

    fn matches_entity(&self, entity: &EntityView<'_>) -> bool {
        self.matches_class(entity.class_name()) && self.matches_entity_index(entity.entity_index())
    }

    fn matches_change(&self, change: &ChangeView<'_>, class_name: &str) -> bool {
        self.matches_class(class_name) && self.matches_entity_index(change.entity_index())
    }

    fn matches_entity_index(&self, entity_index: EntityIndex) -> bool {
        self.entity_index
            .is_none_or(|wanted_entity_index| wanted_entity_index == entity_index)
    }

    fn matches_field(&self, field_name: &str) -> bool {
        self.field_name_part
            .as_ref()
            .is_none_or(|field_name_part| field_name.contains(field_name_part.as_str()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum EntitiesView {
    #[value(help = "Schema size, visible and dormant entities, and the most common classes")]
    Summary,
    #[value(help = "Every class with its id, serializer, field count and live entities")]
    Classes,
    #[value(help = "Every field of the class named by --class, nested fields included")]
    Schema,
    #[value(help = "Entities at the end of the demo, or at --tick")]
    State,
    #[value(
        help = "Values of the entity named by --entity-index, at the end of the demo or at --tick; byte fields as their byte count, NaN floats as null"
    )]
    Values,
    #[value(help = "What each entity message changed: entity, kind and fields")]
    Changes,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EntitiesOutput {
    last_tick: Option<u32>,
    #[serde(flatten)]
    view: EntitiesViewOutput,
}

impl SubcommandOutput for EntitiesOutput {
    const KIND: SubcommandKind = SubcommandKind::Entities;

    fn render_human(&self) -> String {
        let tick = tick_text(self.last_tick);
        match &self.view {
            EntitiesViewOutput::Summary {
                serializer_count,
                class_count,
                undecodable_class_count,
                visible_entity_count,
                dormant_entity_count,
                used_class_count,
                most_common_classes,
            } => {
                let mut table = TextTable::new(vec!["CLASS", "ENTITIES"]);
                for class in &most_common_classes.items {
                    table.push_row(vec![
                        class.class_name.clone(),
                        class.entity_count.to_string(),
                    ]);
                }
                format!(
                    "entities at {tick}: {visible_entity_count} visible, {dormant_entity_count} dormant, {used_class_count} classes in use\nschema: {serializer_count} serializers, {class_count} classes, {undecodable_class_count} undecodable\nmost common classes: {}\n\n{}",
                    most_common_classes.summary_text(),
                    table.render()
                )
            }
            EntitiesViewOutput::Classes { classes } => render_classes(classes),
            EntitiesViewOutput::Schema {
                class_name,
                serializer_name,
                serializer_version,
                fields,
            } => {
                let mut table = TextTable::new(vec!["FIELD", "TYPE", "KIND", "ENCODER"]);
                for field in &fields.items {
                    table.push_row(vec![
                        field.field_name.clone(),
                        field.field_type.clone(),
                        field.kind.to_owned(),
                        cell_or_dash(field.encoder.as_ref()),
                    ]);
                }
                format!(
                    "{class_name} (serializer {} version {}): {} fields, {}\n\n{}",
                    cell_or_dash(serializer_name.as_ref()),
                    cell_or_dash(*serializer_version),
                    fields.total_matching,
                    fields.summary_text(),
                    table.render()
                )
            }
            EntitiesViewOutput::State { entities } => render_entities(entities, &tick),
            EntitiesViewOutput::Values {
                entity_index,
                class_name,
                serial_number,
                is_visible,
                values,
            } => {
                let mut table = TextTable::new(vec!["FIELD", "VALUE"]);
                for value in &values.items {
                    table.push_row(vec![value.field_name.clone(), value.value.to_string()]);
                }
                format!(
                    "entity {entity_index} ({class_name}, serial number {serial_number}, visible {}) at {tick}: {} values, {}\n\n{}",
                    yes_no(*is_visible),
                    values.total_matching,
                    values.summary_text(),
                    table.render()
                )
            }
            EntitiesViewOutput::Changes { changes } => render_changes(changes, &tick),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "view", rename_all = "snake_case")]
enum EntitiesViewOutput {
    Summary {
        serializer_count: usize,
        class_count: usize,
        undecodable_class_count: usize,
        visible_entity_count: usize,
        dormant_entity_count: usize,
        used_class_count: usize,
        #[serde(flatten)]
        most_common_classes: Page<ClassCountOutput>,
    },
    Classes {
        #[serde(flatten)]
        classes: Page<ClassOutput>,
    },
    Schema {
        class_name: String,
        serializer_name: Option<String>,
        serializer_version: Option<i32>,
        #[serde(flatten)]
        fields: Page<FieldOutput>,
    },
    State {
        #[serde(flatten)]
        entities: Page<EntityOutput>,
    },
    Values {
        entity_index: u32,
        class_name: String,
        serial_number: u32,
        is_visible: bool,
        #[serde(flatten)]
        values: Page<ValueOutput>,
    },
    Changes {
        #[serde(flatten)]
        changes: Page<EntityChangeOutput>,
    },
}

#[derive(Debug, Serialize, JsonSchema)]
struct ClassCountOutput {
    class_name: String,
    entity_count: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ClassOutput {
    class_id: u32,
    class_name: String,
    serializer_version: Option<i32>,
    top_level_field_count: usize,
    live_entity_count: usize,
    is_decodable: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct FieldOutput {
    field_name: String,
    field_type: String,
    kind: &'static str,
    encoder: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct EntityOutput {
    entity_index: u32,
    serial_number: u32,
    class_name: String,
    is_visible: bool,
    is_decoded: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ValueOutput {
    field_name: String,
    value: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
struct EntityChangeOutput {
    tick: Option<u32>,
    entity_index: u32,
    serial_number: u32,
    class_name: String,
    change_kind: &'static str,
    path_count: usize,
    field_names: Vec<String>,
}

struct ChangeCollector<'arguments> {
    arguments: &'arguments EntitiesArguments,
    changes: PageCollector<EntityChangeOutput>,
}

impl<'arguments> ChangeCollector<'arguments> {
    fn new(arguments: &'arguments EntitiesArguments) -> Self {
        Self {
            arguments,
            changes: PageCollector::new(arguments.page),
        }
    }

    fn collect(&mut self, entities: &Entities, message_changes: Changes<'_>, tick: Tick) {
        if self.arguments.view != EntitiesView::Changes {
            return;
        }
        let schema = entities.schema();
        for change in message_changes {
            let class_name = schema
                .class(change.class_id())
                .map_or_default(|class| class.name.as_str());
            if !self.arguments.filter.matches_change(&change, class_name) {
                continue;
            }
            let field_names = || -> Vec<String> {
                change
                    .paths()
                    .iter()
                    .filter_map(|path| schema.field_name(change.class_id(), path))
                    .filter(|field_name| self.arguments.filter.matches_field(field_name))
                    .collect()
            };
            let filtered_field_names = if self.arguments.filter.field_name_part.is_some() {
                let filtered_field_names = field_names();
                if filtered_field_names.is_empty() {
                    continue;
                }
                Some(filtered_field_names)
            } else {
                None
            };
            self.changes.offer(|| EntityChangeOutput {
                tick: game_tick(tick),
                entity_index: change.entity_index().as_u32(),
                serial_number: change.serial_number().0,
                class_name: class_name.to_string(),
                change_kind: change.kind().as_str(),
                path_count: change.paths().len(),
                field_names: filtered_field_names.unwrap_or_else(field_names),
            });
        }
    }

    fn finish(self) -> EntitiesViewOutput {
        EntitiesViewOutput::Changes {
            changes: self.changes.finish(),
        }
    }
}

pub(crate) fn run(
    arguments: &EntitiesArguments,
) -> Result<SubcommandReport<EntitiesOutput>, InspectError> {
    check_view_flags(arguments, &arguments.view, &VIEW_FLAGS)?;
    let demo = Demo::open(&arguments.demo.path)?;
    let game_version = demo.info().game_version;
    let options = EntityOptions {
        classes: match arguments.view {
            EntitiesView::Summary | EntitiesView::Classes | EntitiesView::Schema => {
                ClassFilter::only::<&str>([])
            }
            EntitiesView::State | EntitiesView::Values | EntitiesView::Changes => arguments
                .filter
                .class_name
                .as_ref()
                .map_or(ClassFilter::All, |class| {
                    ClassFilter::only([class.as_str()])
                }),
        },
        ..EntityOptions::default()
    };
    let mut reader = demo.into_entity_reader(options);
    let mut changes = ChangeCollector::new(arguments);
    let mut last_tick = None;
    let mut is_class_name_checked = false;
    while let Some(header) = next_header_up_to(&mut reader, arguments.last_tick)? {
        if let Some(tick) = header.tick.game_tick() {
            last_tick = Some(tick);
        }
        let Some(entities) = reader.entities() else {
            continue;
        };
        if !is_class_name_checked {
            check_class_name(entities.schema(), &arguments.filter)?;
            is_class_name_checked = true;
        }
        if arguments.view == EntitiesView::Schema {
            break;
        }
        changes.collect(entities, reader.entity_changes(), header.tick);
    }
    if let Some(last_tick) = arguments.last_tick
        && reader.entities().is_none()
    {
        while let Some(header) = reader.next_header()? {
            if reader.entities().is_some() {
                return Err(InspectError::new(
                    ErrorCode::InvalidUsage,
                    format!(
                        "--tick {last_tick} is before the first entity data, at tick {}",
                        header.tick
                    ),
                ));
            }
        }
    }
    let entities = reader.entities().ok_or(DemoError::NoEntities)?;
    let view = match arguments.view {
        EntitiesView::Summary => summary_view(entities, arguments),
        EntitiesView::Classes => classes_view(entities, arguments),
        EntitiesView::Schema => schema_view(entities.schema(), arguments),
        EntitiesView::State => state_view(entities, arguments),
        EntitiesView::Values => values_view(entities, arguments, last_tick)?,
        EntitiesView::Changes => changes.finish(),
    };
    let subcommand_output = EntitiesOutput {
        last_tick: last_tick.map(|tick| tick.0),
        view,
    };
    Ok(SubcommandReport::success(
        Some(game_version),
        subcommand_output,
    ))
}

fn check_class_name(schema: &Schema, filter: &EntityFilter) -> Result<(), InspectError> {
    match &filter.class_name {
        Some(class_name) if schema.class_by_name(class_name).is_none() => Err(InspectError::new(
            ErrorCode::UnknownClass,
            format!("the demo has no entity class named {class_name}"),
        )),
        _ => Ok(()),
    }
}

fn summary_view(entities: &Entities, arguments: &EntitiesArguments) -> EntitiesViewOutput {
    let schema = entities.schema();
    let mut entity_count_by_class_name: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut visible_entity_count, mut dormant_entity_count) = (0, 0);
    for entity in entities.iter() {
        if entity.is_visible() {
            visible_entity_count += 1;
        } else {
            dormant_entity_count += 1;
        }
        *entity_count_by_class_name
            .entry(entity.class_name())
            .or_default() += 1;
    }
    let mut most_common: Vec<ClassCountOutput> = entity_count_by_class_name
        .iter()
        .map(|(class_name, entity_count)| ClassCountOutput {
            class_name: (*class_name).to_string(),
            entity_count: *entity_count,
        })
        .collect();
    most_common.sort_by(|left, right| {
        right
            .entity_count
            .cmp(&left.entity_count)
            .then_with(|| left.class_name.cmp(&right.class_name))
    });
    EntitiesViewOutput::Summary {
        serializer_count: schema.serializers().len(),
        class_count: schema.classes().len(),
        undecodable_class_count: schema.undecodable_classes().count(),
        visible_entity_count,
        dormant_entity_count,
        used_class_count: entity_count_by_class_name.len(),
        most_common_classes: Page::from_items(most_common, arguments.page),
    }
}

fn classes_view(entities: &Entities, arguments: &EntitiesArguments) -> EntitiesViewOutput {
    let schema = entities.schema();
    let mut live_entity_count_by_class_id: BTreeMap<u32, usize> = BTreeMap::new();
    for entity in entities.iter() {
        *live_entity_count_by_class_id
            .entry(entity.class_id().0)
            .or_default() += 1;
    }
    let undecodable_class_ids: Vec<u32> = schema
        .undecodable_classes()
        .map(|(class, _)| class.class_id.0)
        .collect();
    let matching = schema
        .classes()
        .iter()
        .filter(|class| arguments.filter.matches_class(&class.name))
        .map(|class| {
            let serializer = schema.class_serializer(class);
            ClassOutput {
                class_id: class.class_id.0,
                class_name: class.name.clone(),
                serializer_version: serializer.map(|serializer| serializer.version),
                top_level_field_count: serializer.map_or(0, |serializer| serializer.fields.len()),
                live_entity_count: live_entity_count_by_class_id
                    .get(&class.class_id.0)
                    .copied()
                    .unwrap_or_default(),
                is_decodable: !undecodable_class_ids.contains(&class.class_id.0),
            }
        });
    EntitiesViewOutput::Classes {
        classes: Page::from_items(matching, arguments.page),
    }
}

fn schema_view(schema: &Schema, arguments: &EntitiesArguments) -> EntitiesViewOutput {
    let class_name = arguments.filter.class_name.clone().unwrap_or_default();
    let serializer = schema
        .class_by_name(&class_name)
        .and_then(|class| schema.class_serializer(class));
    let mut fields = Vec::new();
    if let Some(serializer) = serializer {
        collect_fields(schema, serializer, "", 0, &mut fields);
    }
    let matching = fields
        .into_iter()
        .filter(|field| arguments.filter.matches_field(&field.field_name));
    EntitiesViewOutput::Schema {
        class_name,
        serializer_name: serializer.map(|serializer| serializer.name.clone()),
        serializer_version: serializer.map(|serializer| serializer.version),
        fields: Page::from_items(matching, arguments.page),
    }
}

fn collect_fields(
    schema: &Schema,
    serializer: &Serializer,
    prefix: &str,
    depth: usize,
    fields: &mut Vec<FieldOutput>,
) {
    for field in &serializer.fields {
        let field_name = if prefix.is_empty() {
            field.full_name().to_owned()
        } else {
            format!("{prefix}.{}", field.full_name())
        };
        fields.push(FieldOutput {
            field_name: field_name.clone(),
            field_type: field.field_type.clone(),
            kind: field.kind.as_str(),
            encoder: field.encoder.clone(),
        });
        let Some(nested) = schema.field_serializer(field) else {
            continue;
        };
        if depth < MAX_NESTED_FIELD_DEPTH {
            let nested_prefix = if matches!(field.kind, FieldKind::StructVector { .. }) {
                format!("{field_name}.{ELEMENT_PLACEHOLDER}")
            } else {
                field_name
            };
            collect_fields(schema, nested, &nested_prefix, depth + 1, fields);
        }
    }
}

fn state_view(entities: &Entities, arguments: &EntitiesArguments) -> EntitiesViewOutput {
    let mut page = PageCollector::new(arguments.page);
    for entity in entities
        .iter()
        .filter(|entity| arguments.filter.matches_entity(entity))
    {
        page.offer(|| EntityOutput {
            entity_index: entity.entity_index().as_u32(),
            serial_number: entity.serial_number().0,
            class_name: entity.class_name().to_string(),
            is_visible: entity.is_visible(),
            is_decoded: entity.is_decoded(),
        });
    }
    EntitiesViewOutput::State {
        entities: page.finish(),
    }
}

fn values_view(
    entities: &Entities,
    arguments: &EntitiesArguments,
    last_tick: Option<GameTick>,
) -> Result<EntitiesViewOutput, InspectError> {
    let entity = arguments
        .filter
        .entity_index
        .and_then(|entity_index| entities.get(entity_index))
        .filter(|entity| arguments.filter.matches_entity(entity))
        .ok_or_else(|| {
            InspectError::new(
                ErrorCode::UnknownEntity,
                format!(
                    "no entity{} has index {} at {}",
                    arguments
                        .filter
                        .class_name
                        .as_ref()
                        .map_or_default(|class_name| format!(" of class {class_name}")),
                    cell_or_dash(arguments.filter.entity_index),
                    tick_text(last_tick.map(|tick| tick.0))
                ),
            )
        })?;
    let schema = entities.schema();
    let mut values = PageCollector::new(arguments.page);
    for (path, value) in entity.values() {
        let Some(field_name) = schema.field_name(entity.class_id(), &path) else {
            continue;
        };
        if arguments.filter.matches_field(&field_name) {
            values.offer(|| ValueOutput {
                field_name,
                value: json_value(&value),
            });
        }
    }
    Ok(EntitiesViewOutput::Values {
        entity_index: entity.entity_index().as_u32(),
        class_name: entity.class_name().to_string(),
        serial_number: entity.serial_number().0,
        is_visible: entity.is_visible(),
        values: values.finish(),
    })
}

fn json_value(value: &FieldValue<'_>) -> Value {
    match value {
        FieldValue::Bool(value) | FieldValue::Presence(value) => Value::from(*value),
        FieldValue::Signed(value) => Value::from(*value),
        FieldValue::Unsigned(value) => Value::from(*value),
        FieldValue::Float(value) => Value::from(*value),
        FieldValue::Floats(floats) => Value::from(floats.as_slice().to_vec()),
        FieldValue::String(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => Value::from(text),
            Err(_) => serde_json::json!({ "lossy_text": String::from_utf8_lossy(bytes) }),
        },
        FieldValue::Bytes(bytes) => serde_json::json!({ "byte_count": bytes.len() }),
        FieldValue::ElementCount(element_count) => Value::from(*element_count),
    }
}

fn render_classes(classes: &Page<ClassOutput>) -> String {
    let mut table = TextTable::new(vec![
        "ID",
        "CLASS",
        "VERSION",
        "FIELDS",
        "LIVE",
        "DECODABLE",
    ]);
    for class in &classes.items {
        table.push_row(vec![
            class.class_id.to_string(),
            class.class_name.clone(),
            cell_or_dash(class.serializer_version),
            class.top_level_field_count.to_string(),
            class.live_entity_count.to_string(),
            yes_no(class.is_decodable),
        ]);
    }
    format!(
        "{} classes, {}\n\n{}",
        classes.total_matching,
        classes.summary_text(),
        table.render()
    )
}

fn render_entities(entities: &Page<EntityOutput>, tick: &str) -> String {
    let mut table = TextTable::new(vec!["INDEX", "SERIAL", "CLASS", "VISIBLE", "DECODED"]);
    for entity in &entities.items {
        table.push_row(vec![
            entity.entity_index.to_string(),
            entity.serial_number.to_string(),
            entity.class_name.clone(),
            yes_no(entity.is_visible),
            yes_no(entity.is_decoded),
        ]);
    }
    format!(
        "{} entities at {tick}, {}\n\n{}",
        entities.total_matching,
        entities.summary_text(),
        table.render()
    )
}

fn render_changes(changes: &Page<EntityChangeOutput>, tick: &str) -> String {
    let mut table = TextTable::new(vec!["TICK", "ENTITY", "CLASS", "CHANGE", "FIELDS"]);
    for change in &changes.items {
        table.push_row(vec![
            tick_text(change.tick),
            change.entity_index.to_string(),
            change.class_name.clone(),
            change.change_kind.to_owned(),
            cell_or_dash((!change.field_names.is_empty()).then(|| change.field_names.join(", "))),
        ]);
    }
    format!(
        "{} matching changes at {tick}, {}\n\n{}",
        changes.total_matching,
        changes.summary_text(),
        table.render()
    )
}
