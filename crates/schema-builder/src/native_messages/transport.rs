use soular_definitions::NativeMessageTransport;

use crate::image_analysis::ImageAnalysis;

use super::family::{Family, Role};

pub(super) fn qualify(
    analysis: &mut ImageAnalysis<'_>,
    family: &Family,
) -> Option<NativeMessageTransport> {
    let name = ".?AVCNetworkMessages@@";
    let classes: Vec<_> = analysis
        .image
        .rtti_candidates(name)
        .into_iter()
        .filter(|candidate| candidate.name == name)
        .filter_map(|candidate| candidate.class.ok())
        .collect();
    let [class] = classes.as_slice() else {
        return None;
    };
    let primaries: Vec<_> = class
        .subobjects
        .iter()
        .filter(|subobject| {
            subobject.offset_bytes == 0 && subobject.constructor_displacement_bytes == 0
        })
        .collect();
    let [primary] = primaries.as_slice() else {
        return None;
    };
    let reader = *primary.functions.get(3)?;
    let writer = *primary.functions.get(4)?;
    let (parser, reader_profile) =
        family.linked_callee(analysis, reader, Role::TransportReader, Role::ProtoParser)?;
    let (serializer, _) = family.linked_callee(
        analysis,
        writer,
        Role::TransportWriter,
        Role::ProtoSerializer,
    )?;
    Some(NativeMessageTransport {
        qualification_source_sha256: reader_profile.source_sha256?,
        type_descriptor_rva: class.type_descriptor.0,
        vtable_rva: primary.vtable.0,
        reader_slot: 3,
        reader_rva: reader.0,
        writer_slot: 4,
        writer_rva: writer.0,
        parse_helper_rva: parser.0,
        serialize_helper_rva: serializer.0,
    })
}
