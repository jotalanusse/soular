use std::collections::HashSet;

use soular_definitions::compare_class_names;

use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::anchors::ServerAnchors;
use crate::error::{SchemaBuilderError, ValveData};
use crate::layout::{
    EntityClassLayout, EntityClassNode, NameLayout, find_flattened_serializer_offset,
};
use crate::memory::ProcessMemory;

const ENTITY_CLASS_SNAPSHOT_SIZE_BYTES: usize = 0x200;

#[derive(Debug)]
pub(crate) struct EntityClasses {
    pub all: Vec<EntityClassNode>,
    pub networked: Vec<NetworkedClass>,
    pub layout: EntityClassLayout,
    pub names: NameLayout,
    pub registration_count: usize,
}

impl EntityClasses {
    pub(crate) fn find(
        memory: &impl ProcessMemory,
        server_base: Address,
        anchors: &ServerAnchors,
        next_offset_bytes: usize,
    ) -> Result<Self, SchemaBuilderError> {
        let head = memory.pointer(
            Address::at(server_base, anchors.entity_class_list),
            ValveData::EntityClass,
        )?;
        let registration_head = memory.pointer(
            Address::at(server_base, anchors.network_class_list),
            ValveData::NetworkClassRegistration,
        )?;
        let found = EntityClassLayout::find_registered_with_next(
            memory,
            head,
            registration_head,
            next_offset_bytes,
        )?;
        let layout = found.layout;
        let all = found.nodes;
        let names = found.names;
        let registered = found.registered_names;
        let mut networked = Vec::new();
        for (node, class_name) in all.iter().zip(found.class_names) {
            if !registered.contains(&class_name) {
                continue;
            }
            let name_pointer = memory.pointer(
                node.class_info + names.class_name_offset_bytes,
                ValveData::EntityClass,
            )?;
            if memory.c_string(name_pointer, ValveData::EntityClass)? != class_name {
                return Err(SchemaBuilderError::UnexpectedData {
                    data: ValveData::EntityClass,
                    address: name_pointer,
                });
            }
            networked.push(NetworkedClass {
                node: *node,
                class_name,
                name_pointer,
            });
        }
        networked.sort_by(|left, right| compare_class_names(&left.class_name, &right.class_name));
        if networked.is_empty() {
            return Err(SchemaBuilderError::NoNetworkedClasses);
        }
        Ok(Self {
            all,
            networked,
            layout,
            names,
            registration_count: registered.len(),
        })
    }

    pub(crate) fn named_networked(&self) -> Vec<(EntityClassNode, String)> {
        self.networked
            .iter()
            .map(|class| (class.node, class.class_name.clone()))
            .collect()
    }

    pub(crate) fn snapshot(
        &self,
        memory: &impl ProcessMemory,
    ) -> Result<Vec<Vec<u8>>, SchemaBuilderError> {
        self.all
            .iter()
            .map(|class| {
                memory.region(
                    class.address,
                    ENTITY_CLASS_SNAPSHOT_SIZE_BYTES,
                    ValveData::EntityClass,
                )
            })
            .collect()
    }

    pub(crate) fn built<'classes>(
        &'classes self,
        memory: &impl ProcessMemory,
        before: &[Vec<u8>],
        after: &[Vec<u8>],
    ) -> Result<(usize, Vec<BuiltClass<'classes>>), SchemaBuilderError> {
        let networked: HashSet<Address> = self
            .networked
            .iter()
            .map(|class| class.node.address)
            .collect();
        let is_built: Vec<bool> = self
            .all
            .iter()
            .map(|class| networked.contains(&class.address))
            .collect();
        let serializer_offset_bytes = find_flattened_serializer_offset(before, after, &is_built)?;
        let mut built = Vec::new();
        for class in &self.networked {
            let unexpected = || SchemaBuilderError::UnexpectedData {
                data: ValveData::EntityClass,
                address: class.node.address,
            };
            let serializer = class
                .node
                .address
                .checked_add(serializer_offset_bytes)
                .ok_or_else(unexpected)?;
            let handle_address = serializer
                .checked_add(POINTER_SIZE_BYTES)
                .ok_or_else(unexpected)?;
            let handle = memory.word(handle_address, ValveData::EntityClass)?;
            if handle == 0 {
                continue;
            }
            built.push(BuiltClass {
                class,
                symbol: memory.word(serializer, ValveData::EntityClass)?,
                handle,
            });
        }
        if built.is_empty() {
            return Err(SchemaBuilderError::NothingBuilt);
        }
        Ok((serializer_offset_bytes, built))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct NetworkedClass {
    pub node: EntityClassNode,
    pub class_name: String,
    pub name_pointer: Address,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct BuiltClass<'classes> {
    pub class: &'classes NetworkedClass,
    pub symbol: usize,
    pub handle: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Rva;
    use crate::layout::tests::{CLASS_NAMES, entity_classes, register};
    use crate::memory::SyntheticMemory;

    const SERVER_BASE: usize = 0x1000_0000;
    const ENTITY_CLASS_LIST: u32 = 0x100;
    const NETWORK_CLASS_LIST: u32 = 0x108;
    const SERIALIZER_OFFSET: usize = 0x18;

    fn classes(memory: &mut SyntheticMemory) -> Result<EntityClasses, SchemaBuilderError> {
        let head = entity_classes(memory);
        let registration_head = register(memory, &["CWorld", "CCitadelPlayerPawn", "CGameRules"]);
        memory.set_word(SERVER_BASE + ENTITY_CLASS_LIST as usize, head.0);
        memory.set_word(
            SERVER_BASE + NETWORK_CLASS_LIST as usize,
            registration_head.0,
        );
        let anchors = ServerAnchors {
            entity_class_list: Rva(ENTITY_CLASS_LIST),
            network_class_list: Rva(NETWORK_CLASS_LIST),
            create_entity_system: Rva(0),
            build_entity_networking: Rva(0),
            alias_registrations: Vec::new(),
        };
        EntityClasses::find(memory, Address(SERVER_BASE), &anchors, 0x108)
    }

    #[test]
    fn the_networked_classes_are_the_registered_ones_in_class_id_order()
    -> Result<(), SchemaBuilderError> {
        let mut memory = SyntheticMemory::default();
        let classes = classes(&mut memory)?;
        let names: Vec<String> = classes
            .named_networked()
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        assert_eq!(names, ["CCitadelPlayerPawn", "CWorld"]);
        assert_eq!(classes.all.len(), CLASS_NAMES.len());
        assert_eq!(classes.registration_count, 3);
        assert_eq!(classes.layout.class_info_offset_bytes, 0x58);
        assert_eq!(classes.names.class_name_offset_bytes, 0x08);
        assert_eq!(classes.networked[0].name_pointer, Address(0x30_0000));
        Ok(())
    }

    #[test]
    fn the_built_classes_carry_the_serializer_the_build_wrote() -> Result<(), SchemaBuilderError> {
        let mut memory = SyntheticMemory::default();
        let classes = classes(&mut memory)?;
        let before = classes.snapshot(&memory)?;
        for (index, class) in classes.networked.iter().enumerate() {
            let address = class.node.address.0;
            memory.set_word(address + SERIALIZER_OFFSET, 0x100 + index);
            memory.set_word(
                address + SERIALIZER_OFFSET + POINTER_SIZE_BYTES,
                0x200 + index,
            );
        }
        let after = classes.snapshot(&memory)?;
        let (offset, built) = classes.built(&memory, &before, &after)?;
        assert_eq!(offset, SERIALIZER_OFFSET);
        let serializers: Vec<(&str, usize, usize)> = built
            .iter()
            .map(|class| (class.class.class_name.as_str(), class.symbol, class.handle))
            .collect();
        assert_eq!(
            serializers,
            [
                ("CCitadelPlayerPawn", 0x100, 0x200),
                ("CWorld", 0x101, 0x201)
            ]
        );
        Ok(())
    }

    #[test]
    fn classes_whose_serializer_has_no_handle_leave_nothing_built() -> Result<(), SchemaBuilderError>
    {
        let mut memory = SyntheticMemory::default();
        let classes = classes(&mut memory)?;
        let before = classes.snapshot(&memory)?;
        let mut after = before.clone();
        for (position, class) in classes.all.iter().enumerate() {
            if classes
                .networked
                .iter()
                .any(|networked| networked.node.address == class.address)
            {
                after[position][SERIALIZER_OFFSET] = 1;
                after[position][SERIALIZER_OFFSET + POINTER_SIZE_BYTES] = 1;
            }
        }
        assert!(matches!(
            classes.built(&memory, &before, &after),
            Err(SchemaBuilderError::NothingBuilt)
        ));
        Ok(())
    }
}
