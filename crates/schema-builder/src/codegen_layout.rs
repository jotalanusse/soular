#[cfg(test)]
pub(crate) mod tests;

use std::collections::{BTreeMap, HashSet};

use soular_definitions::ClassTypes;

use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::codegen_reader::field_types;
use crate::error::{Layout, SchemaBuilderError, SchemaBuilderLimitKind, ValveData};
use crate::field_flags::{FIELD_FLAG_COUNT, FIXED_ARRAY_FLAG_INDEX, is_composite};
#[cfg(test)]
use crate::layout::equivalent;
use crate::layout::{ENTITY_CLASS_SEARCH_SIZE_BYTES, EntityClassNode, read_named, word_offsets};
use crate::memory::ProcessMemory;

const INTEGER_SIZE_BYTES: usize = 4;
const INTEGER_STEP_BYTES: usize = 4;
const CLASS_NAME_SEARCH_SIZE_BYTES: usize = 0x40;
const CLASS_LIST_SEARCH_SIZE_BYTES: usize = 0x100;
const FIELD_SEARCH_SIZE_BYTES: usize = 0x200;
const TYPE_NAME_COUNT: usize = 3;

pub(crate) const MAX_FIELDS: usize = 4096;

pub(crate) const MAX_PARENTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CodegenClassLayout {
    pub class_info_offset_bytes: usize,
    pub name_offset_bytes: usize,
}

impl CodegenClassLayout {
    pub(crate) fn candidates(
        memory: &impl ProcessMemory,
        classes: &[(EntityClassNode, String)],
    ) -> Vec<Self> {
        let mut candidates = Vec::new();
        for class_info_offset_bytes in word_offsets(ENTITY_CLASS_SEARCH_SIZE_BYTES) {
            for name_offset_bytes in word_offsets(CLASS_NAME_SEARCH_SIZE_BYTES) {
                let all_named = !classes.is_empty()
                    && classes.iter().all(|(class, name)| {
                        memory
                            .pointer(
                                class.address + class_info_offset_bytes,
                                ValveData::EntityClass,
                            )
                            .ok()
                            .filter(|info| !info.is_null() && *info != class.class_info)
                            .and_then(|info| {
                                read_named(memory, info, name_offset_bytes, ValveData::ClassInfo)
                            })
                            .as_ref()
                            == Some(name)
                    });
                if all_named {
                    candidates.push((class_info_offset_bytes, name_offset_bytes));
                }
            }
        }
        candidates
            .into_iter()
            .map(|(class_info_offset_bytes, name_offset_bytes)| Self {
                class_info_offset_bytes,
                name_offset_bytes,
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CodegenLayout {
    pub class: CodegenClassLayout,
    pub field_list_offset_bytes: usize,
    pub parent_list_offset_bytes: usize,
    pub field: CodegenFieldLayout,
}

impl CodegenLayout {
    #[cfg(test)]
    pub(crate) fn find(
        memory: &impl ProcessMemory,
        class: CodegenClassLayout,
        class_infos: &[Address],
    ) -> Result<Self, SchemaBuilderError> {
        equivalent(
            Self::interpretations(memory, class, class_infos, None)?,
            Layout::CodegenClasses,
            Self::offsets,
            Vec::len,
        )
    }

    pub(crate) fn interpretations(
        memory: &impl ProcessMemory,
        class: CodegenClassLayout,
        class_infos: &[Address],
        network_name_offset_bytes: Option<usize>,
    ) -> Result<Vec<(Self, Vec<ClassTypes>)>, SchemaBuilderError> {
        let mut interpretations = Vec::new();
        let mut failure = None;
        for field_list_offset_bytes in after(class.name_offset_bytes, CLASS_LIST_SEARCH_SIZE_BYTES)
        {
            let Some(field_lists) = lists_at(
                memory,
                class_infos,
                field_list_offset_bytes,
                SchemaBuilderLimitKind::Fields,
                MAX_FIELDS,
            ) else {
                continue;
            };
            if field_lists.iter().all(|(_, fields)| fields.is_empty()) {
                continue;
            }
            for owner_offset_bytes in word_offsets(FIELD_SEARCH_SIZE_BYTES) {
                let shape = ClassInfoShape {
                    name_offset_bytes: class.name_offset_bytes,
                    field_list_offset_bytes,
                    owner_offset_bytes,
                };
                if !field_lists
                    .iter()
                    .all(|(info, _)| shape.is_class_info(memory, *info))
                {
                    continue;
                }
                let parents = after(
                    field_list_offset_bytes + POINTER_SIZE_BYTES,
                    CLASS_LIST_SEARCH_SIZE_BYTES,
                )
                .filter(|offset| {
                    lists_at(
                        memory,
                        class_infos,
                        *offset,
                        SchemaBuilderLimitKind::Parents,
                        MAX_PARENTS,
                    )
                    .is_some_and(|lists| {
                        lists.iter().any(|(_, parents)| !parents.is_empty())
                            && lists.iter().all(|(info, parents)| {
                                parents.iter().all(|parent| {
                                    parent != info && shape.is_class_info(memory, *parent)
                                })
                            })
                    })
                })
                .collect::<Vec<_>>();
                if parents.is_empty() {
                    continue;
                }
                let mut fields = match CodegenFieldLayout::candidates(memory, shape, &field_lists) {
                    Ok(fields) => fields,
                    Err(error) => {
                        failure.get_or_insert(error);
                        continue;
                    }
                };
                if let Some(offset_bytes) = network_name_offset_bytes {
                    fields.retain(|field| field.network_name_offset_bytes == offset_bytes);
                }
                for parent_list_offset_bytes in parents {
                    for field in &fields {
                        let layout = Self {
                            class,
                            field_list_offset_bytes,
                            parent_list_offset_bytes,
                            field: *field,
                        };
                        if let Ok(types) = field_types(memory, &layout, class_infos) {
                            interpretations.push((layout, types));
                        }
                    }
                }
            }
        }
        if interpretations.is_empty() {
            return Err(failure.unwrap_or_else(|| not_found(Layout::CodegenClasses)));
        }
        Ok(interpretations)
    }

    pub(crate) fn offsets(&self) -> BTreeMap<&'static str, usize> {
        BTreeMap::from([
            ("class_info", self.class.class_info_offset_bytes),
            ("class_name", self.class.name_offset_bytes),
            ("field_list", self.field_list_offset_bytes),
            ("parent_list", self.parent_list_offset_bytes),
            ("field_name", self.field.name_offset_bytes),
            ("type_names", self.field.type_names_offset_bytes),
            ("owner", self.field.owner_offset_bytes),
            ("network_name", self.field.network_name_offset_bytes),
            ("nested_class", self.field.nested_class_offset_bytes),
            ("type_override", self.field.type_override_offset_bytes),
            ("array_length", self.field.fixed_array_length_offset_bytes),
            ("flags", self.field.flags_offset_bytes),
        ])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CodegenFieldLayout {
    pub name_offset_bytes: usize,
    pub type_names_offset_bytes: usize,
    pub owner_offset_bytes: usize,
    pub network_name_offset_bytes: usize,
    pub nested_class_offset_bytes: usize,
    pub type_override_offset_bytes: usize,
    pub fixed_array_length_offset_bytes: usize,
    pub flags_offset_bytes: usize,
}

impl CodegenFieldLayout {
    fn candidates(
        memory: &impl ProcessMemory,
        class_info: ClassInfoShape,
        field_lists: &[(Address, Vec<Address>)],
    ) -> Result<Vec<Self>, SchemaBuilderError> {
        let search = FieldSearch {
            memory,
            class_info,
            field_lists,
            fields: field_lists
                .iter()
                .flat_map(|(_, fields)| fields.iter().copied())
                .collect(),
        };
        let names = search.names();
        if names.is_empty() {
            return Err(not_found(Layout::CodegenFieldName));
        }
        let flags = search.flags();
        if flags.is_empty() {
            return Err(not_found(Layout::CodegenFieldFlags));
        }
        let mut candidates = Vec::new();
        for name_offset_bytes in names {
            for flags_offset_bytes in &flags {
                for nested_class_offset_bytes in
                    search.nested_classes(name_offset_bytes, *flags_offset_bytes)
                {
                    let network_names = search
                        .members_before_flags(*flags_offset_bytes)
                        .filter(|offset| {
                            *offset < nested_class_offset_bytes && search.is_optional_text(*offset)
                        })
                        .collect::<Vec<_>>();
                    let overrides = search
                        .members_before_flags(*flags_offset_bytes)
                        .filter(|offset| {
                            *offset > nested_class_offset_bytes
                                && search.is_optional_text(*offset)
                                && search.is_optional_text(offset + POINTER_SIZE_BYTES)
                        })
                        .collect::<Vec<_>>();
                    for network_name_offset_bytes in &network_names {
                        for type_override_offset_bytes in &overrides {
                            candidates.push(Self {
                                name_offset_bytes,
                                type_names_offset_bytes: name_offset_bytes + POINTER_SIZE_BYTES,
                                owner_offset_bytes: class_info.owner_offset_bytes,
                                network_name_offset_bytes: *network_name_offset_bytes,
                                nested_class_offset_bytes,
                                type_override_offset_bytes: *type_override_offset_bytes,
                                fixed_array_length_offset_bytes: flags_offset_bytes
                                    - INTEGER_SIZE_BYTES,
                                flags_offset_bytes: *flags_offset_bytes,
                            });
                        }
                    }
                }
            }
        }
        if candidates.is_empty() {
            return Err(not_found(Layout::CodegenClasses));
        }
        Ok(candidates)
    }
}

struct FieldSearch<'search, Memory> {
    memory: &'search Memory,
    class_info: ClassInfoShape,
    field_lists: &'search [(Address, Vec<Address>)],
    fields: Vec<Address>,
}

impl<Memory: ProcessMemory> FieldSearch<'_, Memory> {
    fn names(&self) -> Vec<usize> {
        word_offsets(self.class_info.owner_offset_bytes)
            .filter(|name_offset_bytes| {
                self.has_distinct_names(*name_offset_bytes)
                    && (1..=TYPE_NAME_COUNT).all(|index| {
                        self.is_text_or_null(name_offset_bytes + index * POINTER_SIZE_BYTES)
                    })
            })
            .collect()
    }

    fn flags(&self) -> Vec<usize> {
        (self.class_info.owner_offset_bytes + POINTER_SIZE_BYTES..FIELD_SEARCH_SIZE_BYTES)
            .step_by(INTEGER_STEP_BYTES)
            .filter(|flags_offset_bytes| self.are_flags(*flags_offset_bytes))
            .collect()
    }

    fn nested_classes(&self, name_offset_bytes: usize, flags_offset_bytes: usize) -> Vec<usize> {
        let encoded_type_offset_bytes = name_offset_bytes + TYPE_NAME_COUNT * POINTER_SIZE_BYTES;
        self.members_before_flags(flags_offset_bytes)
            .filter(|offset_bytes| {
                self.is_nested_class(*offset_bytes, flags_offset_bytes, encoded_type_offset_bytes)
            })
            .collect()
    }

    fn members_before_flags(
        &self,
        flags_offset_bytes: usize,
    ) -> impl Iterator<Item = usize> + use<Memory> {
        (self.class_info.owner_offset_bytes + POINTER_SIZE_BYTES
            ..flags_offset_bytes - INTEGER_SIZE_BYTES)
            .step_by(POINTER_SIZE_BYTES)
    }

    fn has_distinct_names(&self, name_offset_bytes: usize) -> bool {
        self.field_lists.iter().all(|(_, class_fields)| {
            let names: Option<Vec<String>> = class_fields
                .iter()
                .map(|field| {
                    read_named(self.memory, *field, name_offset_bytes, ValveData::FieldInfo)
                })
                .collect();
            names.is_some_and(|names| names.iter().collect::<HashSet<_>>().len() == names.len())
        })
    }

    fn are_flags(&self, flags_offset_bytes: usize) -> bool {
        let mut has_array = false;
        let all_consistent = self.fields.iter().all(|field| {
            let mut flags = [0; FIELD_FLAG_COUNT];
            let Ok(element_count) = self.memory.i32(
                *field + (flags_offset_bytes - INTEGER_SIZE_BYTES),
                ValveData::FieldInfo,
            ) else {
                return false;
            };
            has_array |= element_count > 0;
            self.memory.read(*field + flags_offset_bytes, &mut flags)
                && flags.iter().all(|flag| *flag <= 1)
                && element_count >= 0
                && (flags[FIXED_ARRAY_FLAG_INDEX] == 1) == (element_count > 0)
        });
        all_consistent && has_array
    }

    fn is_nested_class(
        &self,
        offset_bytes: usize,
        flags_offset_bytes: usize,
        encoded_type_offset_bytes: usize,
    ) -> bool {
        let mut has_nested = false;
        let all_consistent = self.fields.iter().all(|field| {
            let Some(is_composite) = is_composite_type(self.memory, *field + flags_offset_bytes)
            else {
                return false;
            };
            match self
                .memory
                .pointer(*field + offset_bytes, ValveData::FieldInfo)
            {
                Ok(nested) if nested.is_null() => !is_composite,
                Ok(nested) => {
                    has_nested = true;
                    is_composite
                        && self.class_info.is_class_info(self.memory, nested)
                        && read_named(
                            self.memory,
                            nested,
                            self.class_info.name_offset_bytes,
                            ValveData::ClassInfo,
                        ) == read_named(
                            self.memory,
                            *field,
                            encoded_type_offset_bytes,
                            ValveData::FieldInfo,
                        )
                }
                Err(_) => false,
            }
        });
        all_consistent && has_nested
    }

    fn is_optional_text(&self, offset_bytes: usize) -> bool {
        self.is_text_or_null(offset_bytes)
            && self.fields.iter().any(|field| {
                read_named(self.memory, *field, offset_bytes, ValveData::FieldInfo).is_some()
            })
    }

    fn is_text_or_null(&self, offset_bytes: usize) -> bool {
        self.fields.iter().all(|field| {
            self.memory
                .named(*field + offset_bytes, ValveData::FieldInfo)
                .is_ok()
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct ClassInfoShape {
    name_offset_bytes: usize,
    field_list_offset_bytes: usize,
    owner_offset_bytes: usize,
}

impl ClassInfoShape {
    fn is_class_info(self, memory: &impl ProcessMemory, info: Address) -> bool {
        let Some(name) = memory
            .pointer(info + self.name_offset_bytes, ValveData::ClassInfo)
            .ok()
            .filter(|name| memory.read_c_string(*name).is_some())
        else {
            return false;
        };
        memory
            .pointer_list(
                info + self.field_list_offset_bytes,
                SchemaBuilderLimitKind::Fields,
                MAX_FIELDS,
                ValveData::ClassInfo,
            )
            .is_ok_and(|fields| {
                fields.iter().all(|field| {
                    memory
                        .pointer(*field + self.owner_offset_bytes, ValveData::FieldInfo)
                        .ok()
                        == Some(name)
                })
            })
    }
}

fn is_composite_type(memory: &impl ProcessMemory, flags_address: Address) -> Option<bool> {
    let flags = memory
        .bytes::<FIELD_FLAG_COUNT>(flags_address, ValveData::FieldInfo)
        .ok()?;
    Some(is_composite(&flags))
}

fn lists_at(
    memory: &impl ProcessMemory,
    class_infos: &[Address],
    list_offset_bytes: usize,
    kind: SchemaBuilderLimitKind,
    limit: usize,
) -> Option<Vec<(Address, Vec<Address>)>> {
    class_infos
        .iter()
        .map(|info| {
            let list = memory
                .pointer_list(*info + list_offset_bytes, kind, limit, ValveData::ClassInfo)
                .ok()?;
            Some((*info, list))
        })
        .collect()
}

fn after(offset_bytes: usize, search_size_bytes: usize) -> impl Iterator<Item = usize> {
    (offset_bytes + POINTER_SIZE_BYTES..offset_bytes + search_size_bytes)
        .step_by(POINTER_SIZE_BYTES)
}

fn not_found(layout: Layout) -> SchemaBuilderError {
    SchemaBuilderError::LayoutNotFound {
        layout,
        candidate_count: 0,
    }
}
