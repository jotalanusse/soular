mod adapter;
mod factory;
mod family;
mod getters;
mod payload;
mod template;
#[cfg(test)]
mod tests;
mod transport;

use soular_definitions::{
    NativeMessageCandidate, NativeMessageLayout, NativeMessagePayload, NativeMessageRtti,
    NativeMessageSource, NativeMessageSubobject, ProtoSourceEvidence,
};

use crate::error::ImageProblem;
use crate::image::{LibraryImage, RttiCandidate, RttiClass, Rva};
use crate::image_analysis::ImageAnalysis;

const TEMPLATE_PREFIX: &str = ".?AV?$CNetMessagePB@";

#[derive(Debug, thiserror::Error)]
pub enum NativeMessageError {
    #[error("native message source evidence does not identify this library")]
    SourceMismatch,
    #[error("the native message source-family metadata is invalid")]
    InvalidFamily,
    #[error("the network library has no qualified protobuf reader and writer")]
    UnqualifiedTransport,
    #[error("native message template at {name_rva:?} is outside the supported grammar")]
    UnsupportedTemplate { name_rva: Rva },
    #[error("native message RTTI at {name_rva:?} is invalid: {problem}")]
    InvalidRtti {
        name_rva: Rva,
        problem: ImageProblem,
    },
    #[error("native message {name} has {candidate_count} primary subobjects, expected one")]
    PrimarySubobjects {
        name: String,
        candidate_count: usize,
    },
    #[error("native message {name} has an unqualified ID getter")]
    UnsupportedIdGetter { name: String },
    #[error("native message {name} has no qualified registration/factory site")]
    MissingRegistration { name: String },
    #[error("native message {name} declares ID {declared_id} but native code supplies {native_id}")]
    ContradictoryId {
        name: String,
        declared_id: u32,
        native_id: u32,
    },
    #[error("the native message payload descriptor is invalid")]
    Descriptor {
        #[from]
        source: soular_definitions::DefinitionsError,
    },
    #[error("native message {name} has a contradictory factory/descriptor association")]
    ContradictoryPayload { name: String },
}

pub fn extract_native_messages(
    library_name: &str,
    image: &LibraryImage,
    descriptors: &ProtoSourceEvidence,
) -> Result<NativeMessageSource, NativeMessageError> {
    if descriptors.library_name != library_name
        || descriptors.library_sha256 != image.source_sha256()
    {
        return Err(NativeMessageError::SourceMismatch);
    }
    let mut analysis = ImageAnalysis::new(image);
    let mut candidates = Vec::new();
    let resolver = payload::Resolver::new(image, descriptors)?;
    for candidate in image.rtti_candidates(TEMPLATE_PREFIX) {
        candidates.push(extract_candidate(&mut analysis, &resolver, candidate)?);
    }
    candidates.sort_by(|a, b| {
        (a.message_id, &a.template_name, a.rtti.name_rva).cmp(&(
            b.message_id,
            &b.template_name,
            b.rtti.name_rva,
        ))
    });
    let transport = resolver.transport(&mut analysis);
    if library_name == crate::GameLibrary::NetworkSystem.file_name() && transport.is_none() {
        return Err(NativeMessageError::UnqualifiedTransport);
    }
    Ok(NativeMessageSource {
        library_name: library_name.to_owned(),
        library_sha256: image.source_sha256(),
        layout: NativeMessageLayout::MsvcNetMessageProtobufX64,
        family_sha256: family::Family::sha256(),
        family_source_sha256: resolver.family_source_sha256(),
        transport,
        candidates,
    })
}

fn extract_candidate(
    analysis: &mut ImageAnalysis<'_>,
    resolver: &payload::Resolver,
    candidate: RttiCandidate,
) -> Result<NativeMessageCandidate, NativeMessageError> {
    let parsed =
        template::parse(&candidate.name).ok_or(NativeMessageError::UnsupportedTemplate {
            name_rva: candidate.name_rva,
        })?;
    let rtti = candidate
        .class
        .map_err(|problem| NativeMessageError::InvalidRtti {
            name_rva: candidate.name_rva,
            problem,
        })?;
    let primaries: Vec<_> = rtti
        .subobjects
        .iter()
        .filter(|subobject| {
            subobject.offset_bytes == 0 && subobject.constructor_displacement_bytes == 0
        })
        .collect();
    let [primary] = primaries.as_slice() else {
        return Err(NativeMessageError::PrimarySubobjects {
            name: candidate.name,
            candidate_count: primaries.len(),
        });
    };
    let getter = primary
        .functions
        .get(5)
        .and_then(|function| getters::id_getter(analysis, *function))
        .ok_or_else(|| NativeMessageError::UnsupportedIdGetter {
            name: candidate.name.clone(),
        })?;
    if getter.value != parsed.id {
        return Err(NativeMessageError::ContradictoryId {
            name: candidate.name,
            declared_id: parsed.id,
            native_id: getter.value,
        });
    }
    let registrations = primary
        .functions
        .get(3)
        .and_then(|function| {
            analysis
                .instructions(*function)
                .map(|instructions| getters::registrations(*function, &instructions))
        })
        .unwrap_or_default();
    if registrations.is_empty() {
        return Err(NativeMessageError::MissingRegistration {
            name: candidate.name,
        });
    }
    for registration in &registrations {
        if registration.message_id != parsed.id {
            return Err(NativeMessageError::ContradictoryId {
                name: candidate.name,
                declared_id: parsed.id,
                native_id: registration.message_id,
            });
        }
    }
    let payload = match resolver.resolve(analysis, primary, &rtti.subobjects, &registrations) {
        Ok(witness) if witness.type_name == parsed.payload => {
            NativeMessagePayload::Protobuf(witness)
        }
        Ok(witness) => {
            let protobuf_base =
                adapter::inherited_protobuf(analysis.image, &rtti, &parsed.payload, &witness)
                    .ok_or_else(|| NativeMessageError::ContradictoryPayload {
                        name: candidate.name.clone(),
                    })?;
            NativeMessagePayload::Adapter {
                adapter_type: parsed.payload.clone(),
                underlying: witness,
                protobuf_base,
            }
        }
        Err(problem) => NativeMessagePayload::Unresolved { problem },
    };
    Ok(NativeMessageCandidate {
        message_id: parsed.id,
        template_name: candidate.name,
        declared_payload_type: parsed.payload,
        template_arguments: parsed.arguments,
        id_getter: getter,
        registrations,
        rtti: rtti_model(candidate.name_rva, rtti),
        payload,
    })
}

fn rtti_model(name_rva: Rva, rtti: RttiClass) -> NativeMessageRtti {
    NativeMessageRtti {
        type_descriptor_rva: rtti.type_descriptor.0,
        name_rva: name_rva.0,
        hierarchy_rvas: rtti.hierarchy_rvas.into_iter().map(|rva| rva.0).collect(),
        base_type_names: rtti.base_type_names,
        subobjects: rtti
            .subobjects
            .into_iter()
            .map(|subobject| NativeMessageSubobject {
                locator_rva: subobject.locator.0,
                offset_bytes: subobject.offset_bytes,
                constructor_displacement_bytes: subobject.constructor_displacement_bytes,
                vtable_rva: subobject.vtable.0,
                functions: subobject.functions.into_iter().map(|rva| rva.0).collect(),
            })
            .collect(),
    }
}
