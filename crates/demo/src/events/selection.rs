use soular_ids::MessageId;
use soular_protos::ProtoSet;

use crate::DemoError;

pub const LEGACY_GAME_EVENT_TYPE_NAME: &str = "CMsgSource1LegacyGameEvent";

/// A selection of Valve payload type names resolved independently for each proto set. A type absent from a version produces no events there.
///
/// ```
/// use soular_demo::events::MessageSelection;
///
/// let name = "CCitadelUserMsg_HeroKilled";
/// let selection = MessageSelection::new([name, name])?;
/// assert_eq!(selection.type_names(), &[name]);
/// # Ok::<(), soular_demo::DemoError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageSelection {
    type_names: Vec<&'static str>,
    wanted_by_proto_set: Vec<Vec<bool>>,
}

impl MessageSelection {
    /// Resolves each distinct name. Rejects unknown names and ambiguous payload associations.
    pub fn new<'name>(type_names: impl IntoIterator<Item = &'name str>) -> Result<Self, DemoError> {
        let mut selected: Vec<&'static str> = Vec::new();
        for type_name in type_names {
            for proto_set in ProtoSet::ALL {
                if let Some(description) = proto_set.message_table().iter().find(|description| {
                    description.candidates.contains(&type_name)
                        && description.type_name != Some(type_name)
                }) {
                    return Err(DemoError::UnqualifiedMessageType {
                        type_name: type_name.to_owned(),
                        message_id: description.message_id,
                        proto_set,
                        association: description.association,
                    });
                }
            }
            let known_type_name =
                known_type_name(type_name).ok_or_else(|| DemoError::UnknownMessageType {
                    type_name: type_name.to_owned(),
                })?;
            if !selected.contains(&known_type_name) {
                selected.push(known_type_name);
            }
        }
        Ok(Self::from_type_names(selected))
    }

    /// Selects every uniquely qualified outer protobuf payload.
    pub fn all() -> Self {
        let mut type_names: Vec<&'static str> = Vec::new();
        for proto_set in ProtoSet::ALL {
            for type_name in proto_set
                .message_table()
                .iter()
                .filter_map(|description| description.type_name)
            {
                if !type_names.contains(&type_name) {
                    type_names.push(type_name);
                }
            }
        }
        Self::from_type_names(type_names)
    }

    pub fn type_names(&self) -> &[&'static str] {
        &self.type_names
    }

    #[inline]
    pub fn contains(&self, proto_set: ProtoSet, message_id: MessageId) -> bool {
        self.wanted_by_proto_set[proto_set.as_usize()]
            .get(message_id.0 as usize)
            .copied()
            .unwrap_or_default()
    }

    fn from_type_names(type_names: Vec<&'static str>) -> Self {
        let wanted_by_proto_set = ProtoSet::ALL
            .iter()
            .map(|proto_set| {
                let mut wanted_by_message_id = Vec::new();
                for message_id in type_names
                    .iter()
                    .flat_map(|type_name| proto_set.message_ids_by_type_name(type_name))
                {
                    let position = message_id.0 as usize;
                    if wanted_by_message_id.len() <= position {
                        wanted_by_message_id.resize(position + 1, false);
                    }
                    wanted_by_message_id[position] = true;
                }
                wanted_by_message_id
            })
            .collect();
        Self {
            type_names,
            wanted_by_proto_set,
        }
    }
}

fn known_type_name(type_name: &str) -> Option<&'static str> {
    ProtoSet::ALL.iter().find_map(|proto_set| {
        proto_set
            .message_table()
            .iter()
            .find_map(|description| description.type_name.filter(|known| *known == type_name))
    })
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn names_resolve_to_their_ids_in_every_set_and_unknown_names_fail() -> TestResult {
        let selection = MessageSelection::new(["CCitadelUserMsg_HeroKilled"])?;
        assert_eq!(selection.type_names(), ["CCitadelUserMsg_HeroKilled"]);
        for proto_set in ProtoSet::ALL {
            let mut message_ids = proto_set
                .message_ids_by_type_name("CCitadelUserMsg_HeroKilled")
                .peekable();
            assert!(message_ids.peek().is_some(), "{}", proto_set.name());
            for message_id in message_ids {
                assert!(
                    selection.contains(proto_set, message_id),
                    "{}: {message_id}",
                    proto_set.name()
                );
            }
        }
        assert!(MessageSelection::new(["NoSuchMessage"]).is_err());
        Ok(())
    }

    #[test]
    fn the_whole_selection_holds_every_typed_id_of_every_set() {
        let selection = MessageSelection::all();
        for proto_set in ProtoSet::ALL {
            for description in proto_set.message_table() {
                assert_eq!(
                    selection.contains(proto_set, description.message_id),
                    description.type_name.is_some(),
                    "{}: {}",
                    proto_set.name(),
                    description.value_name
                );
            }
        }
    }

    #[test]
    fn competing_native_payloads_cannot_be_selected_by_name() {
        for type_name in [
            "CCitadelUserMsg_ChatEvent",
            "CCitadelUserMsg_GetDamageStatsResponse",
        ] {
            let Err(error) = MessageSelection::new([type_name]) else {
                panic!("{type_name} is selected");
            };
            let DemoError::UnqualifiedMessageType {
                message_id: MessageId(317),
                association: soular_protos::MessageAssociation::Ambiguous,
                proto_set,
                ..
            } = error
            else {
                panic!("{type_name}: {error}");
            };
            assert_eq!(
                error.to_string(),
                format!(
                    "{type_name} has an unqualified ambiguous association at id 317 in {}",
                    proto_set.name()
                )
            );
        }
    }
}
