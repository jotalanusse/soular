use std::collections::HashMap;

use soular_ids::{EntityHandle, LegacyEventId, PlayerSlot};
use soular_protos::c_msg_source1_legacy_game_event::KeyT;
use soular_protos::{CMsgSource1LegacyGameEvent, CMsgSource1LegacyGameEventList};

const NO_PLAYER_SLOT_VALUE: i32 = 0xffff;

#[derive(Debug, Clone, PartialEq)]
pub struct LegacyGameEvent {
    /// `None` when neither the message nor its descriptor names the event.
    pub name: Option<String>,
    pub event_id: Option<LegacyEventId>,
    /// In descriptor order.
    pub keys: Vec<LegacyKey>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LegacyKey {
    pub name: Option<String>,
    pub value: LegacyValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LegacyValue {
    String(String),
    Float(f32),
    Long(i32),
    /// A 16-bit value widened to `i32`.
    Short(i32),
    /// An 8-bit value widened to `i32`.
    Byte(i32),
    Bool(bool),
    Uint64(u64),
    EntityHandle(EntityHandle),
    PlayerSlot(Option<PlayerSlot>),
    Unknown {
        type_code: i32,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct LegacyEventDescriptor {
    name: Option<String>,
    key_names: Vec<Option<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LegacyKeyType {
    String,
    Float,
    Long,
    Short,
    Byte,
    Bool,
    Uint64,
    EntityHandle,
    PlayerSlot,
}

impl LegacyKeyType {
    fn from_type_code(type_code: i32) -> Option<Self> {
        Some(match type_code {
            1 => Self::String,
            2 => Self::Float,
            3 => Self::Long,
            4 => Self::Short,
            5 => Self::Byte,
            6 => Self::Bool,
            7 => Self::Uint64,
            8 => Self::EntityHandle,
            9 => Self::PlayerSlot,
            _ => return None,
        })
    }
}

pub(crate) fn legacy_descriptors(
    list: &CMsgSource1LegacyGameEventList,
) -> HashMap<LegacyEventId, LegacyEventDescriptor> {
    list.descriptors
        .iter()
        .filter_map(|descriptor| {
            Some((
                LegacyEventId(descriptor.eventid?),
                LegacyEventDescriptor {
                    name: non_empty(descriptor.name.as_ref()),
                    key_names: descriptor
                        .keys
                        .iter()
                        .map(|key| non_empty(key.name.as_ref()))
                        .collect(),
                },
            ))
        })
        .collect()
}

pub(crate) fn legacy_event(
    message: &CMsgSource1LegacyGameEvent,
    descriptors: &HashMap<LegacyEventId, LegacyEventDescriptor>,
) -> LegacyGameEvent {
    let event_id = message.eventid.map(LegacyEventId);
    let descriptor = event_id.and_then(|event_id| descriptors.get(&event_id));
    let name = message
        .event_name
        .clone()
        .filter(|name| !name.is_empty())
        .or_else(|| descriptor.and_then(|descriptor| descriptor.name.clone()));
    let keys = message
        .keys
        .iter()
        .enumerate()
        .map(|(key_position, key)| LegacyKey {
            name: descriptor
                .and_then(|descriptor| descriptor.key_names.get(key_position))
                .cloned()
                .flatten(),
            value: legacy_value(key),
        })
        .collect();
    LegacyGameEvent {
        name,
        event_id,
        keys,
    }
}

fn non_empty(name: Option<&String>) -> Option<String> {
    name.filter(|name| !name.is_empty()).cloned()
}

fn legacy_value(key: &KeyT) -> LegacyValue {
    let type_code = key.r#type.unwrap_or_default();
    let Some(key_type) = LegacyKeyType::from_type_code(type_code) else {
        return LegacyValue::Unknown { type_code };
    };
    match key_type {
        LegacyKeyType::String => LegacyValue::String(key.val_string.clone().unwrap_or_default()),
        LegacyKeyType::Float => LegacyValue::Float(key.val_float.unwrap_or_default()),
        LegacyKeyType::Long => LegacyValue::Long(key.val_long.unwrap_or_default()),
        LegacyKeyType::Short => LegacyValue::Short(key.val_short.unwrap_or_default()),
        LegacyKeyType::Byte => LegacyValue::Byte(key.val_byte.unwrap_or_default()),
        LegacyKeyType::Bool => LegacyValue::Bool(key.val_bool.unwrap_or_default()),
        LegacyKeyType::Uint64 => LegacyValue::Uint64(key.val_uint64.unwrap_or_default()),
        LegacyKeyType::EntityHandle => {
            let native = key.val_long.unwrap_or_default().cast_unsigned();
            LegacyValue::EntityHandle(EntityHandle::from_native(native))
        }
        LegacyKeyType::PlayerSlot => LegacyValue::PlayerSlot(player_slot(key.val_short)),
    }
}

fn player_slot(slot_value: Option<i32>) -> Option<PlayerSlot> {
    let slot_value = slot_value.unwrap_or_default();
    if slot_value == NO_PLAYER_SLOT_VALUE {
        return None;
    }
    PlayerSlot::from_signed(slot_value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_slot_of_all_ones_or_below_zero_is_no_player() {
        assert_eq!(player_slot(Some(3)), Some(PlayerSlot(3)));
        assert_eq!(player_slot(None), Some(PlayerSlot(0)));
        assert_eq!(player_slot(Some(NO_PLAYER_SLOT_VALUE)), None);
        assert_eq!(player_slot(Some(-1)), None);
    }

    #[test]
    fn an_empty_name_in_the_event_list_is_no_name() {
        use soular_protos::c_msg_source1_legacy_game_event_list::{DescriptorT, KeyT as ListKey};

        let list = CMsgSource1LegacyGameEventList {
            descriptors: vec![DescriptorT {
                eventid: Some(7),
                name: Some(String::new()),
                keys: vec![ListKey {
                    r#type: Some(3),
                    name: Some(String::new()),
                }],
            }],
        };
        let message = CMsgSource1LegacyGameEvent {
            eventid: Some(7),
            keys: vec![KeyT {
                r#type: Some(3),
                val_long: Some(1),
                ..KeyT::default()
            }],
            ..CMsgSource1LegacyGameEvent::default()
        };
        let event = legacy_event(&message, &legacy_descriptors(&list));
        assert_eq!(event.name, None);
        assert_eq!(event.keys[0].name, None);
    }
}
