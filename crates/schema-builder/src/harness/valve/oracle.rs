mod leaf;

use std::num::NonZeroUsize;

use soular_definitions::{
    NativeMessageTransport, NativeOracleMode, NativeOracleObservation, NativeOracleResult,
};

use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::anchors::VtableSlot;
use crate::error::{NativeOracleProblem, SchemaBuilderError, SchemaBuilderLimitKind, ValveData};
use crate::memory::ProcessMemory;
use crate::native_oracle::{MAX_ORACLE_OUTPUT_SIZE_BYTES, check_limit, problem};

use super::super::chain::oracle::{BoundCase, Profile};
use super::{LiveMemory, function, vtable_entry};

pub(in crate::harness) use leaf::{LeafCodecs, observe_leaf_codecs};

const PROTOBUF_OUTPUT_SLOP_BYTES: usize = 16;
const PROTOBUF_INPUT_SLOP_BYTES: usize = 16;
const GUARD_SIZE_BYTES: usize = 16;
const GUARD: u8 = 0xa5;

type Factory = unsafe extern "C" fn() -> usize;
type Getter = unsafe extern "C" fn(usize) -> usize;
type Metadata = unsafe extern "C" fn(usize, *mut [usize; 2]) -> *mut [usize; 2];
type Delete = unsafe extern "C" fn(usize, u32) -> usize;
type Parse = unsafe extern "C" fn(usize, *const u8, i32) -> u8;
type Serialize = unsafe extern "C" fn(usize, *mut u8) -> usize;

struct NativeObject {
    pointer: usize,
    delete: Delete,
    flags: u32,
}

impl Drop for NativeObject {
    fn drop(&mut self) {
        unsafe { (self.delete)(self.pointer, self.flags) };
    }
}

pub(in crate::harness) fn observe(
    bound: &BoundCase<'_>,
    mode: NativeOracleMode,
    transport: &NativeMessageTransport,
    network_base: NonZeroUsize,
    profile: &Profile,
    base: NonZeroUsize,
) -> Result<NativeOracleObservation, SchemaBuilderError> {
    let payload = bound.payload;
    let invalid = || problem(&bound.case.name, NativeOracleProblem::RuntimeIdentity);
    let factory: Factory = unsafe { function(base.saturating_add(bound.factory_rva as usize)) };
    let primary = bound
        .candidate
        .rtti
        .subobjects
        .iter()
        .find(|subobject| subobject.vtable_rva == payload.primary_vtable_rva)
        .ok_or_else(invalid)?;
    let delete_rva = *primary
        .functions
        .get(profile.deleting_destructor_slot)
        .ok_or_else(invalid)?;
    let object = unsafe { factory() };
    let delete = vtable_entry(object, VtableSlot(profile.deleting_destructor_slot))?;
    if LiveMemory.word(Address(object), ValveData::OracleMessage)?
        != base.get() + primary.vtable_rva as usize
        || delete.get() != base.get() + delete_rva as usize
    {
        return Err(invalid());
    }
    let object = NativeObject {
        pointer: object,
        delete: unsafe { function(delete) },
        flags: profile.deleting_destructor_flags,
    };
    let mutable: Getter =
        unsafe { function(base.saturating_add(payload.proto_getter_rva as usize)) };
    let immutable: Getter =
        unsafe { function(base.saturating_add(payload.const_proto_getter_rva as usize)) };
    let (protobuf, read_only) = unsafe { (mutable(object.pointer), immutable(object.pointer)) };
    if Some(protobuf)
        != object
            .pointer
            .checked_add(payload.protobuf_offset_bytes as usize)
        || protobuf != read_only
        || LiveMemory.word(Address(protobuf), ValveData::OracleMessage)?
            != base.get() + payload.protobuf_vtable_rva as usize
    {
        return Err(invalid());
    }
    let metadata: Metadata =
        unsafe { function(base.saturating_add(payload.metadata_getter_rva as usize)) };
    let mut result = [0_usize; 2];
    let returned = unsafe { metadata(protobuf, &raw mut result) };
    let metadata_address = Address(base.get() + payload.metadata_array_rva as usize)
        + payload.postorder_index * 2 * POINTER_SIZE_BYTES;
    if !std::ptr::eq(returned, &raw const result)
        || result[0] == 0
        || LiveMemory.word(metadata_address, ValveData::OracleMetadata)? != result[0]
        || LiveMemory.word(
            metadata_address + POINTER_SIZE_BYTES,
            ValveData::OracleMetadata,
        )? != result[1]
    {
        return Err(invalid());
    }
    let result_kind = match mode {
        NativeOracleMode::FactoryIdentity => NativeOracleResult::FactoryIdentity,
        NativeOracleMode::CanonicalWire => {
            canonical_wire(protobuf, bound, network_base, transport)?
        }
    };
    Ok(NativeOracleObservation {
        case_name: bound.case.name.clone(),
        library_name: bound.case.library_name.clone(),
        message_id: bound.case.message_id,
        payload_type: payload.type_name.clone(),
        declared_payload_type: bound.candidate.declared_payload_type.clone(),
        has_reflection_pointer: result[1] != 0,
        result: result_kind,
    })
}

fn canonical_wire(
    protobuf: usize,
    bound: &BoundCase<'_>,
    network_base: NonZeroUsize,
    transport: &NativeMessageTransport,
) -> Result<NativeOracleResult, SchemaBuilderError> {
    let input_size = i32::try_from(bound.case.wire.len())
        .map_err(|_| problem(&bound.case.name, NativeOracleProblem::BufferGuard))?;
    let mut input = bound.case.wire.clone();
    input.resize(input.len() + PROTOBUF_INPUT_SLOP_BYTES, 0);
    let parse: Parse =
        unsafe { function(network_base.saturating_add(transport.parse_helper_rva as usize)) };
    if unsafe { parse(protobuf, input.as_ptr(), input_size) } == 0 {
        return Ok(NativeOracleResult::ParseRejected);
    }
    let size: Getter = unsafe { function(vtable_entry(protobuf, VtableSlot(7))?) };
    let size_bytes = unsafe { size(protobuf) };
    check_limit(
        SchemaBuilderLimitKind::OracleBytes,
        size_bytes,
        MAX_ORACLE_OUTPUT_SIZE_BYTES,
    )?;
    let writable_size_bytes = size_bytes + PROTOBUF_OUTPUT_SLOP_BYTES;
    let mut output = vec![GUARD; writable_size_bytes + GUARD_SIZE_BYTES];
    let serialize: Serialize =
        unsafe { function(network_base.saturating_add(transport.serialize_helper_rva as usize)) };
    let end = unsafe { serialize(protobuf, output.as_mut_ptr()) };
    if end != output.as_ptr() as usize + size_bytes
        || output[writable_size_bytes..]
            .iter()
            .any(|&byte| byte != GUARD)
    {
        return Err(problem(&bound.case.name, NativeOracleProblem::BufferGuard));
    }
    output.truncate(size_bytes);
    Ok(NativeOracleResult::ParsedCanonicalWire { wire: output })
}
