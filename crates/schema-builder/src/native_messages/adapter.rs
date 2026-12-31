use soular_definitions::{NativeProtobufBaseWitness, ProtoPayloadWitness};

use crate::image::{LibraryImage, RttiClass};

use super::template;

pub(super) fn inherited_protobuf(
    image: &LibraryImage,
    wrapper: &RttiClass,
    declared_payload_type: &str,
    payload: &ProtoPayloadWitness,
) -> Option<NativeProtobufBaseWitness> {
    let actual = wrapper
        .subobjects
        .iter()
        .find(|subobject| subobject.vtable.0 == payload.protobuf_vtable_rva)?;
    let mut witnesses = Vec::new();
    for name in &wrapper.base_type_names {
        let Some(type_name) = template::type_name(name) else {
            continue;
        };
        if type_name == declared_payload_type {
            continue;
        }
        for candidate in image
            .rtti_candidates(name)
            .into_iter()
            .filter(|candidate| candidate.name == *name)
        {
            let Ok(class) = candidate.class else {
                continue;
            };
            for base in class.subobjects.iter().filter(|subobject| {
                subobject.offset_bytes == 0 && subobject.constructor_displacement_bytes == 0
            }) {
                let (Some(base_functions), Some(actual_functions)) =
                    (base.functions.get(1..17), actual.functions.get(1..17))
                else {
                    continue;
                };
                if base_functions != actual_functions
                    || base.functions[15].0 != payload.metadata_getter_rva
                {
                    continue;
                }
                witnesses.push(NativeProtobufBaseWitness {
                    type_name: type_name.clone(),
                    type_descriptor_rva: class.type_descriptor.0,
                    vtable_rva: base.vtable.0,
                    equivalent_slots: (1..17).collect(),
                });
            }
        }
    }
    witnesses.sort_by(|left, right| {
        (&left.type_name, left.type_descriptor_rva, left.vtable_rva).cmp(&(
            &right.type_name,
            right.type_descriptor_rva,
            right.vtable_rva,
        ))
    });
    witnesses.dedup();
    let [witness] = witnesses.as_slice() else {
        return None;
    };
    Some(witness.clone())
}
