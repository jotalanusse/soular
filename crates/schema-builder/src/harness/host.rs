use std::ffi::{CStr, CString};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::SchemaBuilderError;

use super::loader::allocate_inert_object;

const INERT_VTABLE_SLOT_COUNT: usize = 1024;

static INTERFACES: Mutex<InterfaceTable> = Mutex::new(InterfaceTable::new());
static INERT_VTABLE: OnceLock<Vec<usize>> = OnceLock::new();

struct InterfaceTable {
    offered: Vec<(CString, usize)>,
    should_answer_unknown_with_inert_objects: bool,
    inert_objects: Vec<(CString, usize)>,
    shared_inert_object: Option<usize>,
}

impl InterfaceTable {
    const fn new() -> Self {
        Self {
            offered: Vec::new(),
            should_answer_unknown_with_inert_objects: false,
            inert_objects: Vec::new(),
            shared_inert_object: None,
        }
    }
}

pub(super) fn offer(name: &CStr, interface: usize) {
    interfaces().offered.push((name.to_owned(), interface));
}

pub(super) fn answer_unknown_with_inert_objects() {
    interfaces().should_answer_unknown_with_inert_objects = true;
}

pub(super) fn interface(name: &CStr) -> usize {
    let mut table = interfaces();
    if let Some((_, interface)) = table
        .offered
        .iter()
        .find(|(offered, _)| offered.as_c_str() == name)
    {
        return *interface;
    }
    if !table.should_answer_unknown_with_inert_objects {
        return 0;
    }
    if let Some((_, object)) = table
        .inert_objects
        .iter()
        .find(|(inert, _)| inert.as_c_str() == name)
    {
        return *object;
    }
    let Ok(object) = allocate_inert_object(inert_vtable()) else {
        return 0;
    };
    table.inert_objects.push((name.to_owned(), object));
    object
}

pub(super) fn inert_interface_names() -> Vec<String> {
    interfaces()
        .inert_objects
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect()
}

pub(super) fn prepare_inert_objects() -> Result<(), SchemaBuilderError> {
    let object = allocate_inert_object(inert_vtable())?;
    interfaces().shared_inert_object = Some(object);
    Ok(())
}

extern "C" fn inert_method() -> usize {
    interfaces().shared_inert_object.unwrap_or(0)
}

fn inert_vtable() -> usize {
    INERT_VTABLE
        .get_or_init(|| vec![inert_method as *const () as usize; INERT_VTABLE_SLOT_COUNT])
        .as_ptr() as usize
}

fn interfaces() -> MutexGuard<'static, InterfaceTable> {
    INTERFACES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
