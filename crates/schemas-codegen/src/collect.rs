use std::collections::{BTreeMap, BTreeSet};

use soular_definitions::{ClassTypes, DataModule, ScalarType, StoredSerializerField, TypeSet};
use soular_entities::{FieldStorage, LayoutFingerprint, SerializerId, ValueKind};

use crate::catalog::{Catalog, NumberType, TypeDefinition};
use crate::input::ModuleInput;
use crate::model::{
    Block, BlockField, ClassField, ClassLayout, Element, FieldName, Location, MathType, Nested,
    NestedField, NestedId, Value,
};
use crate::parsed_type::ParsedType;
use crate::valve_names::{
    BOOL_TYPE, CHAR_TYPE, COLOR_TYPE, DEFAULT_HANDLE_TARGET, ENTITY_HANDLE_TYPES, FLOAT_TYPES,
    HANDLE_TEMPLATE, STRING_TOKEN_TYPE, STRONG_HANDLE_TEMPLATE,
};
use crate::{GeneratedNumber, SchemasCodegenError, ViewSetPlan};

#[derive(Debug)]
pub(crate) struct ModuleLayout {
    pub(crate) module: DataModule,
    pub(crate) layout: LayoutFingerprint,
    pub(crate) class_count: usize,
    pub(crate) classes: Vec<ClassLayout>,
}

struct SerializerInput<'input> {
    name: String,
    fields: Vec<StoredField<'input>>,
}

#[derive(Clone)]
struct StoredField<'input> {
    field: &'input StoredSerializerField,
    declared_type: &'input str,
    storage: FieldStorage,
}

struct Collector<'input, 'catalog> {
    module_name: &'input str,
    type_set: &'input TypeSet,
    type_module_name: &'input str,
    serializers: BTreeMap<SerializerId, SerializerInput<'input>>,
    class_types: BTreeMap<&'input str, &'input ClassTypes>,
    underlying_types: BTreeMap<&'input str, &'input str>,
    nested_ids: BTreeMap<SerializerId, NestedId>,
    catalog: &'catalog mut Catalog,
}

impl<'input, 'catalog> Collector<'input, 'catalog> {
    fn new(
        plan: &'input ViewSetPlan,
        input: &'input ModuleInput,
        catalog: &'catalog mut Catalog,
    ) -> Result<Self, SchemasCodegenError> {
        let class_types = input
            .parts
            .class_types
            .iter()
            .map(|class| (class.class_name.as_str(), class))
            .collect();
        let underlying_types = input
            .parts
            .class_types
            .iter()
            .flat_map(|class| &class.fields)
            .filter_map(|field| {
                Some((
                    field.encoded_type.as_deref()?,
                    field.builtin_underlying_type.as_deref()?,
                ))
            })
            .collect();
        Ok(Self {
            module_name: &plan.module.module_name,
            type_set: input.parts.type_set,
            type_module_name: input.parts.type_module_name,
            serializers: stored_serializers(input)?,
            class_types,
            underlying_types,
            nested_ids: BTreeMap::new(),
            catalog,
        })
    }

    fn class_layout(
        &mut self,
        class_id: usize,
        class_name: &str,
        serializer_id: SerializerId,
    ) -> Result<ClassLayout, SchemasCodegenError> {
        let chain = self.chain(class_name)?;
        let fields = self.serializers[&serializer_id].fields.clone();
        let owners = self.owners(class_name, &fields, &chain)?;
        self.catalog.families.extend(chain.iter().cloned());
        let mut blocks = Vec::new();
        let mut row = Vec::new();
        let mut columns = vec![0_u32; fields.len()];
        let mut values = vec![None; fields.len()];
        for level in &chain {
            let mut owned: Vec<(FieldName, usize)> = owners
                .iter()
                .enumerate()
                .filter(|(_, owner)| *owner == level)
                .map(|(field_index, _)| (field_name(fields[field_index].field), field_index))
                .collect();
            if owned.is_empty() {
                continue;
            }
            owned.sort();
            let mut block_fields = Vec::with_capacity(owned.len());
            for (name, field_index) in owned {
                let StoredField {
                    field,
                    declared_type,
                    storage,
                } = &fields[field_index];
                let (value, location) = self.value(field, declared_type, storage)?;
                columns[field_index] = narrow(row.len(), GeneratedNumber::RowPosition)?;
                values[field_index] = Some(value.clone());
                row.push(location);
                block_fields.push(BlockField {
                    name,
                    field_type: field.field_type.clone(),
                    value,
                });
            }
            let block = Block {
                class_name: level.clone(),
                fields: block_fields,
            };
            blocks.push(self.catalog.block(block, self.module_name));
        }
        let class_fields = fields
            .iter()
            .zip(columns.into_iter().zip(values))
            .filter_map(|(stored, (column, value))| {
                Some(ClassField {
                    name: stored.field.name.clone(),
                    column,
                    value: value?,
                })
            })
            .collect();
        Ok(ClassLayout {
            class_id: narrow(class_id, GeneratedNumber::ClassId)?,
            name: class_name.to_owned(),
            blocks,
            row,
            chain,
            fields: class_fields,
        })
    }

    fn chain(&self, class_name: &str) -> Result<Vec<String>, SchemasCodegenError> {
        let mut chain = Vec::new();
        let mut current = Some(class_name.to_owned());
        while let Some(name) = current {
            let types = self.class_types.get(name.as_str()).ok_or_else(|| {
                SchemasCodegenError::MissingClassTypes {
                    class_name: name.clone(),
                }
            })?;
            current = types.parent_class_names.first().cloned();
            chain.push(name);
        }
        chain.reverse();
        Ok(chain)
    }

    fn owners(
        &self,
        class_name: &str,
        fields: &[StoredField<'_>],
        chain: &[String],
    ) -> Result<Vec<String>, SchemasCodegenError> {
        let mut owners = Vec::with_capacity(fields.len());
        for StoredField { field, .. } in fields {
            let declaring: Vec<&String> = chain
                .iter()
                .filter(|level| declares(self.class_types[level.as_str()], field))
                .collect();
            let [owner] = declaring.as_slice() else {
                return Err(SchemasCodegenError::AmbiguousDeclaration {
                    class_name: class_name.to_owned(),
                    field_name: field.name.clone(),
                    declaring_class_count: declaring.len(),
                });
            };
            owners.push((*owner).clone());
        }
        Ok(owners)
    }

    fn nested_id(&mut self, serializer_id: SerializerId) -> Result<NestedId, SchemasCodegenError> {
        if let Some(nested_id) = self.nested_ids.get(&serializer_id) {
            return Ok(*nested_id);
        }
        let serializer = &self.serializers[&serializer_id];
        let serializer_name = serializer.name.clone();
        let stored = serializer.fields.clone();
        let mut fields = Vec::with_capacity(stored.len());
        for StoredField {
            field,
            declared_type,
            storage,
        } in stored
        {
            let (value, location) = self.value(field, declared_type, &storage)?;
            fields.push(NestedField {
                name: field_name(field),
                field_type: field.field_type.clone(),
                value,
                location,
            });
        }
        let nested_id = self.catalog.nested(
            Nested {
                serializer_name,
                fields,
            },
            self.module_name,
        );
        self.nested_ids.insert(serializer_id, nested_id);
        Ok(nested_id)
    }

    fn value(
        &mut self,
        field: &StoredSerializerField,
        declared_type: &str,
        storage: &FieldStorage,
    ) -> Result<(Value, Location), SchemasCodegenError> {
        let parsed = ParsedType::parse(declared_type);
        Ok(match storage {
            FieldStorage::Words {
                kind,
                word_index,
                word_count,
            } => (
                self.word_value(field, &parsed, *kind, *word_count)?,
                at(*word_index, 0, 0),
            ),
            FieldStorage::Blob { kind, blob_index } => {
                let value = match kind {
                    ValueKind::String => Value::String,
                    ValueKind::Bytes => Value::Bytes,
                    ValueKind::Bool
                    | ValueKind::Signed
                    | ValueKind::Unsigned
                    | ValueKind::Float
                    | ValueKind::Floats { .. } => return Err(unsupported(field, &parsed, *kind)),
                };
                (value, at(0, *blob_index, 0))
            }
            FieldStorage::Struct {
                presence_word_index,
                position,
                serializer_id,
                alternative_serializer_ids,
            } => {
                if !alternative_serializer_ids.is_empty() {
                    return Err(SchemasCodegenError::PolymorphicPointer {
                        serializer_name: self.serializers[serializer_id].name.clone(),
                        field_name: field.name.clone(),
                    });
                }
                let value = Value::Struct {
                    nested_id: self.nested_id(*serializer_id)?,
                    is_pointer: parsed.is_pointer,
                };
                let location = Location {
                    position: *position,
                    presence_word_index: *presence_word_index,
                };
                (value, location)
            }
            FieldStorage::FixedArray {
                element_count,
                position,
                stride,
                element,
            } => {
                let element_field = StoredSerializerField {
                    field_type: parsed.without_array(),
                    ..field.clone()
                };
                let value = Value::Array {
                    element: Box::new(self.element(&element_field, element)?),
                    element_count: *element_count,
                    stride: *stride,
                };
                let location = Location {
                    position: *position,
                    presence_word_index: 0,
                };
                (value, location)
            }
            FieldStorage::Vector {
                vector_index,
                stride,
                element,
            } => {
                let element_field = StoredSerializerField {
                    field_type: template_argument(field, &parsed)?,
                    ..field.clone()
                };
                let value = Value::Vector {
                    element: Box::new(self.element(&element_field, element)?),
                    stride: *stride,
                };
                (value, at(0, 0, *vector_index))
            }
            FieldStorage::StructVector {
                vector_index,
                stride,
                serializer_id,
            } => {
                let value = Value::StructVector {
                    nested_id: self.nested_id(*serializer_id)?,
                    stride: *stride,
                };
                (value, at(0, 0, *vector_index))
            }
        })
    }

    fn element(
        &mut self,
        field: &StoredSerializerField,
        storage: &FieldStorage,
    ) -> Result<Element, SchemasCodegenError> {
        let (value, location) = self.value(field, &field.field_type, storage)?;
        Ok(Element { value, location })
    }

    fn word_value(
        &mut self,
        field: &StoredSerializerField,
        parsed: &ParsedType,
        kind: ValueKind,
        word_count: u32,
    ) -> Result<Value, SchemasCodegenError> {
        if let Some(math) = MathType::from_valve_name(&parsed.name) {
            let float_count = math.float_count();
            let expected = ValueKind::Floats {
                float_count: float_count as usize,
            };
            if kind != expected || word_count != float_count {
                return Err(unsupported(field, parsed, kind));
            }
            return Ok(Value::Math(math));
        }
        match kind {
            ValueKind::Bool if parsed.name == BOOL_TYPE => Ok(Value::Bool),
            ValueKind::Float => self.float_value(field, parsed, kind),
            ValueKind::Signed | ValueKind::Unsigned => self.integer_value(field, parsed),
            ValueKind::Bool | ValueKind::Floats { .. } | ValueKind::String | ValueKind::Bytes => {
                Err(unsupported(field, parsed, kind))
            }
        }
    }

    fn float_value(
        &mut self,
        field: &StoredSerializerField,
        parsed: &ParsedType,
        kind: ValueKind,
    ) -> Result<Value, SchemasCodegenError> {
        if let Some(wrapper) = self.wrapper(&parsed.name) {
            let scalar = wrapper.value_type;
            if !matches!(scalar, ScalarType::Float32 | ScalarType::Float64) {
                return Err(unsupported(field, parsed, kind));
            }
            let type_id = self.catalog.type_id(
                TypeDefinition::Wrapper(wrapper.clone()),
                self.type_module_name,
            );
            return Ok(Value::FloatWrapper { type_id, scalar });
        }
        match parsed.name.as_str() {
            name if FLOAT_TYPES.contains(&name) => Ok(Value::Float),
            _ => Err(unsupported(field, parsed, kind)),
        }
    }

    fn integer_value(
        &mut self,
        field: &StoredSerializerField,
        parsed: &ParsedType,
    ) -> Result<Value, SchemasCodegenError> {
        if let Some(scalar) = ScalarType::from_valve_name(&parsed.name) {
            return Ok(Value::Integer(match scalar {
                ScalarType::Float32 | ScalarType::Float64 => ScalarType::Uint32,
                ScalarType::Int8
                | ScalarType::Uint8
                | ScalarType::Int16
                | ScalarType::Uint16
                | ScalarType::Int32
                | ScalarType::Uint32
                | ScalarType::Int64
                | ScalarType::Uint64 => scalar,
            }));
        }
        if parsed.name == CHAR_TYPE {
            return Ok(Value::Integer(ScalarType::Int8));
        }
        if let Some(enumeration) = self
            .type_set
            .enums
            .iter()
            .find(|enumeration| enumeration.name == parsed.name)
        {
            let scalar = enumeration.integer_type;
            let type_id = self.catalog.type_id(
                TypeDefinition::Enum(enumeration.clone()),
                self.type_module_name,
            );
            return Ok(Value::Enum { type_id, scalar });
        }
        if let Some(wrapper) = self.wrapper(&parsed.name) {
            let scalar = wrapper.value_type;
            if matches!(scalar, ScalarType::Float32 | ScalarType::Float64) {
                return Err(unsupported(field, parsed, ValueKind::Unsigned));
            }
            let type_id = self.catalog.type_id(
                TypeDefinition::Wrapper(wrapper.clone()),
                self.type_module_name,
            );
            return Ok(Value::IntegerWrapper { type_id, scalar });
        }
        self.valve_integer_value(field, parsed)
    }

    fn valve_integer_value(
        &mut self,
        field: &StoredSerializerField,
        parsed: &ParsedType,
    ) -> Result<Value, SchemasCodegenError> {
        let name = parsed.name.as_str();
        if name == HANDLE_TEMPLATE || ENTITY_HANDLE_TYPES.contains(&name) {
            let family = match (name, &parsed.template_argument) {
                (HANDLE_TEMPLATE, Some(target)) => ParsedType::parse(target).name,
                _ => DEFAULT_HANDLE_TARGET.to_owned(),
            };
            self.catalog.families.insert(family.clone());
            return Ok(Value::Handle { family });
        }
        match name {
            STRONG_HANDLE_TEMPLATE => {
                let kind = template_argument(field, parsed)?;
                self.catalog.resource_kinds.insert(kind.clone());
                Ok(Value::StrongHandle { kind })
            }
            STRING_TOKEN_TYPE => Ok(Value::StringToken),
            COLOR_TYPE => Ok(Value::Color),
            _ => {
                let unknown = || SchemasCodegenError::UnknownType {
                    field_name: field.name.clone(),
                    type_name: name.to_owned(),
                };
                let underlying = self.underlying_types.get(name).ok_or_else(unknown)?;
                let scalar = ScalarType::from_valve_name(underlying).ok_or_else(unknown)?;
                if matches!(scalar, ScalarType::Float32 | ScalarType::Float64) {
                    return Err(unknown());
                }
                let number_id = self.catalog.number(
                    NumberType {
                        valve_name: name.to_owned(),
                        scalar,
                    },
                    self.module_name,
                );
                Ok(Value::Number { number_id, scalar })
            }
        }
    }

    fn wrapper(&self, name: &str) -> Option<&'input soular_definitions::WrapperType> {
        self.type_set
            .wrappers
            .iter()
            .find(|wrapper| wrapper.name == name)
    }
}

pub(crate) fn collect_module(
    plan: &ViewSetPlan,
    input: &ModuleInput,
    catalog: &mut Catalog,
) -> Result<ModuleLayout, SchemasCodegenError> {
    let mut collector = Collector::new(plan, input, catalog)?;
    let mut classes = Vec::new();
    for (class_id, class) in input.schema.classes().iter().enumerate() {
        let Some(serializer_id) = class.serializer_id() else {
            continue;
        };
        classes.push(collector.class_layout(class_id, &class.name, serializer_id)?);
    }
    Ok(ModuleLayout {
        module: plan.module.clone(),
        layout: input.schema.layout_fingerprint(),
        class_count: input.schema.classes().len(),
        classes,
    })
}

pub(crate) fn narrow(value: usize, kind: GeneratedNumber) -> Result<u32, SchemasCodegenError> {
    u32::try_from(value).map_err(|_| SchemasCodegenError::NumberOutOfRange { kind, value })
}

pub(crate) fn family_members(module: &ModuleLayout) -> BTreeMap<&str, BTreeSet<u32>> {
    let mut members: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
    for class in &module.classes {
        for level in &class.chain {
            members.entry(level).or_default().insert(class.class_id);
        }
    }
    members
}

fn stored_serializers<'input>(
    input: &'input ModuleInput<'_>,
) -> Result<BTreeMap<SerializerId, SerializerInput<'input>>, SchemasCodegenError> {
    let mut stored_by_name: BTreeMap<(&str, i32), &soular_definitions::StoredSerializer> =
        BTreeMap::new();
    for serializer in &input.parts.stored.serializers {
        stored_by_name.insert((serializer.name.as_str(), serializer.version), serializer);
    }
    let mut serializers = BTreeMap::new();
    for (position, serializer) in input.schema.serializers().iter().enumerate() {
        let serializer_id = SerializerId::from_position(position);
        let unknown = || SchemasCodegenError::UnknownSerializer {
            serializer_name: serializer.name.clone(),
            serializer_version: serializer.version,
        };
        let stored = stored_by_name
            .get(&(serializer.name.as_str(), serializer.version))
            .ok_or_else(unknown)?;
        let storage = input
            .schema
            .serializer_storage(serializer_id)
            .ok_or_else(unknown)?
            .map_err(|undecodable| SchemasCodegenError::UndecodableSerializer {
                serializer_name: serializer.name.clone(),
                source: Box::new(undecodable.clone()),
            })?;
        if storage.fields.len() != stored.fields.len() {
            return Err(SchemasCodegenError::FieldCountMismatch {
                serializer_name: serializer.name.clone(),
                storage_field_count: storage.fields.len(),
                stored_field_count: stored.fields.len(),
            });
        }
        serializers.insert(
            serializer_id,
            SerializerInput {
                name: serializer.name.clone(),
                fields: stored
                    .fields
                    .iter()
                    .zip(&serializer.fields)
                    .zip(storage.fields)
                    .map(|((field, schema_field), storage)| StoredField {
                        field,
                        declared_type: schema_field.declared_type(),
                        storage,
                    })
                    .collect(),
            },
        );
    }
    Ok(serializers)
}

fn declares(class: &ClassTypes, field: &StoredSerializerField) -> bool {
    class.fields.iter().any(|declared| match &field.send_node {
        Some(send_node) => send_node.split('.').next() == Some(declared.field_name.as_str()),
        None => {
            declared
                .network_name
                .as_deref()
                .unwrap_or(&declared.field_name)
                == field.name
        }
    })
}

fn at(word_index: u32, blob_index: u32, vector_index: u32) -> Location {
    Location {
        position: soular_entities::StoragePosition::new(word_index, blob_index, vector_index),
        presence_word_index: 0,
    }
}

fn template_argument(
    field: &StoredSerializerField,
    parsed: &ParsedType,
) -> Result<String, SchemasCodegenError> {
    parsed
        .template_argument
        .clone()
        .ok_or_else(|| SchemasCodegenError::MissingTemplateArgument {
            field_type: field.field_type.clone(),
        })
}

fn field_name(field: &StoredSerializerField) -> FieldName {
    FieldName {
        send_node: field.send_node.clone(),
        name: field.name.clone(),
    }
}

fn unsupported(
    field: &StoredSerializerField,
    parsed: &ParsedType,
    kind: ValueKind,
) -> SchemasCodegenError {
    SchemasCodegenError::UnsupportedStorage {
        field_name: field.name.clone(),
        type_name: parsed.name.clone(),
        value_kind: kind,
    }
}

#[cfg(test)]
mod tests {
    use soular_definitions::GameData;
    use soular_test_support::TestResult;

    use super::*;
    use crate::catalog::TypeDefinition;

    fn resolve(value: &Value, catalog: &Catalog) -> String {
        match value {
            Value::Enum { type_id, .. }
            | Value::IntegerWrapper { type_id, .. }
            | Value::FloatWrapper { type_id, .. } => match &catalog.types[type_id.0].definition {
                TypeDefinition::Enum(enumeration) => format!("{enumeration:?}"),
                TypeDefinition::Wrapper(wrapper) => format!("{wrapper:?}"),
            },
            Value::Number { number_id, .. } => format!("{:?}", catalog.numbers.get(number_id.0).0),
            Value::Struct {
                nested_id,
                is_pointer,
            } => format!(
                "struct {is_pointer} {}",
                resolve_nested(nested_id.0, catalog)
            ),
            Value::StructVector { nested_id, stride } => {
                format!("vector {stride:?} {}", resolve_nested(nested_id.0, catalog))
            }
            Value::Array {
                element,
                element_count,
                stride,
            } => format!(
                "array {element_count} {stride:?} {:?} {}",
                element.location,
                resolve(&element.value, catalog)
            ),
            Value::Vector { element, stride } => format!(
                "vector {stride:?} {:?} {}",
                element.location,
                resolve(&element.value, catalog)
            ),
            Value::Bool
            | Value::Integer(_)
            | Value::Float
            | Value::Math(_)
            | Value::Handle { .. }
            | Value::StrongHandle { .. }
            | Value::StringToken
            | Value::Color
            | Value::String
            | Value::Bytes => format!("{value:?}"),
        }
    }

    fn resolve_nested(nested_id: usize, catalog: &Catalog) -> String {
        let (nested, _) = catalog.nested.get(nested_id);
        let fields: Vec<String> = nested
            .fields
            .iter()
            .map(|field| {
                format!(
                    "{:?} {:?} {}",
                    field.name,
                    field.location,
                    resolve(&field.value, catalog)
                )
            })
            .collect();
        format!("{} [{}]", nested.serializer_name, fields.join(", "))
    }

    fn surface(
        module: &ModuleLayout,
        catalog: &Catalog,
    ) -> Vec<(String, Vec<String>, Vec<Location>)> {
        module
            .classes
            .iter()
            .map(|class| {
                let blocks = class
                    .blocks
                    .iter()
                    .map(|block_id| {
                        let (block, _) = catalog.blocks.get(block_id.0);
                        let fields: Vec<String> = block
                            .fields
                            .iter()
                            .map(|field| {
                                format!("{:?} {}", field.name, resolve(&field.value, catalog))
                            })
                            .collect();
                        format!("{} [{}]", block.class_name, fields.join(", "))
                    })
                    .collect();
                (class.name.clone(), blocks, class.row.clone())
            })
            .collect()
    }

    #[test]
    fn sharing_changes_nothing_a_module_shows() -> TestResult {
        let game_data = GameData::from_directory(soular_definitions::workspace_stores().root())?;
        let stored = crate::stored::StoredViewsData::read(&game_data)?;
        let plans = crate::plan::plan_view_sets_of(&game_data, &stored);
        let inputs: Vec<ModuleInput<'_>> = plans
            .iter()
            .map(|plan| plan.input(&game_data, &stored))
            .collect::<Result<_, _>>()?;
        let mut shared = Catalog::default();
        let together: Vec<ModuleLayout> = plans
            .iter()
            .zip(&inputs)
            .map(|(plan, input)| collect_module(plan, input, &mut shared))
            .collect::<Result<_, _>>()?;
        let mut block_locations: BTreeMap<usize, Vec<Vec<Location>>> = BTreeMap::new();
        for ((plan, input), layout) in plans.iter().zip(&inputs).zip(&together) {
            let mut alone = Catalog::default();
            let alone_layout = collect_module(plan, input, &mut alone)?;
            assert!(
                surface(&alone_layout, &alone) == surface(layout, &shared),
                "module {} shows other fields, types or locations when generated with the others",
                plan.module.module_name
            );
            for class in &layout.classes {
                let mut start = 0;
                for block in &class.blocks {
                    let end = start + shared.blocks.get(block.0).0.fields.len();
                    let locations = class.row[start..end].to_vec();
                    let seen = block_locations.entry(block.0).or_default();
                    if !seen.contains(&locations) {
                        seen.push(locations);
                    }
                    start = end;
                }
                assert_eq!(
                    start,
                    class.row.len(),
                    "{}: {}",
                    plan.module.module_name,
                    class.name
                );
            }
        }
        assert!(
            block_locations
                .values()
                .any(|locations| locations.len() > 1),
            "no shared block was exercised at different storage locations"
        );
        Ok(())
    }
}
