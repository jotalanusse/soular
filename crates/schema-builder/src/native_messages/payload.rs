use std::collections::BTreeMap;

use iced_x86::{FlowControl, Mnemonic, OpKind, Register};
use soular_definitions::{
    ExtractedProtoFile, NativeMessageProblem, NativeMessageRegistration, ProtoMessageDeclaration,
    ProtoPayloadWitness, ProtoSourceEvidence, descriptor_message_postorder,
};
use soular_ids::Sha256;

use crate::image::{LibraryImage, RttiSubobject, Rva};
use crate::image_analysis::ImageAnalysis;

use super::family::{Family, Role};
use super::{NativeMessageError, factory, getters};

pub(super) struct Resolver {
    family: Family,
    descriptors: BTreeMap<Rva, Descriptor>,
}

impl Resolver {
    pub(super) fn new(
        image: &LibraryImage,
        source: &ProtoSourceEvidence,
    ) -> Result<Self, NativeMessageError> {
        let family = Family::read().ok_or(NativeMessageError::InvalidFamily)?;
        let mut descriptors = BTreeMap::new();
        for descriptor in &source.descriptors {
            let raw = image
                .file_backed_bytes(
                    Rva(descriptor.descriptor_rva),
                    descriptor.descriptor_size_bytes,
                )
                .ok_or(NativeMessageError::SourceMismatch)?;
            if Sha256::from_content(raw) != descriptor.descriptor_sha256 {
                return Err(NativeMessageError::SourceMismatch);
            }
            let file = ExtractedProtoFile {
                name: descriptor.file_name.clone(),
                library: source.library_name.clone(),
                descriptor: raw.to_vec(),
            };
            descriptors.insert(
                Rva(descriptor.table_rva),
                Descriptor {
                    file_name: descriptor.file_name.clone(),
                    sha256: descriptor.descriptor_sha256,
                    declarations: descriptor_message_postorder(&file)?,
                },
            );
        }
        Ok(Self {
            family,
            descriptors,
        })
    }

    pub(super) fn transport(
        &self,
        analysis: &mut ImageAnalysis<'_>,
    ) -> Option<soular_definitions::NativeMessageTransport> {
        super::transport::qualify(analysis, &self.family)
    }

    pub(super) fn family_source_sha256(&self) -> Sha256 {
        self.family.source_sha256()
    }

    pub(super) fn resolve(
        &self,
        analysis: &mut ImageAnalysis<'_>,
        primary: &RttiSubobject,
        subobjects: &[RttiSubobject],
        registrations: &[NativeMessageRegistration],
    ) -> Result<ProtoPayloadWitness, NativeMessageProblem> {
        let secondaries: Vec<_> = subobjects
            .iter()
            .filter(|subobject| {
                subobject.offset_bytes != 0
                    && subobject.constructor_displacement_bytes == 0
                    && subobject.functions.len() > 15
            })
            .collect();
        let [secondary] = secondaries.as_slice() else {
            return Err(NativeMessageProblem::MissingProtobufSubobject);
        };
        let proto_getter = qualified_proto_getter(analysis, primary, 2, secondary.offset_bytes)?;
        let const_proto_getter =
            qualified_proto_getter(analysis, primary, 1, secondary.offset_bytes)?;
        for registration in registrations {
            let function = Rva(registration.factory_rva);
            let valid = factory::qualify(
                analysis,
                function,
                primary.vtable,
                secondary.vtable,
                secondary.offset_bytes,
            );
            if !valid {
                return Err(NativeMessageProblem::UnsupportedFactory {
                    function_rva: function.0,
                });
            }
        }
        let type_name_getter = secondary.functions[1];
        let type_name_instructions = analysis.instructions(type_name_getter).ok_or(
            NativeMessageProblem::UnsupportedTypeNameGetter {
                function_rva: type_name_getter.0,
            },
        )?;
        if !self.family.accepts(
            analysis.image,
            Role::TypeName,
            type_name_getter,
            &type_name_instructions,
        ) {
            return Err(NativeMessageProblem::UnsupportedTypeNameGetter {
                function_rva: type_name_getter.0,
            });
        }
        let metadata_getter = secondary.functions[15];
        let metadata = self.metadata(analysis, metadata_getter)?;
        let consumer_instructions = analysis.instructions(metadata.consumer).ok_or(
            NativeMessageProblem::UnsupportedMetadataGetter {
                function_rva: metadata_getter.0,
            },
        )?;
        let (tls, tls_offset) = super::family::tls_operand(analysis.image, &consumer_instructions)
            .ok_or(NativeMessageProblem::UnsupportedMetadataGetter {
                function_rva: metadata_getter.0,
            })?;
        let descriptor = metadata.descriptor;
        let declaration = &descriptor.declarations[metadata.index];
        Ok(ProtoPayloadWitness {
            type_name: declaration.full_name.clone(),
            file_name: descriptor.file_name.clone(),
            descriptor_sha256: descriptor.sha256,
            descriptor_table_rva: metadata.table.0,
            message_indices: declaration.message_indices.clone(),
            postorder_index: metadata.index,
            factory_rvas: registrations
                .iter()
                .map(|registration| registration.factory_rva)
                .collect(),
            primary_vtable_rva: primary.vtable.0,
            protobuf_vtable_rva: secondary.vtable.0,
            protobuf_offset_bytes: secondary.offset_bytes,
            proto_getter_rva: proto_getter.0,
            const_proto_getter_rva: const_proto_getter.0,
            type_name_getter_rva: type_name_getter.0,
            metadata_getter_rva: metadata_getter.0,
            metadata_helper_rva: metadata.helper.0,
            metadata_consumer_rva: metadata.consumer.0,
            metadata_postorder_rva: metadata.postorder.0,
            metadata_tls_directory_rva: tls.directory.0,
            metadata_tls_index_rva: tls.index.0,
            metadata_tls_offset_bytes: tls_offset,
            metadata_array_rva: metadata.array.0,
            metadata_count: descriptor.declarations.len(),
        })
    }

    fn metadata<'a>(
        &'a self,
        analysis: &mut ImageAnalysis<'_>,
        metadata_getter: Rva,
    ) -> Result<Metadata<'a>, NativeMessageProblem> {
        let unsupported = || NativeMessageProblem::UnsupportedMetadataGetter {
            function_rva: metadata_getter.0,
        };
        let metadata = analysis
            .instructions(metadata_getter)
            .ok_or_else(unsupported)?;
        if !self.family.accepts(
            analysis.image,
            Role::MetadataGetter,
            metadata_getter,
            &metadata,
        ) {
            return Err(unsupported());
        }
        let table_getter = rip_argument(&metadata, Register::RDX).ok_or_else(unsupported)?;
        let metadata_guard = rip_argument(&metadata, Register::R8).ok_or_else(unsupported)?;
        let metadata_entry = rip_argument(&metadata, Register::R9).ok_or_else(unsupported)?;
        let calls: Vec<_> = metadata
            .iter()
            .filter(|instruction| {
                instruction.flow_control() == FlowControl::Call
                    && instruction.op0_kind() == OpKind::NearBranch64
            })
            .filter_map(|instruction| {
                u32::try_from(instruction.near_branch_target())
                    .ok()
                    .map(Rva)
            })
            .collect();
        let [helper] = calls.as_slice() else {
            return Err(unsupported());
        };
        let helper_instructions = analysis.instructions(*helper).ok_or_else(unsupported)?;
        if !self.family.accepts(
            analysis.image,
            Role::MetadataHelper,
            *helper,
            &helper_instructions,
        ) {
            return Err(unsupported());
        }
        let (consumer, _) = self
            .family
            .linked_callee(
                analysis,
                *helper,
                Role::MetadataHelper,
                Role::MetadataConsumer,
            )
            .ok_or_else(unsupported)?;
        let (postorder, _) = self
            .family
            .linked_callee(analysis, consumer, Role::MetadataConsumer, Role::Postorder)
            .ok_or_else(unsupported)?;
        let table = getters::address(analysis, table_getter).ok_or_else(unsupported)?;
        let descriptor = self
            .descriptors
            .get(&table)
            .ok_or(NativeMessageProblem::MissingDescriptorTable)?;
        let guard_slot = table.checked_add(24).ok_or_else(unsupported)?;
        if analysis.image.pointer_in_slot(guard_slot) != Some(metadata_guard) {
            return Err(unsupported());
        }
        let count_slot = table.checked_add(44).ok_or_else(unsupported)?;
        let message_count = read_u32(analysis.image, count_slot)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(unsupported)?;
        if message_count != descriptor.declarations.len() {
            return Err(NativeMessageProblem::MetadataCountMismatch {
                native_count: message_count,
                descriptor_count: descriptor.declarations.len(),
            });
        }
        let array_slot = table.checked_add(72).ok_or_else(unsupported)?;
        let array = analysis
            .image
            .pointer_in_slot(array_slot)
            .ok_or_else(unsupported)?;
        let relative = metadata_entry
            .0
            .checked_sub(array.0)
            .filter(|relative| relative % 16 == 0)
            .ok_or_else(unsupported)?;
        let index = usize::try_from(relative / 16).map_err(|_| unsupported())?;
        if index >= message_count {
            return Err(NativeMessageProblem::DescriptorIndexPastEnd {
                index,
                message_count,
            });
        }
        Ok(Metadata {
            descriptor,
            table,
            array,
            index,
            helper: *helper,
            consumer,
            postorder,
        })
    }
}

struct Descriptor {
    file_name: String,
    sha256: Sha256,
    declarations: Vec<ProtoMessageDeclaration>,
}

struct Metadata<'a> {
    descriptor: &'a Descriptor,
    table: Rva,
    array: Rva,
    index: usize,
    helper: Rva,
    consumer: Rva,
    postorder: Rva,
}

pub(super) fn proto_offset(instructions: &[iced_x86::Instruction], offset_bytes: u32) -> bool {
    let [zero, load, test, select, return_instruction] = instructions else {
        return false;
    };
    zero.mnemonic() == Mnemonic::Xor
        && zero.op0_register() == Register::EDX
        && zero.op1_register() == Register::EDX
        && load.mnemonic() == Mnemonic::Lea
        && load.op0_register() == Register::RAX
        && load.op1_kind() == OpKind::Memory
        && load.memory_base() == Register::RCX
        && load.memory_index() == Register::None
        && load.memory_displacement64() == u64::from(offset_bytes)
        && test.mnemonic() == Mnemonic::Test
        && test.op0_register() == Register::RCX
        && test.op1_register() == Register::RCX
        && select.mnemonic() == Mnemonic::Cmove
        && select.op0_register() == Register::RAX
        && select.op1_register() == Register::RDX
        && return_instruction.mnemonic() == Mnemonic::Ret
}

fn qualified_proto_getter(
    analysis: &mut ImageAnalysis<'_>,
    primary: &RttiSubobject,
    slot: usize,
    offset_bytes: u32,
) -> Result<Rva, NativeMessageProblem> {
    let function = primary
        .functions
        .get(slot)
        .copied()
        .ok_or(NativeMessageProblem::MissingProtobufSubobject)?;
    let unsupported = || NativeMessageProblem::UnsupportedProtoGetter {
        function_rva: function.0,
    };
    let instructions = analysis.instructions(function).ok_or_else(unsupported)?;
    if !proto_offset(&instructions, offset_bytes) {
        return Err(unsupported());
    }
    Ok(function)
}

fn read_u32(image: &LibraryImage, position: Rva) -> Option<u32> {
    image
        .file_backed_bytes(position, 4)?
        .try_into()
        .ok()
        .map(u32::from_le_bytes)
}

fn rip_argument(instructions: &[iced_x86::Instruction], register: Register) -> Option<Rva> {
    instructions
        .iter()
        .find(|instruction| {
            instruction.mnemonic() == Mnemonic::Lea
                && instruction.op0_register() == register
                && instruction.is_ip_rel_memory_operand()
        })
        .and_then(|instruction| u32::try_from(instruction.ip_rel_memory_address()).ok())
        .map(Rva)
}
