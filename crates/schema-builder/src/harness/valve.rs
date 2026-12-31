#![expect(
    unsafe_code,
    reason = "running Valve's builder means calling its functions and reading its structs; every read is checked first"
)]

pub(super) mod oracle;

use std::ffi::{CStr, c_char};
use std::num::NonZeroUsize;

use super::host;
use super::loader::is_readable;
use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::anchors::VtableSlot;
use crate::error::{SchemaBuilderError, SchemaBuilderLimitKind, ValveCall, ValveData};
use crate::memory::{MAX_STRING_SIZE_BYTES, ProcessMemory};
use crate::messages::{SERIALIZE_SLOP_BYTES, send_tables_buffer_size_bytes};

const APP_SYSTEM_CONNECT_SLOT: VtableSlot = VtableSlot(0);
const APP_SYSTEM_INIT_SLOT: VtableSlot = VtableSlot(3);
const MESSAGE_NEW_SLOT: VtableSlot = VtableSlot(2);
const MESSAGE_BYTE_SIZE_SLOT: VtableSlot = VtableSlot(7);
const MESSAGE_SERIALIZE_SLOT: VtableSlot = VtableSlot(11);
const ALIAS_REGISTRATION_SCRATCH_BYTES: usize = 4096;
const COORDINATE_ENCODING_INTEGER_COUNT: usize = 12;

#[derive(Debug, Clone, Copy)]
pub(super) struct LiveMemory;

impl ProcessMemory for LiveMemory {
    fn read(&self, address: Address, bytes: &mut [u8]) -> bool {
        if !is_readable(address.0, bytes.len()) {
            return false;
        }
        let source = unsafe { std::slice::from_raw_parts(address.0 as *const u8, bytes.len()) };
        bytes.copy_from_slice(source);
        true
    }

    fn read_c_string(&self, address: Address) -> Option<String> {
        let mut bytes = Vec::new();
        for offset in 0..MAX_STRING_SIZE_BYTES {
            let mut byte = [0];
            if !self.read(address.checked_add(offset)?, &mut byte) {
                return None;
            }
            let [byte] = byte;
            if byte == 0 {
                return String::from_utf8(bytes).ok();
            }
            if !(byte.is_ascii_graphic() || byte == b' ') {
                return None;
            }
            bytes.push(byte);
        }
        None
    }
}

#[repr(C)]
pub(super) struct UtlVector<Element> {
    element_count: i32,
    padding: i32,
    memory: *const Element,
    allocated: i32,
    grow: i32,
}

impl<Element> UtlVector<Element> {
    pub(super) fn of(elements: &[Element]) -> Result<Self, SchemaBuilderError> {
        let element_count =
            i32::try_from(elements.len()).map_err(|_| SchemaBuilderError::LimitExceeded {
                kind: SchemaBuilderLimitKind::VectorElements,
                value: elements.len(),
                limit: i32::MAX.unsigned_abs() as usize,
            })?;
        Ok(Self {
            element_count,
            padding: 0,
            memory: elements.as_ptr(),
            allocated: element_count,
            grow: 0,
        })
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct SerializerEntry {
    pub(super) name: *const c_char,
    pub(super) symbol: usize,
    pub(super) handle: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct AliasParameters {
    pub(super) width_bits: i32,
    pub(super) encode_flags: i32,
    pub(super) low: f32,
    pub(super) high: f32,
    pub(super) validate: u8,
    padding: [u8; 7],
}

#[repr(C)]
struct SerializeStream {
    end: *mut u8,
    buffer_end: *mut u8,
    buffer: [u8; 32],
    stream: usize,
    flags: [u8; 8],
}

#[repr(C, align(16))]
struct Scratch([u8; ALIAS_REGISTRATION_SCRATCH_BYTES]);

type CreateInterface = unsafe extern "C" fn(*const c_char, *mut i32) -> usize;

type Connect = unsafe extern "C" fn(usize, CreateInterface) -> u8;

type Init = unsafe extern "C" fn(usize) -> i32;

type InstallSchemaBindings = unsafe extern "C" fn(*const c_char, usize);

type CreateEntitySystem = unsafe extern "C" fn(*const c_char, i32, i32, i32);

type BuildNetworking = unsafe extern "C" fn(usize, i32, *const UtlVector<usize>, usize, u64);

type Constructor = unsafe extern "C" fn(*mut Scratch) -> usize;

type Aliases = unsafe extern "C" fn() -> i32;

type AliasAt = unsafe extern "C" fn(i32, *mut *const c_char, *mut AliasParameters) -> u8;

type ObjectToPointer = unsafe extern "C" fn(usize) -> usize;

type MessageNew = unsafe extern "C" fn(*const usize, usize) -> usize;

type WriteSerializerInfos =
    unsafe extern "C" fn(usize, *const UtlVector<SerializerEntry>, usize) -> u8;

type Serialize = unsafe extern "C" fn(usize, *mut u8, *mut SerializeStream) -> *mut u8;

pub(super) fn vtable_entry(
    object: usize,
    slot: VtableSlot,
) -> Result<NonZeroUsize, SchemaBuilderError> {
    slot_entry(
        LiveMemory.pointer(Address(object), ValveData::Vtable)?,
        slot,
    )
}

pub(super) fn create_interface(factory: NonZeroUsize, name: &CStr) -> Option<usize> {
    let factory: CreateInterface = unsafe { function(factory) };
    let interface = unsafe { factory(name.as_ptr(), std::ptr::null_mut()) };
    (interface != 0).then_some(interface)
}

pub(super) fn connect(system: usize, factory: NonZeroUsize) -> Result<bool, SchemaBuilderError> {
    let connect: Connect = unsafe { function(vtable_entry(system, APP_SYSTEM_CONNECT_SLOT)?) };
    let factory: CreateInterface = unsafe { function(factory) };
    Ok(unsafe { connect(system, factory) } != 0)
}

pub(super) fn connect_with_host_factory(system: usize) -> Result<bool, SchemaBuilderError> {
    let connect: Connect = unsafe { function(vtable_entry(system, APP_SYSTEM_CONNECT_SLOT)?) };
    Ok(unsafe { connect(system, host_factory) } != 0)
}

pub(super) fn init(system: usize) -> Result<i32, SchemaBuilderError> {
    let init: Init = unsafe { function(vtable_entry(system, APP_SYSTEM_INIT_SLOT)?) };
    Ok(unsafe { init(system) })
}

pub(super) fn install_schema_bindings(
    install: NonZeroUsize,
    interface_name: &CStr,
    schema_system: usize,
) {
    let install: InstallSchemaBindings = unsafe { function(install) };
    unsafe { install(interface_name.as_ptr(), schema_system) };
}

pub(super) fn create_entity_system(create: NonZeroUsize, name: &CStr) {
    let create: CreateEntitySystem = unsafe { function(create) };
    unsafe { create(name.as_ptr(), 0, 0, 0) };
}

pub(super) fn build_entity_networking(
    build: NonZeroUsize,
    classes: &[usize],
) -> Result<(), SchemaBuilderError> {
    let build: BuildNetworking = unsafe { function(build) };
    let classes = UtlVector::of(classes)?;
    unsafe { build(0, 0, &raw const classes, 0, 0) };
    Ok(())
}

pub(super) fn run_alias_registration(constructor: NonZeroUsize) {
    let constructor: Constructor = unsafe { function(constructor) };
    let mut scratch = Box::new(Scratch([0; ALIAS_REGISTRATION_SCRATCH_BYTES]));
    unsafe { constructor(&raw mut *scratch) };
}

pub(super) fn alias_count(function_address: NonZeroUsize) -> i32 {
    let alias_count_function: Aliases = unsafe { function(function_address) };
    unsafe { alias_count_function() }
}

pub(super) fn alias_at(
    getter: NonZeroUsize,
    index: i32,
) -> Result<(String, AliasParameters), SchemaBuilderError> {
    let alias_at: AliasAt = unsafe { function(getter) };
    let mut name: *const c_char = std::ptr::null();
    let mut parameters = AliasParameters::default();
    let found = unsafe { alias_at(index, &raw mut name, &raw mut parameters) };
    if found == 0 {
        return Err(SchemaBuilderError::UnexpectedData {
            data: ValveData::QuantizedFloatAlias,
            address: Address(getter.get()),
        });
    }
    let name = LiveMemory.c_string(Address(name as usize), ValveData::QuantizedFloatAlias)?;
    Ok((name, parameters))
}

pub(super) fn coordinate_encoding(
    network_messages: usize,
    getter: VtableSlot,
) -> Result<[i32; COORDINATE_ENCODING_INTEGER_COUNT], SchemaBuilderError> {
    let getter: ObjectToPointer = unsafe { function(vtable_entry(network_messages, getter)?) };
    let state = unsafe { getter(network_messages) };
    let bytes = LiveMemory.bytes::<{ COORDINATE_ENCODING_INTEGER_COUNT * size_of::<i32>() }>(
        Address(state),
        ValveData::CoordinateEncoding,
    )?;
    let mut integers = [0; COORDINATE_ENCODING_INTEGER_COUNT];
    for (integer, chunk) in integers.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *integer = i32::from_le_bytes(*chunk);
    }
    Ok(integers)
}

pub(super) fn write_send_tables(
    flattened_serializers: usize,
    write_serializer_infos: VtableSlot,
    message_vtable: usize,
    entries: &[SerializerEntry],
) -> Result<Vec<u8>, SchemaBuilderError> {
    let new_message: MessageNew =
        unsafe { function(slot_entry(Address(message_vtable), MESSAGE_NEW_SLOT)?) };
    let prototype = message_vtable;
    let message = unsafe { new_message(&raw const prototype, 0) };
    if message == 0
        || LiveMemory.word(Address(message), ValveData::SendTablesMessage)? != message_vtable
    {
        return Err(SchemaBuilderError::CallFailed {
            call: ValveCall::MessageCreate,
        });
    }
    let write: WriteSerializerInfos =
        unsafe { function(vtable_entry(flattened_serializers, write_serializer_infos)?) };
    let entries = UtlVector::of(entries)?;
    if unsafe { write(flattened_serializers, &raw const entries, message) } == 0 {
        return Err(SchemaBuilderError::CallFailed {
            call: ValveCall::WriteSerializerInfos,
        });
    }
    let byte_size: ObjectToPointer =
        unsafe { function(vtable_entry(message, MESSAGE_BYTE_SIZE_SLOT)?) };
    let size_bytes = unsafe { byte_size(message) };
    let mut buffer = vec![0_u8; send_tables_buffer_size_bytes(size_bytes)?];
    let start = buffer.as_mut_ptr();
    let mut stream = SerializeStream {
        end: start.wrapping_add(size_bytes + SERIALIZE_SLOP_BYTES),
        buffer_end: std::ptr::null_mut(),
        buffer: [0; 32],
        stream: 0,
        flags: [0; 8],
    };
    let serialize: Serialize = unsafe { function(vtable_entry(message, MESSAGE_SERIALIZE_SLOT)?) };
    let end = unsafe { serialize(message, start, &raw mut stream) };
    let written = (end as usize).wrapping_sub(start as usize);
    if written != size_bytes {
        return Err(SchemaBuilderError::UnexpectedData {
            data: ValveData::SendTablesMessage,
            address: Address(message),
        });
    }
    buffer.truncate(written);
    Ok(buffer)
}

extern "C" fn host_factory(name: *const c_char, return_code: *mut i32) -> usize {
    if name.is_null() {
        return 0;
    }
    let interface = host::interface(unsafe { CStr::from_ptr(name) });
    if !return_code.is_null() {
        unsafe { *return_code = i32::from(interface == 0) };
    }
    interface
}

fn slot_entry(vtable: Address, slot: VtableSlot) -> Result<NonZeroUsize, SchemaBuilderError> {
    let unexpected = || SchemaBuilderError::UnexpectedData {
        data: ValveData::Vtable,
        address: vtable,
    };
    let slot_address = slot
        .0
        .checked_mul(POINTER_SIZE_BYTES)
        .and_then(|offset_bytes| vtable.checked_add(offset_bytes))
        .ok_or_else(unexpected)?;
    NonZeroUsize::new(LiveMemory.word(slot_address, ValveData::Vtable)?).ok_or_else(unexpected)
}

unsafe fn function<Function: Copy>(address: NonZeroUsize) -> Function {
    const { assert!(size_of::<Function>() == size_of::<usize>()) };
    unsafe { std::mem::transmute_copy(&address) }
}
