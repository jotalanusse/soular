use std::collections::BTreeSet;

use crate::error::ImageProblem;

use super::{LibraryImage, POINTER_SIZE_BYTES, Rva, positions_of, read_array};

const TYPE_NAME_OFFSET_BYTES: u32 = 16;
const OBJECT_LOCATOR_SIZE_BYTES: usize = 24;
const OBJECT_LOCATOR_TYPE_OFFSET_BYTES: usize = 12;
const MAX_RTTI_NAME_SIZE_BYTES: usize = 4096;
const MAX_BASE_CLASS_COUNT: usize = 128;
const MAX_VTABLE_FUNCTION_COUNT: usize = 256;

#[derive(Debug)]
pub(crate) struct RttiCandidate {
    pub(crate) name_rva: Rva,
    pub(crate) name: String,
    pub(crate) class: Result<RttiClass, ImageProblem>,
}

#[derive(Debug)]
pub(crate) struct RttiClass {
    pub(crate) type_descriptor: Rva,
    pub(crate) hierarchy_rvas: Vec<Rva>,
    pub(crate) base_type_names: Vec<String>,
    pub(crate) subobjects: Vec<RttiSubobject>,
}

#[derive(Debug)]
pub(crate) struct RttiSubobject {
    pub(crate) locator: Rva,
    pub(crate) offset_bytes: u32,
    pub(crate) constructor_displacement_bytes: u32,
    pub(crate) vtable: Rva,
    pub(crate) functions: Vec<Rva>,
}

impl LibraryImage {
    pub(crate) fn rtti_candidates(&self, prefix: &str) -> Vec<RttiCandidate> {
        let mut candidates = Vec::new();
        for section in self
            .sections
            .iter()
            .filter(|section| !section.is_executable)
        {
            let Some(bytes) = self.bytes.get(section.file_backed_range.clone()) else {
                continue;
            };
            for position in positions_of(bytes, prefix.as_bytes()) {
                let Some(name_rva) = u32::try_from(section.file_backed_range.start + position)
                    .ok()
                    .map(Rva)
                else {
                    continue;
                };
                let Some(name) = self.c_string(name_rva, MAX_RTTI_NAME_SIZE_BYTES) else {
                    continue;
                };
                candidates.push(RttiCandidate {
                    name_rva,
                    name: name.to_owned(),
                    class: self.rtti_class(name_rva),
                });
            }
        }
        candidates.sort_by_key(|candidate| candidate.name_rva);
        candidates
    }

    fn rtti_class(&self, name_rva: Rva) -> Result<RttiClass, ImageProblem> {
        let type_descriptor = name_rva
            .0
            .checked_sub(TYPE_NAME_OFFSET_BYTES)
            .map(Rva)
            .ok_or(ImageProblem::InvalidTypeDescriptor { name_rva })?;
        if self.pointer_in_slot(type_descriptor).is_none() {
            return Err(ImageProblem::InvalidTypeDescriptor { name_rva });
        }
        let mut subobjects = Vec::new();
        let mut hierarchies = BTreeSet::new();
        let mut base_names = None;
        for locator in self.object_locators(type_descriptor) {
            let record = self
                .file_backed_bytes(locator, OBJECT_LOCATOR_SIZE_BYTES)
                .ok_or(ImageProblem::InvalidObjectLocator { locator })?;
            if u32_at(record, 0) != Some(1) || u32_at(record, 20) != Some(locator.0) {
                return Err(ImageProblem::InvalidObjectLocator { locator });
            }
            let hierarchy = u32_at(record, 16)
                .map(Rva)
                .ok_or(ImageProblem::InvalidObjectLocator { locator })?;
            let names = self.hierarchy_names(hierarchy, type_descriptor)?;
            if let Some(earlier) = &base_names
                && *earlier != names
            {
                return Err(ImageProblem::InvalidClassHierarchy { hierarchy });
            }
            base_names = Some(names);
            hierarchies.insert(hierarchy);
            for pointer in self.pointers_to(locator) {
                let vtable = pointer
                    .slot
                    .checked_add(POINTER_SIZE_BYTES)
                    .ok_or(ImageProblem::InvalidObjectLocator { locator })?;
                let functions = self.bounded_vtable(vtable)?;
                if !functions.is_empty() {
                    subobjects.push(RttiSubobject {
                        locator,
                        offset_bytes: u32_at(record, 4)
                            .ok_or(ImageProblem::InvalidObjectLocator { locator })?,
                        constructor_displacement_bytes: u32_at(record, 8)
                            .ok_or(ImageProblem::InvalidObjectLocator { locator })?,
                        vtable,
                        functions,
                    });
                }
            }
        }
        if subobjects.is_empty() {
            return Err(ImageProblem::MissingRttiVtable { type_descriptor });
        }
        subobjects.sort_by_key(|subobject| subobject.vtable);
        Ok(RttiClass {
            type_descriptor,
            hierarchy_rvas: hierarchies.into_iter().collect(),
            base_type_names: base_names.unwrap_or_default(),
            subobjects,
        })
    }

    fn object_locators(&self, type_descriptor: Rva) -> Vec<Rva> {
        let mut locators = BTreeSet::new();
        for section in self
            .sections
            .iter()
            .filter(|section| !section.is_executable)
        {
            let Some(bytes) = self.bytes.get(section.file_backed_range.clone()) else {
                continue;
            };
            for position in positions_of(bytes, &type_descriptor.0.to_le_bytes()) {
                let Some(locator) = (section.file_backed_range.start + position)
                    .checked_sub(OBJECT_LOCATOR_TYPE_OFFSET_BYTES)
                    .and_then(|position| u32::try_from(position).ok())
                    .map(Rva)
                else {
                    continue;
                };
                if locator.0 % 4 == 0 && !self.pointers_to(locator).is_empty() {
                    locators.insert(locator);
                }
            }
        }
        locators.into_iter().collect()
    }

    fn hierarchy_names(
        &self,
        hierarchy: Rva,
        type_descriptor: Rva,
    ) -> Result<Vec<String>, ImageProblem> {
        let invalid = ImageProblem::InvalidClassHierarchy { hierarchy };
        let record = self.file_backed_bytes(hierarchy, 16).ok_or(invalid)?;
        if u32_at(record, 0) != Some(0)
            || u32_at(record, 4).is_none_or(|attributes| attributes & !7 != 0)
        {
            return Err(invalid);
        }
        let base_class_count = u32_at(record, 8)
            .and_then(|base_class_count| usize::try_from(base_class_count).ok())
            .filter(|base_class_count| {
                *base_class_count > 0 && *base_class_count <= MAX_BASE_CLASS_COUNT
            })
            .ok_or(invalid)?;
        let array = u32_at(record, 12).map(Rva).ok_or(invalid)?;
        let bytes = self
            .file_backed_bytes(array, base_class_count * 4)
            .ok_or(invalid)?;
        let mut names = Vec::with_capacity(base_class_count);
        for index in 0..base_class_count {
            let base = u32_at(bytes, index * 4).map(Rva).ok_or(invalid)?;
            let base_record = self.file_backed_bytes(base, 28).ok_or(invalid)?;
            let descriptor = u32_at(base_record, 0).map(Rva).ok_or(invalid)?;
            if index == 0 && descriptor != type_descriptor {
                return Err(invalid);
            }
            let name = descriptor
                .checked_add(TYPE_NAME_OFFSET_BYTES)
                .and_then(|position| self.c_string(position, MAX_RTTI_NAME_SIZE_BYTES))
                .filter(|name| name.starts_with(".?AV") || name.starts_with(".?AU"))
                .ok_or(invalid)?;
            if self.pointer_in_slot(descriptor).is_none() {
                return Err(invalid);
            }
            names.push(name.to_owned());
        }
        Ok(names)
    }

    fn bounded_vtable(&self, vtable: Rva) -> Result<Vec<Rva>, ImageProblem> {
        let mut functions = Vec::new();
        let mut slot = vtable;
        while let Some(target) = self.pointer_in_slot(slot) {
            if !self.is_executable(target) || self.file_backed_bytes(target, 1).is_none() {
                break;
            }
            if functions.len() == MAX_VTABLE_FUNCTION_COUNT {
                return Err(ImageProblem::InvalidRttiVtable { vtable });
            }
            functions.push(target);
            slot = slot
                .checked_add(POINTER_SIZE_BYTES)
                .ok_or(ImageProblem::InvalidRttiVtable { vtable })?;
        }
        Ok(functions)
    }
}

fn u32_at(bytes: &[u8], position: usize) -> Option<u32> {
    read_array(bytes, position).map(u32::from_le_bytes)
}
