#[cfg(test)]
pub(crate) mod tests;

use std::collections::BTreeMap;

use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::error::{Layout, SchemaBuilderError, ValveData};
use crate::layout::{equivalent, read_named, word_offsets};
use crate::memory::ProcessMemory;
use crate::valve_names::METADATA_NAME_PREFIX;

const DECLARED_TYPE_SEARCH_SIZE_BYTES: usize = 0x80;
const BACK_POINTER_SEARCH_SIZE_BYTES: usize = 0x40;
const COUNT_SEARCH_START_BYTES: usize = 0x18;
const COUNT_SEARCH_END_BYTES: usize = 0x40;
const COUNT_STEP_BYTES: usize = 2;
const LIST_SEARCH_START_BYTES: usize = 0x18;
const LIST_SEARCH_END_BYTES: usize = 0x80;
const TYPE_NAME_OFFSET_BYTES: usize = 0x08;

const SCHEMA_FIELD_RECORD_SIZE_BYTES: usize = 0x20;

const SCHEMA_METADATA_RECORD_SIZE_BYTES: usize = 0x10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SchemaClassLayout {
    pub declared_type_offset_bytes: usize,
    pub declared_type_back_offset_bytes: usize,
    pub field_count_offset_bytes: usize,
    pub field_list_offset_bytes: usize,
    pub metadata_count_offset_bytes: usize,
    pub metadata_list_offset_bytes: usize,
}

impl SchemaClassLayout {
    #[cfg(test)]
    pub(crate) fn find(
        memory: &impl ProcessMemory,
        infos: &[Address],
        declared_class_vtables: &[Address],
    ) -> Result<(Self, Vec<Address>), SchemaBuilderError> {
        Self::candidates(memory, infos, declared_class_vtables, None)
    }

    pub(crate) fn find_for_declared_type(
        memory: &impl ProcessMemory,
        infos: &[Address],
        declared_class_vtables: &[Address],
        declared_type_offsets_bytes: (usize, usize),
    ) -> Result<(Self, Vec<Address>), SchemaBuilderError> {
        Self::candidates(
            memory,
            infos,
            declared_class_vtables,
            Some(declared_type_offsets_bytes),
        )
    }

    pub(crate) fn fields(
        &self,
        memory: &impl ProcessMemory,
        info: Address,
    ) -> Option<Vec<Address>> {
        records(
            memory,
            info,
            self.field_count_offset_bytes,
            self.field_list_offset_bytes,
            SCHEMA_FIELD_RECORD_SIZE_BYTES,
        )
    }

    pub(crate) fn metadata(
        &self,
        memory: &impl ProcessMemory,
        info: Address,
    ) -> Option<Vec<Address>> {
        records(
            memory,
            info,
            self.metadata_count_offset_bytes,
            self.metadata_list_offset_bytes,
            SCHEMA_METADATA_RECORD_SIZE_BYTES,
        )
    }

    fn candidates(
        memory: &impl ProcessMemory,
        infos: &[Address],
        declared_class_vtables: &[Address],
        required_type_offsets_bytes: Option<(usize, usize)>,
    ) -> Result<(Self, Vec<Address>), SchemaBuilderError> {
        let mut candidates = Vec::new();
        for declared_type_offset_bytes in word_offsets(DECLARED_TYPE_SEARCH_SIZE_BYTES) {
            for declared_type_back_offset_bytes in word_offsets(BACK_POINTER_SEARCH_SIZE_BYTES) {
                if required_type_offsets_bytes.is_some_and(|offsets| {
                    offsets != (declared_type_offset_bytes, declared_type_back_offset_bytes)
                }) {
                    continue;
                }
                let classes = infos
                    .iter()
                    .copied()
                    .filter_map(|info| {
                        declared_class(
                            memory,
                            info,
                            declared_type_offset_bytes,
                            declared_type_back_offset_bytes,
                            declared_class_vtables,
                        )
                        .map(|declared| (info, declared))
                    })
                    .collect::<Vec<_>>();
                if classes.is_empty() {
                    continue;
                }
                let addresses = classes.iter().map(|(info, _)| *info).collect::<Vec<_>>();
                let metadata = list_pairs(
                    memory,
                    &addresses,
                    SCHEMA_METADATA_RECORD_SIZE_BYTES,
                    |record| {
                        read_named(memory, record, 0, ValveData::SchemaTypeInfo)
                            .is_some_and(|name| name.starts_with(METADATA_NAME_PREFIX))
                    },
                );
                let fields = list_pairs(
                    memory,
                    &addresses,
                    SCHEMA_FIELD_RECORD_SIZE_BYTES,
                    |record| {
                        read_named(memory, record, 0, ValveData::SchemaTypeInfo).is_some()
                            && schema_field_type_name(memory, record).is_some()
                    },
                );
                for metadata in &metadata {
                    for fields in &fields {
                        if metadata.count_offset_bytes == fields.count_offset_bytes
                            || metadata.list_offset_bytes == fields.list_offset_bytes
                        {
                            continue;
                        }
                        let layout = Self {
                            declared_type_offset_bytes,
                            declared_type_back_offset_bytes,
                            field_count_offset_bytes: fields.count_offset_bytes,
                            field_list_offset_bytes: fields.list_offset_bytes,
                            metadata_count_offset_bytes: metadata.count_offset_bytes,
                            metadata_list_offset_bytes: metadata.list_offset_bytes,
                        };
                        candidates.push((
                            (layout, addresses.clone()),
                            (
                                classes.clone(),
                                fields.records.clone(),
                                metadata.records.clone(),
                            ),
                        ));
                    }
                }
            }
        }
        equivalent(
            candidates,
            Layout::SchemaClass,
            |(layout, _)| layout.offsets(),
            |(classes, _, _)| classes.len(),
        )
    }

    fn offsets(&self) -> BTreeMap<&'static str, usize> {
        BTreeMap::from([
            ("declared_type", self.declared_type_offset_bytes),
            ("declared_type_back", self.declared_type_back_offset_bytes),
            ("field_count", self.field_count_offset_bytes),
            ("field_list", self.field_list_offset_bytes),
            ("metadata_count", self.metadata_count_offset_bytes),
            ("metadata_list", self.metadata_list_offset_bytes),
        ])
    }
}

struct RecordListCandidate {
    count_offset_bytes: usize,
    list_offset_bytes: usize,
    records: Vec<Vec<Address>>,
}

pub(crate) fn schema_field_type_name(
    memory: &impl ProcessMemory,
    record: Address,
) -> Option<String> {
    let schema_type = memory
        .pointer(record + POINTER_SIZE_BYTES, ValveData::SchemaTypeInfo)
        .ok()?;
    read_named(
        memory,
        schema_type,
        TYPE_NAME_OFFSET_BYTES,
        ValveData::SchemaTypeInfo,
    )
}

fn declared_class(
    memory: &impl ProcessMemory,
    info: Address,
    type_offset_bytes: usize,
    back_offset_bytes: usize,
    declared_class_vtables: &[Address],
) -> Option<Address> {
    let data = ValveData::SchemaTypeInfo;
    let declared = memory
        .pointer(info.checked_add(type_offset_bytes)?, data)
        .ok()
        .filter(|declared| !declared.is_null())?;
    let vtable = memory.pointer(declared, data).ok()?;
    (declared_class_vtables.contains(&vtable)
        && read_named(memory, declared, TYPE_NAME_OFFSET_BYTES, data)?
            == read_named(memory, info, TYPE_NAME_OFFSET_BYTES, data)?
        && memory
            .pointer(declared.checked_add(back_offset_bytes)?, data)
            .ok()
            == Some(info))
    .then_some(declared)
}

fn list_pairs(
    memory: &impl ProcessMemory,
    classes: &[Address],
    record_size_bytes: usize,
    is_record: impl Fn(Address) -> bool,
) -> Vec<RecordListCandidate> {
    let mut candidates = Vec::new();
    for count_offset_bytes in
        (COUNT_SEARCH_START_BYTES..COUNT_SEARCH_END_BYTES).step_by(COUNT_STEP_BYTES)
    {
        for list_offset_bytes in
            (LIST_SEARCH_START_BYTES..LIST_SEARCH_END_BYTES).step_by(POINTER_SIZE_BYTES)
        {
            let records: Option<Vec<_>> = classes
                .iter()
                .map(|info| {
                    records(
                        memory,
                        *info,
                        count_offset_bytes,
                        list_offset_bytes,
                        record_size_bytes,
                    )
                    .filter(|records| records.iter().copied().all(&is_record))
                })
                .collect();
            if let Some(records) = records
                && records.iter().any(|records| !records.is_empty())
            {
                candidates.push(RecordListCandidate {
                    count_offset_bytes,
                    list_offset_bytes,
                    records,
                });
            }
        }
    }
    candidates
}

fn records(
    memory: &impl ProcessMemory,
    info: Address,
    count_offset_bytes: usize,
    list_offset_bytes: usize,
    record_size_bytes: usize,
) -> Option<Vec<Address>> {
    let record_count = memory
        .bytes::<2>(
            info.checked_add(count_offset_bytes)?,
            ValveData::SchemaTypeInfo,
        )
        .ok()?;
    let record_count = usize::from(u16::from_le_bytes(record_count));
    if record_count == 0 {
        return Some(Vec::new());
    }
    let list = memory
        .pointer(
            info.checked_add(list_offset_bytes)?,
            ValveData::SchemaTypeInfo,
        )
        .ok()
        .filter(|list| !list.is_null())?;
    list.checked_add(record_count.checked_mul(record_size_bytes)?)?;
    (0..record_count)
        .map(|index| list.checked_add(index.checked_mul(record_size_bytes)?))
        .collect()
}
