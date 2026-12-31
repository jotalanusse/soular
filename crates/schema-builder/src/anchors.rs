use std::collections::BTreeSet;

use crate::code::{CodeIndex, ReferenceKind};
use crate::error::{Anchor, SchemaBuilderError};
use crate::image::{LibraryImage, Rva};
use crate::search::{exactly_one, highest_scored};
use crate::valve_names::{
    ALIAS_REGISTRATION_FUNCTION, ALIAS_REGISTRATION_LIBRARY, BUILD_FILTER_CLASS_NAME,
    CODEGEN_DATABASE_STRING, COORDINATE_PARAMETERS_CLASS_NAME, ENTITY_NETWORKING_STRING,
    ENTITY_SYSTEM_INIT_STRING, FLATTENED_SERIALIZER_MESSAGE_CLASS_NAME,
    FLATTENED_SERIALIZERS_CLASS_NAME, NETWORK_MESSAGES_CLASS_NAME, SERIALIZER_MESSAGE_CLASS_NAMES,
};

const WRITE_SERIALIZER_INFOS_CALL_DEPTH: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VtableSlot(pub usize);

/// Where the schema builder's entry points and data are in `server.dll`, found from
/// what the code does (strings, run-time type information, imports, calls and the
/// globals functions write) on the decoded instructions, never from byte patterns.
///
/// Only builds that have Valve's codegen network database (build 6127 on) are
/// supported; [`ServerAnchors::find`] refuses earlier ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAnchors {
    pub entity_class_list: Rva,
    pub network_class_list: Rva,
    pub create_entity_system: Rva,
    pub build_entity_networking: Rva,
    pub alias_registrations: Vec<Rva>,
}

impl ServerAnchors {
    pub fn find(server: &LibraryImage) -> Result<Self, SchemaBuilderError> {
        exactly_one(server.find_c_strings(CODEGEN_DATABASE_STRING)).map_err(|match_count| {
            SchemaBuilderError::AnchorNotFound {
                path: server.path().to_path_buf(),
                anchor: Anchor::CodegenDatabaseLog,
                match_count,
            }
        })?;
        let locator = Locator::new(server);
        let entity_system_init = locator
            .function_referencing_string(Anchor::EntitySystemInit, ENTITY_SYSTEM_INIT_STRING)?;
        let entity_networking = locator
            .function_referencing_string(Anchor::EntityNetworking, ENTITY_NETWORKING_STRING)?;
        let build_filter_vtable = locator.single(
            Anchor::BuildFilterVtable,
            server
                .rtti_vtables(BUILD_FILTER_CLASS_NAME)
                .into_iter()
                .collect::<BTreeSet<_>>(),
        )?;
        let build_entity_networking = locator.single(
            Anchor::BuildEntityNetworking,
            locator.code.functions_referencing(build_filter_vtable),
        )?;
        if !locator
            .code
            .callees(entity_networking)
            .contains(&build_entity_networking)
        {
            return Err(SchemaBuilderError::AnchorsDisagree {
                path: server.path().to_path_buf(),
                anchor: Anchor::BuildEntityNetworking,
            });
        }
        Ok(Self {
            entity_class_list: locator
                .most_written_global(Anchor::EntityClassList, entity_system_init)?,
            network_class_list: locator
                .most_written_global(Anchor::NetworkClassList, entity_networking)?,
            create_entity_system: locator.single(
                Anchor::EntitySystemCreate,
                locator.code.callers(entity_system_init),
            )?,
            build_entity_networking,
            alias_registrations: locator.alias_registrations()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkSystemAnchors {
    pub flattened_serializer_vtable: Rva,
    pub write_serializer_infos: VtableSlot,
    /// `INetworkMessages`' getter of the coordinate encoding state; `None` when the
    /// build's send tables have no coordinate parameters.
    pub coordinate_encoding: Option<VtableSlot>,
}

impl NetworkSystemAnchors {
    pub fn find(network_system: &LibraryImage) -> Result<Self, SchemaBuilderError> {
        let locator = Locator::new(network_system);
        let flattened_serializer_vtable = locator.single(
            Anchor::FlattenedSerializerVtable,
            network_system
                .rtti_vtables(FLATTENED_SERIALIZER_MESSAGE_CLASS_NAME)
                .into_iter()
                .collect::<BTreeSet<_>>(),
        )?;
        Ok(Self {
            flattened_serializer_vtable,
            write_serializer_infos: locator.write_serializer_infos()?,
            coordinate_encoding: locator.coordinate_encoding()?,
        })
    }
}

struct Locator<'image> {
    image: &'image LibraryImage,
    code: CodeIndex,
}

impl<'image> Locator<'image> {
    fn new(image: &'image LibraryImage) -> Self {
        Self {
            image,
            code: CodeIndex::build(image),
        }
    }

    fn function_referencing_string(
        &self,
        anchor: Anchor,
        text: &str,
    ) -> Result<Rva, SchemaBuilderError> {
        let functions = self
            .image
            .find_c_strings(text)
            .into_iter()
            .flat_map(|string| self.code.functions_referencing(string))
            .collect::<BTreeSet<_>>();
        self.single(anchor, functions)
    }

    fn most_written_global(&self, anchor: Anchor, reader: Rva) -> Result<Rva, SchemaBuilderError> {
        let globals: BTreeSet<Rva> = self
            .code
            .references_from(reader)
            .iter()
            .filter(|reference| {
                reference.kind == ReferenceKind::Read
                    && self.image.is_writable_data(reference.target)
            })
            .map(|reference| reference.target)
            .collect();
        let scored = globals.into_iter().filter_map(|global| {
            let writer_count = self
                .code
                .references_to(global)
                .iter()
                .filter(|reference| reference.kind == ReferenceKind::Write)
                .map(|reference| reference.function)
                .collect::<BTreeSet<_>>()
                .len();
            (writer_count > 0).then_some((writer_count, global))
        });
        self.single(anchor, highest_scored(scored))
    }

    fn alias_registrations(&self) -> Result<Vec<Rva>, SchemaBuilderError> {
        let Some(slot) = self
            .image
            .import_slot(ALIAS_REGISTRATION_LIBRARY, ALIAS_REGISTRATION_FUNCTION)
        else {
            return Ok(Vec::new());
        };
        let registrations: BTreeSet<Rva> = self
            .code
            .references_to(slot)
            .iter()
            .filter(|reference| reference.kind == ReferenceKind::IndirectCall)
            .map(|reference| reference.function)
            .collect();
        if registrations.is_empty() {
            return Err(self.not_found(Anchor::AliasRegistrations, 0));
        }
        Ok(registrations.into_iter().collect())
    }

    fn write_serializer_infos(&self) -> Result<VtableSlot, SchemaBuilderError> {
        let vtable = self.single(
            Anchor::FlattenedSerializersVtable,
            self.image
                .rtti_vtables(FLATTENED_SERIALIZERS_CLASS_NAME)
                .into_iter()
                .collect::<BTreeSet<_>>(),
        )?;
        let mut message_vtables = Vec::with_capacity(SERIALIZER_MESSAGE_CLASS_NAMES.len());
        for class_name in SERIALIZER_MESSAGE_CLASS_NAMES {
            message_vtables.push(
                self.single(
                    Anchor::SerializerMessageVtables,
                    self.image
                        .rtti_vtables(class_name)
                        .into_iter()
                        .collect::<BTreeSet<_>>(),
                )?,
            );
        }
        let slots: BTreeSet<usize> = self
            .image
            .vtable_functions(vtable)
            .into_iter()
            .enumerate()
            .filter(|(_, function)| {
                let reachable =
                    self.reachable_functions(*function, WRITE_SERIALIZER_INFOS_CALL_DEPTH);
                message_vtables.iter().all(|message_vtable| {
                    reachable.iter().any(|reached| {
                        self.code
                            .references_from(*reached)
                            .iter()
                            .any(|reference| reference.target == *message_vtable)
                    })
                })
            })
            .map(|(slot, _)| slot)
            .collect();
        self.single_slot(Anchor::WriteSerializerInfos, slots)
    }

    fn coordinate_encoding(&self) -> Result<Option<VtableSlot>, SchemaBuilderError> {
        if self
            .image
            .rtti_vtables(COORDINATE_PARAMETERS_CLASS_NAME)
            .is_empty()
        {
            return Ok(None);
        }
        let vtable = self.single(
            Anchor::NetworkMessagesVtable,
            self.image
                .rtti_vtables(NETWORK_MESSAGES_CLASS_NAME)
                .into_iter()
                .collect::<BTreeSet<_>>(),
        )?;
        let slots: BTreeSet<usize> = self
            .image
            .vtable_functions(vtable)
            .into_iter()
            .enumerate()
            .filter(|(_, function)| crate::code::is_member_address_getter(self.image, *function))
            .map(|(slot, _)| slot)
            .collect();
        self.single_slot(Anchor::CoordinateEncoding, slots)
            .map(Some)
    }

    fn reachable_functions(&self, function: Rva, depth: usize) -> BTreeSet<Rva> {
        let start = self.code.function_containing(function).unwrap_or(function);
        let mut reached = BTreeSet::from([start]);
        let mut frontier = vec![start];
        for _ in 0..depth {
            let mut next = Vec::new();
            for current in frontier {
                for callee in self.code.callees(current) {
                    if reached.insert(callee) {
                        next.push(callee);
                    }
                }
            }
            frontier = next;
        }
        reached
    }

    fn single<Candidate>(
        &self,
        anchor: Anchor,
        candidates: impl IntoIterator<Item = Candidate>,
    ) -> Result<Candidate, SchemaBuilderError> {
        exactly_one(candidates).map_err(|match_count| self.not_found(anchor, match_count))
    }

    fn single_slot(
        &self,
        anchor: Anchor,
        slots: BTreeSet<usize>,
    ) -> Result<VtableSlot, SchemaBuilderError> {
        self.single(anchor, slots).map(VtableSlot)
    }

    fn not_found(&self, anchor: Anchor, match_count: usize) -> SchemaBuilderError {
        SchemaBuilderError::AnchorNotFound {
            path: self.image.path().to_path_buf(),
            anchor,
            match_count,
        }
    }
}
