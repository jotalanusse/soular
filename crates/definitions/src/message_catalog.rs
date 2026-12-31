use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{NativeMessagePayload, NativeMessageSource};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageCatalog {
    pub entries: BTreeMap<u32, MessageCatalogEntry>,
}

impl MessageCatalog {
    pub fn from_sources(
        message_ids: impl IntoIterator<Item = u32>,
        sources: &[NativeMessageSource],
    ) -> Result<Self, MessageCatalogError> {
        let has_protobuf_transport = sources.iter().any(|source| source.transport.is_some());
        let mut entries: BTreeMap<_, _> = message_ids
            .into_iter()
            .map(|message_id| {
                (
                    message_id,
                    MessageCatalogEntry {
                        has_protobuf_transport,
                        ..MessageCatalogEntry::default()
                    },
                )
            })
            .collect();
        for source in sources {
            for candidate in &source.candidates {
                let Some(entry) = entries.get_mut(&candidate.message_id) else {
                    continue;
                };
                for found_id in std::iter::once(candidate.id_getter.value).chain(
                    candidate
                        .registrations
                        .iter()
                        .map(|registration| registration.message_id),
                ) {
                    if found_id != candidate.message_id {
                        return Err(MessageCatalogError::ContradictoryId {
                            library_name: source.library_name.clone(),
                            template_name: candidate.template_name.clone(),
                            expected_id: candidate.message_id,
                            found_id,
                        });
                    }
                }
                match &candidate.payload {
                    NativeMessagePayload::Protobuf(witness) => {
                        entry.candidates.push(MessagePayloadType::Protobuf {
                            type_name: witness.type_name.clone(),
                        });
                    }
                    NativeMessagePayload::Adapter {
                        adapter_type,
                        underlying,
                        ..
                    } => {
                        entry.candidates.push(MessagePayloadType::Adapter {
                            adapter_type: adapter_type.clone(),
                            underlying_type: underlying.type_name.clone(),
                        });
                    }
                    NativeMessagePayload::Unresolved { .. } => {
                        entry.has_unresolved_candidates = true;
                    }
                }
            }
        }
        for entry in entries.values_mut() {
            let candidates: BTreeSet<_> =
                std::mem::take(&mut entry.candidates).into_iter().collect();
            entry.candidates.extend(candidates);
        }
        Ok(Self { entries })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageCatalogEntry {
    pub candidates: Vec<MessagePayloadType>,
    pub has_unresolved_candidates: bool,
    pub has_protobuf_transport: bool,
}

impl MessageCatalogEntry {
    pub fn resolution(&self) -> MessageResolution {
        if self.has_unresolved_candidates || self.candidates.is_empty() {
            return MessageResolution::Unresolved;
        }
        if self.resolved_type_name().is_some() {
            return MessageResolution::Protobuf;
        }
        if self.has_protobuf_transport {
            return MessageResolution::Ambiguous;
        }
        if self
            .candidates
            .iter()
            .all(|candidate| matches!(candidate, MessagePayloadType::Adapter { .. }))
        {
            MessageResolution::Adapter
        } else {
            MessageResolution::Unresolved
        }
    }

    pub fn resolved_type_name(&self) -> Option<&str> {
        if self.has_unresolved_candidates || !self.has_protobuf_transport {
            return None;
        }
        let mut names = self.candidate_type_names();
        let first = names.next()?;
        names.all(|name| name == first).then_some(first)
    }

    pub fn candidate_type_names(&self) -> impl Iterator<Item = &str> {
        self.candidates.iter().map(|candidate| match candidate {
            MessagePayloadType::Protobuf { type_name } => type_name.as_str(),
            MessagePayloadType::Adapter {
                underlying_type, ..
            } => underlying_type.as_str(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MessagePayloadType {
    Protobuf {
        type_name: String,
    },
    /// The descriptor identifies an underlying object; its adapter wire codec is separate.
    Adapter {
        adapter_type: String,
        underlying_type: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessageResolution {
    Protobuf,
    Adapter,
    Ambiguous,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MessageCatalogError {
    #[error(
        "{template_name} in {library_name} declares id {expected_id}, but a native witness gives {found_id}"
    )]
    ContradictoryId {
        library_name: String,
        template_name: String,
        expected_id: u32,
        found_id: u32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equivalent_wrappers_resolve_only_with_proved_transport() {
        let mut entry = MessageCatalogEntry {
            candidates: vec![
                MessagePayloadType::Protobuf {
                    type_name: "Payload".to_owned(),
                },
                MessagePayloadType::Adapter {
                    adapter_type: "Adapter".to_owned(),
                    underlying_type: "Payload".to_owned(),
                },
            ],
            has_unresolved_candidates: false,
            has_protobuf_transport: false,
        };
        assert_eq!(entry.resolution(), MessageResolution::Unresolved);
        assert_eq!(entry.resolved_type_name(), None);
        entry.has_protobuf_transport = true;
        assert_eq!(entry.resolution(), MessageResolution::Protobuf);
        assert_eq!(entry.resolved_type_name(), Some("Payload"));
        entry.candidates.push(MessagePayloadType::Protobuf {
            type_name: "OtherPayload".to_owned(),
        });
        assert_eq!(entry.resolution(), MessageResolution::Ambiguous);
        assert_eq!(entry.resolved_type_name(), None);
        entry.has_unresolved_candidates = true;
        assert_eq!(entry.resolution(), MessageResolution::Unresolved);
    }
}
