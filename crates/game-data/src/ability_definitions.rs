use std::collections::BTreeMap;

use crate::{AbilityKind, ItemTier, ScaleCoefficients, SingleStatScaling, Value};

const ROOT_CLASS: &str = "CitadelAbilityVData";
const DEFINITION_KIND: &str = "m_eAbilityType";
const ABILITY_PROPERTIES: &str = "m_mapAbilityProperties";

#[derive(Debug, Clone, Copy)]
pub struct AbilityDefinitions<'source> {
    root: &'source Value,
    fields: &'source BTreeMap<String, Value>,
}

impl<'source> AbilityDefinitions<'source> {
    pub fn from_vdata(root: &'source Value) -> Option<Self> {
        let fields = root.as_object()?;
        if fields.get("generic_data_type")?.as_str()? != ROOT_CLASS {
            return None;
        }
        Some(Self { root, fields })
    }

    pub fn source(&self) -> &'source Value {
        self.root
    }

    pub fn get(&self, name: &str) -> Option<AbilityDefinition<'source>> {
        let (name, source) = self.fields.get_key_value(name)?;
        AbilityDefinition::new(name, source)
    }

    pub fn definitions(&self) -> impl Iterator<Item = AbilityDefinition<'source>> {
        self.fields
            .iter()
            .filter_map(|(name, source)| AbilityDefinition::new(name, source))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AbilityDefinition<'source> {
    name: &'source str,
    source: &'source Value,
}

impl<'source> AbilityDefinition<'source> {
    fn new(name: &'source str, source: &'source Value) -> Option<Self> {
        source.as_object()?;
        Some(Self { name, source })
    }

    pub fn name(&self) -> &'source str {
        self.name
    }

    pub fn source(&self) -> &'source Value {
        self.source
    }

    pub fn kind(&self) -> Option<AbilityKind<'source>> {
        self.source.get(DEFINITION_KIND)?.as_str().map(AbilityKind)
    }

    pub fn item_tier(&self) -> Option<ItemTier<'source>> {
        self.source.get("m_iItemTier")?.as_str().map(ItemTier)
    }

    pub fn property(&self, name: &str) -> Option<AbilityProperty<'source>> {
        let (name, source) = self
            .source
            .get(ABILITY_PROPERTIES)?
            .as_object()?
            .get_key_value(name)?;
        Some(AbilityProperty { name, source })
    }

    pub fn properties(&self) -> impl Iterator<Item = AbilityProperty<'source>> {
        self.source
            .get(ABILITY_PROPERTIES)
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(BTreeMap::iter)
            .map(|(name, source)| AbilityProperty { name, source })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AbilityProperty<'source> {
    name: &'source str,
    source: &'source Value,
}

impl<'source> AbilityProperty<'source> {
    pub fn name(&self) -> &'source str {
        self.name
    }

    pub fn source(&self) -> &'source Value {
        self.source
    }

    pub fn base(&self) -> Option<PropertyValue<'source>> {
        self.authored_value("m_strValue")
    }

    pub fn street_brawl(&self) -> Option<PropertyValue<'source>> {
        self.authored_value("m_strStreetBrawlValue")
    }

    pub fn disabled(&self) -> Option<PropertyValue<'source>> {
        self.authored_value("m_strDisableValue")
    }

    pub fn scaling(&self) -> Option<Scaling<'source>> {
        self.source
            .get("m_subclassScaleFunction")
            .map(|source| Scaling { source })
    }

    fn authored_value(&self, key: &str) -> Option<PropertyValue<'source>> {
        self.source.get(key).map(PropertyValue::from_vdata)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PropertyValue<'source> {
    Number(f64),
    Meters(f64),
    Text(&'source str),
    Other(&'source Value),
}

impl<'source> PropertyValue<'source> {
    /// Exact source values remain accessible through the property that owns this view.
    pub fn from_vdata(value: &'source Value) -> Self {
        if let Some(number) = finite_number(value) {
            return Self::Number(number);
        }
        if let Some(text) = value.as_str() {
            if let Some(number) = decimal(text) {
                return Self::Number(number);
            }
            if let Some(number) = text.strip_suffix('m').and_then(decimal) {
                return Self::Meters(number);
            }
            return Self::Text(text);
        }
        Self::Other(value)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Scaling<'source> {
    source: &'source Value,
}

impl<'source> Scaling<'source> {
    pub fn class(self) -> Option<&'source str> {
        self.source.get("_class")?.as_str()
    }

    pub fn source(self) -> &'source Value {
        self.source
    }

    pub fn single_stat(self) -> Option<SingleStatScaling<'source>> {
        if self.class()? != "scale_function_single_stat" {
            return None;
        }
        Some(SingleStatScaling {
            stat: optional_field(self.source, "m_eSpecificStatScaleType", Value::as_str).ok()?,
            coefficients: scale_coefficients(self.source)?,
        })
    }

    pub fn healing_boon(self) -> Option<ScaleCoefficients> {
        self.coefficients_for("scale_function_healing_boon_scale")
    }

    pub fn healing_spirit(self) -> Option<ScaleCoefficients> {
        self.coefficients_for("scale_function_healing_spirit_scale")
    }

    fn coefficients_for(self, class: &str) -> Option<ScaleCoefficients> {
        if self.class()? != class {
            return None;
        }
        scale_coefficients(self.source)
    }
}

fn scale_coefficients(source: &Value) -> Option<ScaleCoefficients> {
    Some(ScaleCoefficients {
        normal: optional_field(source, "m_flStatScale", finite_number).ok()?,
        street_brawl: optional_field(source, "m_flStreetBrawlStatScale", finite_number).ok()?,
    })
}

fn optional_field<'source, T>(
    source: &'source Value,
    key: &str,
    read: impl FnOnce(&'source Value) -> Option<T>,
) -> Result<Option<T>, ()> {
    source
        .get(key)
        .map(|value| read(value).ok_or(()))
        .transpose()
}

fn decimal(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|number| number.is_finite())
}

fn finite_number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn property_values_distinguish_source_numbers_distances_and_other_text() {
        for (value, expected) in [
            (Value::Int64(38), PropertyValue::Number(38.0)),
            (Value::String("38".to_owned()), PropertyValue::Number(38.0)),
            (Value::String("20m".to_owned()), PropertyValue::Meters(20.0)),
            (
                Value::String("0.2s".to_owned()),
                PropertyValue::Text("0.2s"),
            ),
            (
                Value::String("1 2 3".to_owned()),
                PropertyValue::Text("1 2 3"),
            ),
            (Value::String(String::new()), PropertyValue::Text("")),
            (Value::Null, PropertyValue::Other(&Value::Null)),
        ] {
            assert_eq!(PropertyValue::from_vdata(&value), expected);
        }
    }

    #[test]
    fn new_and_unrecognized_fields_remain_queryable() -> TestResult {
        let source: Value = serde_json::from_value(json!({
            "type": "object",
            "value": {
                "generic_data_type": {"type": "string", "value": "CitadelAbilityVData"},
                "new_definition": {"type": "object", "value": {
                    "m_eAbilityType": {"type": "string", "value": "EAbilityType_New"},
                    "m_iItemTier": {"type": "string", "value": "EModTier_New"},
                    "m_mapAbilityProperties": {"type": "object", "value": {
                        "NewProperty": {"type": "object", "value": {
                            "m_strStreetBrawlValue": {"type": "null"},
                            "m_strVAlue": {"type": "int32", "value": 32},
                            "m_subclassScaleFunction": {"type": "object", "value": {
                                "_class": {"type": "string", "value": "new_scale"},
                                "settings": {"type": "array", "value": [
                                    {"type": "boolean", "value": true}
                                ]}
                            }}
                        }}
                    }}
                }}
            }
        }))?;
        let definitions = AbilityDefinitions::from_vdata(&source).ok_or("missing definitions")?;
        let definition = definitions
            .get("new_definition")
            .ok_or("missing new definition")?;
        assert_eq!(definition.kind(), Some(AbilityKind("EAbilityType_New")));
        assert_eq!(definition.item_tier(), Some(ItemTier("EModTier_New")));
        let property = definition
            .property("NewProperty")
            .ok_or("missing new property")?;
        assert_eq!(property.base(), None);
        assert_eq!(
            property.street_brawl(),
            Some(PropertyValue::Other(&Value::Null))
        );
        assert_eq!(property.source().get("m_strVAlue"), Some(&Value::Int32(32)));
        let scaling = property.scaling().ok_or("missing scaling")?;
        assert_eq!(scaling.class(), Some("new_scale"));
        assert!(scaling.single_stat().is_none());
        assert!(scaling.healing_boon().is_none());
        assert_eq!(
            scaling.source().get("settings"),
            Some(&Value::Array(vec![Value::Boolean(true)]))
        );
        Ok(())
    }

    #[test]
    fn a_scaling_coefficient_with_an_unknown_type_remains_in_its_source_record() -> TestResult {
        let source = Value::Object(BTreeMap::from([(
            "m_subclassScaleFunction".to_owned(),
            Value::Object(BTreeMap::from([
                (
                    "_class".to_owned(),
                    Value::String("scale_function_healing_boon_scale".to_owned()),
                ),
                (
                    "m_flStatScale".to_owned(),
                    Value::Array(vec![Value::Int32(3)]),
                ),
            ])),
        )]));
        let property = AbilityProperty {
            name: "Example",
            source: &source,
        };
        let scaling = property.scaling().ok_or("missing scaling")?;
        assert_eq!(scaling.class(), Some("scale_function_healing_boon_scale"));
        assert!(scaling.healing_boon().is_none());
        assert_eq!(
            scaling.source().get("m_flStatScale"),
            Some(&Value::Array(vec![Value::Int32(3)]))
        );
        Ok(())
    }
}
