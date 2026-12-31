#[cfg(test)]
pub(crate) mod tests;

mod candidates;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::error::{Layout, SchemaBuilderError, ValveData};
use crate::memory::{ProcessMemory, word_at};

pub(crate) use candidates::equivalent;

pub(crate) const ENTITY_CLASS_SEARCH_SIZE_BYTES: usize = 0x200;
const CLASS_INFO_SEARCH_SIZE_BYTES: usize = 0x40;
const REGISTRATION_SEARCH_SIZE_BYTES: usize = 0x40;
const MAX_LIST_ELEMENTS: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EntityClassLayout {
    pub next_offset_bytes: usize,
    pub class_info_offset_bytes: usize,
    pub back_pointer_offset_bytes: usize,
}

impl EntityClassLayout {
    #[cfg(test)]
    pub(crate) fn find(
        memory: &impl ProcessMemory,
        head: Address,
    ) -> Result<(Self, Vec<EntityClassNode>), SchemaBuilderError> {
        let candidates = Self::candidates(memory, head)
            .into_iter()
            .map(|(layout, nodes)| ((layout, nodes.clone()), nodes))
            .collect();
        equivalent(
            candidates,
            Layout::EntityClasses,
            |(layout, _)| layout.offsets(),
            Vec::len,
        )
    }

    #[cfg(test)]
    pub(crate) fn find_registered(
        memory: &impl ProcessMemory,
        head: Address,
        registration_head: Address,
    ) -> Result<RegisteredClasses, SchemaBuilderError> {
        Self::registered_candidates(memory, head, registration_head, None)
    }

    pub(crate) fn find_registered_with_next(
        memory: &impl ProcessMemory,
        head: Address,
        registration_head: Address,
        next_offset_bytes: usize,
    ) -> Result<RegisteredClasses, SchemaBuilderError> {
        Self::registered_candidates(memory, head, registration_head, Some(next_offset_bytes))
    }

    fn registered_candidates(
        memory: &impl ProcessMemory,
        head: Address,
        registration_head: Address,
        next_offset_bytes: Option<usize>,
    ) -> Result<RegisteredClasses, SchemaBuilderError> {
        let mut candidates = Vec::new();
        for (layout, nodes) in Self::candidates(memory, head) {
            if next_offset_bytes.is_some_and(|offset| offset != layout.next_offset_bytes) {
                continue;
            }
            for (names, interpretation) in NameLayout::candidates(memory, registration_head, &nodes)
            {
                let identity = (nodes.clone(), interpretation.clone());
                candidates.push((
                    RegisteredClasses {
                        layout,
                        names,
                        nodes: nodes.clone(),
                        class_names: interpretation.class_names,
                        registered_names: interpretation.registered_names,
                    },
                    identity,
                ));
            }
        }
        equivalent(
            candidates,
            Layout::EntityClasses,
            |candidate| {
                let mut offsets = candidate.layout.offsets();
                offsets.extend(candidate.names.offsets());
                offsets
            },
            |(nodes, _)| nodes.len(),
        )
    }

    fn candidates(memory: &impl ProcessMemory, head: Address) -> Vec<(Self, Vec<EntityClassNode>)> {
        let mut candidates = Vec::new();
        for next_offset_bytes in word_offsets(ENTITY_CLASS_SEARCH_SIZE_BYTES) {
            let Some(addresses) =
                walk_list(memory, head, next_offset_bytes).filter(|nodes| nodes.len() > 1)
            else {
                continue;
            };
            for class_info_offset_bytes in word_offsets(ENTITY_CLASS_SEARCH_SIZE_BYTES) {
                let nodes: Option<Vec<_>> = addresses
                    .iter()
                    .map(|address| {
                        let class_info = memory
                            .pointer(*address + class_info_offset_bytes, ValveData::EntityClass)
                            .ok()
                            .filter(|info| !info.is_null())?;
                        Some(EntityClassNode {
                            address: *address,
                            class_info,
                        })
                    })
                    .collect();
                let Some(nodes) = nodes else {
                    continue;
                };
                for back_pointer_offset_bytes in word_offsets(CLASS_INFO_SEARCH_SIZE_BYTES) {
                    if nodes.iter().all(|node| {
                        memory
                            .pointer(
                                node.class_info + back_pointer_offset_bytes,
                                ValveData::EntityClass,
                            )
                            .ok()
                            == Some(node.address)
                    }) {
                        candidates.push((
                            Self {
                                next_offset_bytes,
                                class_info_offset_bytes,
                                back_pointer_offset_bytes,
                            },
                            nodes.clone(),
                        ));
                    }
                }
            }
        }
        candidates
    }

    fn offsets(&self) -> BTreeMap<&'static str, usize> {
        BTreeMap::from([
            ("next", self.next_offset_bytes),
            ("class_info", self.class_info_offset_bytes),
            ("back_pointer", self.back_pointer_offset_bytes),
        ])
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RegisteredClasses {
    pub(crate) layout: EntityClassLayout,
    pub(crate) names: NameLayout,
    pub(crate) nodes: Vec<EntityClassNode>,
    pub(crate) class_names: Vec<String>,
    pub(crate) registered_names: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NameLayout {
    pub registration_next_offset_bytes: usize,
    pub registration_name_offset_bytes: usize,
    pub class_name_offset_bytes: usize,
}

impl NameLayout {
    #[cfg(test)]
    pub(crate) fn find(
        memory: &impl ProcessMemory,
        registration_head: Address,
        classes: &[EntityClassNode],
    ) -> Result<Self, SchemaBuilderError> {
        equivalent(
            Self::candidates(memory, registration_head, classes),
            Layout::ClassNames,
            Self::offsets,
            |names| names.class_names.len(),
        )
    }

    #[cfg(test)]
    pub(crate) fn registered_names(
        &self,
        memory: &impl ProcessMemory,
        head: Address,
    ) -> BTreeSet<String> {
        walk_list(memory, head, self.registration_next_offset_bytes)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|registration| {
                read_named(
                    memory,
                    registration,
                    self.registration_name_offset_bytes,
                    ValveData::NetworkClassRegistration,
                )
            })
            .collect()
    }

    fn candidates(
        memory: &impl ProcessMemory,
        registration_head: Address,
        classes: &[EntityClassNode],
    ) -> Vec<(Self, NameInterpretation)> {
        let mut candidates = Vec::new();
        for registration_next_offset_bytes in word_offsets(REGISTRATION_SEARCH_SIZE_BYTES) {
            let Some(registrations) =
                walk_list(memory, registration_head, registration_next_offset_bytes)
                    .filter(|nodes| nodes.len() > 1)
            else {
                continue;
            };
            for registration_name_offset_bytes in word_offsets(REGISTRATION_SEARCH_SIZE_BYTES) {
                let registered_names: Option<BTreeSet<_>> = registrations
                    .iter()
                    .map(|registration| {
                        read_named(
                            memory,
                            *registration,
                            registration_name_offset_bytes,
                            ValveData::NetworkClassRegistration,
                        )
                    })
                    .collect();
                let Some(registered_names) = registered_names else {
                    continue;
                };
                for class_name_offset_bytes in word_offsets(CLASS_INFO_SEARCH_SIZE_BYTES) {
                    let class_names: Option<Vec<_>> = classes
                        .iter()
                        .map(|class| {
                            read_named(
                                memory,
                                class.class_info,
                                class_name_offset_bytes,
                                ValveData::EntityClass,
                            )
                        })
                        .collect();
                    let Some(class_names) = class_names else {
                        continue;
                    };
                    let networked = class_names
                        .iter()
                        .filter(|name| registered_names.contains(*name))
                        .collect::<Vec<_>>();
                    if networked.is_empty()
                        || networked.iter().copied().collect::<HashSet<_>>().len()
                            != networked.len()
                    {
                        continue;
                    }
                    candidates.push((
                        Self {
                            registration_next_offset_bytes,
                            registration_name_offset_bytes,
                            class_name_offset_bytes,
                        },
                        NameInterpretation {
                            registered_names: registered_names.clone(),
                            class_names,
                        },
                    ));
                }
            }
        }
        candidates
    }

    fn offsets(&self) -> BTreeMap<&'static str, usize> {
        BTreeMap::from([
            ("registration_next", self.registration_next_offset_bytes),
            ("registration_name", self.registration_name_offset_bytes),
            ("class_name", self.class_name_offset_bytes),
        ])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EntityClassNode {
    pub address: Address,
    pub class_info: Address,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NameInterpretation {
    registered_names: BTreeSet<String>,
    class_names: Vec<String>,
}

pub(crate) fn find_flattened_serializer_offset(
    before: &[Vec<u8>],
    after: &[Vec<u8>],
    is_built: &[bool],
) -> Result<usize, SchemaBuilderError> {
    if before.len() != after.len()
        || before.len() != is_built.len()
        || before
            .iter()
            .zip(after)
            .any(|(before, after)| before.len() != after.len())
    {
        return Err(SchemaBuilderError::LayoutNotFound {
            layout: Layout::FlattenedSerializer,
            candidate_count: 0,
        });
    }
    let size_bytes = before.iter().chain(after).map(Vec::len).min().unwrap_or(0);
    let set_by_build = |offset_bytes: usize| -> BTreeSet<usize> {
        before
            .iter()
            .zip(after)
            .enumerate()
            .filter(|(_, (old, new))| {
                word_at(old, offset_bytes) == 0 && word_at(new, offset_bytes) != 0
            })
            .map(|(class, _)| class)
            .collect()
    };
    let mut candidates = Vec::new();
    for offset_bytes in word_offsets(size_bytes.saturating_sub(POINTER_SIZE_BYTES)) {
        let symbol_set = set_by_build(offset_bytes);
        if symbol_set.is_empty()
            || symbol_set != set_by_build(offset_bytes + POINTER_SIZE_BYTES)
            || !symbol_set
                .iter()
                .all(|class| is_built.get(*class) == Some(&true))
        {
            continue;
        }
        let interpretation = after
            .iter()
            .map(|bytes| {
                (
                    word_at(bytes, offset_bytes),
                    word_at(bytes, offset_bytes + POINTER_SIZE_BYTES),
                )
            })
            .collect::<Vec<_>>();
        candidates.push((offset_bytes, interpretation));
    }
    equivalent(
        candidates,
        Layout::FlattenedSerializer,
        |offset| BTreeMap::from([("serializer", *offset)]),
        Vec::len,
    )
}

pub(crate) fn read_named(
    memory: &impl ProcessMemory,
    object: Address,
    name_offset_bytes: usize,
    data: ValveData,
) -> Option<String> {
    memory
        .named(object.checked_add(name_offset_bytes)?, data)
        .ok()
        .flatten()
}

pub(crate) fn word_offsets(search_size_bytes: usize) -> impl Iterator<Item = usize> {
    (0..search_size_bytes).step_by(POINTER_SIZE_BYTES)
}

fn walk_list(
    memory: &impl ProcessMemory,
    head: Address,
    next_offset_bytes: usize,
) -> Option<Vec<Address>> {
    let mut nodes = Vec::new();
    let mut seen = HashSet::new();
    let mut node = head;
    while !node.is_null() {
        if nodes.len() == MAX_LIST_ELEMENTS || !seen.insert(node) {
            return None;
        }
        nodes.push(node);
        node = memory
            .pointer(node.checked_add(next_offset_bytes)?, ValveData::EntityClass)
            .ok()?;
    }
    Some(nodes)
}
