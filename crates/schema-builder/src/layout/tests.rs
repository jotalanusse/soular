use soular_test_support::TestResult;
use soular_test_support::valve_names::PLAYER_PAWN_CLASS_NAME;

use super::*;
use crate::memory::SyntheticMemory;

pub(crate) const CLASS_NAMES: [&str; 3] = [PLAYER_PAWN_CLASS_NAME, "CNPC_Trooper", "CWorld"];
const NEXT_OFFSET: usize = 0x108;
const INFO_OFFSET: usize = 0x58;
const BACK_OFFSET: usize = 0x18;
const NAME_OFFSET: usize = 0x08;

pub(crate) fn class_address(index: usize) -> usize {
    0x10_0000 + index * 0x1000
}

pub(crate) fn entity_classes(memory: &mut SyntheticMemory) -> Address {
    for (index, name) in CLASS_NAMES.iter().enumerate() {
        let class = class_address(index);
        let info = 0x20_0000 + index * 0x100;
        let next = if index + 1 < CLASS_NAMES.len() {
            class_address(index + 1)
        } else {
            0
        };
        memory.set_word(class + NEXT_OFFSET, next);
        memory.set_word(class + INFO_OFFSET, info);
        memory.set_word(info + BACK_OFFSET, class);
        memory.set_word(info + NAME_OFFSET, 0x30_0000 + index * 0x40);
        memory.set_string(0x30_0000 + index * 0x40, name);
    }
    Address(class_address(0))
}

pub(crate) fn register(memory: &mut SyntheticMemory, names: &[&str]) -> Address {
    for (index, name) in names.iter().enumerate() {
        let registration = 0x40_0000 + index * 0x40;
        let next = if index + 1 < names.len() {
            registration + 0x40
        } else {
            0
        };
        let name_address = 0x50_0000 + index * 0x40;
        memory.set_string(name_address, name);
        memory.set_word(registration, name_address);
        memory.set_word(registration + 0x10, next);
    }
    Address(0x40_0000)
}

#[test]
fn the_entity_class_layout_is_found_from_the_list_and_its_back_pointers()
-> Result<(), SchemaBuilderError> {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    let (layout, nodes) = EntityClassLayout::find(&memory, head)?;
    assert_eq!(
        layout,
        EntityClassLayout {
            next_offset_bytes: NEXT_OFFSET,
            class_info_offset_bytes: INFO_OFFSET,
            back_pointer_offset_bytes: BACK_OFFSET,
        }
    );
    assert_eq!(nodes.len(), CLASS_NAMES.len());
    Ok(())
}

#[test]
fn equivalent_back_pointer_aliases_keep_the_same_class_nodes() -> Result<(), SchemaBuilderError> {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    for index in 0..CLASS_NAMES.len() {
        let info = 0x20_0000 + index * 0x100;
        memory.set_word(info + 0x20, class_address(index));
    }
    let (layout, nodes) = EntityClassLayout::find(&memory, head)?;
    assert_eq!(layout.back_pointer_offset_bytes, BACK_OFFSET);
    assert_eq!(nodes.len(), CLASS_NAMES.len());
    Ok(())
}

#[test]
fn registration_and_class_name_offsets_are_found_by_matching_names()
-> Result<(), SchemaBuilderError> {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    let (_, nodes) = EntityClassLayout::find(&memory, head)?;
    let registered = [PLAYER_PAWN_CLASS_NAME, "CNPC_Trooper", "CCitadelGameRules"];
    for (index, name) in registered.iter().enumerate() {
        let registration = 0x40_0000 + index * 0x40;
        let next = if index + 1 < registered.len() {
            registration + 0x40
        } else {
            0
        };
        let name_address = 0x50_0000 + index * 0x40;
        memory.set_string(name_address, name);
        memory.set_word(registration, name_address);
        memory.set_word(registration + 0x10, next);
    }
    let layout = NameLayout::find(&memory, Address(0x40_0000), &nodes)?;
    assert_eq!(
        layout,
        NameLayout {
            registration_next_offset_bytes: 0x10,
            registration_name_offset_bytes: 0,
            class_name_offset_bytes: NAME_OFFSET,
        }
    );
    assert_eq!(
        layout.registered_names(&memory, Address(0x40_0000)),
        BTreeSet::from(registered.map(str::to_owned))
    );
    Ok(())
}

#[test]
fn a_class_name_held_twice_in_the_info_is_not_ambiguous() -> Result<(), SchemaBuilderError> {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    let (_, nodes) = EntityClassLayout::find(&memory, head)?;
    for (index, name) in CLASS_NAMES.iter().enumerate() {
        let info = 0x20_0000 + index * 0x100;
        let copy = 0x60_0000 + index * 0x40;
        memory.set_string(copy, name);
        memory.set_word(info + 0x10, copy);
        let registration = 0x40_0000 + index * 0x40;
        let next = if index + 1 < CLASS_NAMES.len() {
            registration + 0x40
        } else {
            0
        };
        memory.set_word(registration, copy);
        memory.set_word(registration + 0x10, next);
    }
    assert_eq!(
        NameLayout::find(&memory, Address(0x40_0000), &nodes)?.class_name_offset_bytes,
        NAME_OFFSET
    );
    Ok(())
}

#[test]
fn the_flattened_serializer_is_the_word_pair_the_build_set_only_in_built_classes()
-> Result<(), SchemaBuilderError> {
    let snapshot = |words: &[(usize, u64)]| {
        let mut bytes = vec![0_u8; 0x40];
        for (offset, value) in words {
            bytes[*offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    };
    let before = vec![snapshot(&[]), snapshot(&[]), snapshot(&[])];
    let after = vec![
        snapshot(&[(0x08, 1), (0x18, 7), (0x20, 9)]),
        snapshot(&[(0x08, 1), (0x18, 5), (0x20, 3)]),
        snapshot(&[(0x08, 1), (0x10, 4)]),
    ];
    assert_eq!(
        find_flattened_serializer_offset(&before, &after, &[true, true, false])?,
        0x18
    );
    Ok(())
}

#[test]
fn an_unrelated_longer_list_cannot_hide_complete_class_backlinks() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    memory.set_word(head.0 + 0x100, 0x70_0000);
    for index in 0..3 {
        memory.set_word(
            0x70_0000 + index * 0x1000 + 0x100,
            if index == 2 {
                0
            } else {
                0x70_0000 + (index + 1) * 0x1000
            },
        );
    }
    let (layout, nodes) = EntityClassLayout::find(&memory, head)?;
    assert_eq!(layout.next_offset_bytes, NEXT_OFFSET);
    assert_eq!(nodes.len(), 3);
    Ok(())
}

#[test]
fn competing_complete_class_lists_fail_even_when_one_is_longer() {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    let registrations = register(&mut memory, &CLASS_NAMES);
    memory.set_word(head.0 + 0x110, class_address(2));
    let Err(SchemaBuilderError::ConflictingLayouts { layout, candidates }) =
        EntityClassLayout::find_registered(&memory, head, registrations)
    else {
        panic!("competing class lists were accepted");
    };
    assert_eq!(layout, Layout::EntityClasses);
    assert_eq!(candidates.len(), 2);
    assert_eq!(
        candidates
            .iter()
            .map(|candidate| candidate.observed_element_count)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([2, 3])
    );
    assert_ne!(
        candidates[0].interpretation_sha256,
        candidates[1].interpretation_sha256
    );
}

#[test]
fn the_native_link_role_can_select_the_shorter_complete_list() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    let registrations = register(&mut memory, &CLASS_NAMES);
    memory.set_word(head.0 + 0x110, class_address(2));
    let found = EntityClassLayout::find_registered_with_next(&memory, head, registrations, 0x110)?;
    assert_eq!(found.layout.next_offset_bytes, 0x110);
    assert_eq!(found.nodes.len(), 2);
    assert_eq!(found.class_names, [CLASS_NAMES[0], CLASS_NAMES[2]]);
    Ok(())
}

#[test]
fn equivalent_pointer_and_name_aliases_preserve_the_complete_registered_interpretation()
-> TestResult {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    let registrations = register(&mut memory, &CLASS_NAMES);
    for index in 0..CLASS_NAMES.len() {
        let class = class_address(index);
        let info = 0x20_0000 + index * 0x100;
        let next = if index + 1 == CLASS_NAMES.len() {
            0
        } else {
            class_address(index + 1)
        };
        memory.set_word(class + 0x110, next);
        memory.set_word(class + 0x60, info);
        memory.set_word(info + 0x20, class);
        memory.set_word(info + 0x10, 0x30_0000 + index * 0x40);
        let registration = registrations.0 + index * 0x40;
        memory.set_word(registration + 8, 0x50_0000 + index * 0x40);
        memory.set_word(
            registration + 0x18,
            if index + 1 == CLASS_NAMES.len() {
                0
            } else {
                registration + 0x40
            },
        );
    }
    let found = EntityClassLayout::find_registered(&memory, head, registrations)?;
    assert_eq!(
        found.layout,
        EntityClassLayout {
            next_offset_bytes: NEXT_OFFSET,
            class_info_offset_bytes: INFO_OFFSET,
            back_pointer_offset_bytes: BACK_OFFSET
        }
    );
    assert_eq!(found.names.class_name_offset_bytes, NAME_OFFSET);
    assert_eq!(found.class_names, CLASS_NAMES);
    assert_eq!(
        found.registered_names,
        BTreeSet::from(CLASS_NAMES.map(str::to_owned))
    );
    Ok(())
}

#[test]
fn lower_overlap_registration_names_are_conflicts_rather_than_discarded_scores() -> TestResult {
    let mut memory = SyntheticMemory::default();
    let head = entity_classes(&mut memory);
    let (_, nodes) = EntityClassLayout::find(&memory, head)?;
    let registrations = register(&mut memory, &CLASS_NAMES);
    for (index, name) in [CLASS_NAMES[0], "COtherA", "COtherB"].iter().enumerate() {
        let address = 0x80_0000 + index * 0x40;
        memory.set_string(address, name);
        memory.set_word(registrations.0 + index * 0x40 + 8, address);
    }
    let Err(SchemaBuilderError::ConflictingLayouts { layout, candidates }) =
        NameLayout::find(&memory, registrations, &nodes)
    else {
        panic!("a score silently selected registration names");
    };
    assert_eq!(layout, Layout::ClassNames);
    assert_eq!(candidates.len(), 2);
    assert_ne!(
        candidates[0].interpretation_sha256,
        candidates[1].interpretation_sha256
    );
    Ok(())
}

#[test]
fn incomplete_serializer_snapshots_cannot_qualify_a_partial_class_set() {
    let before = vec![vec![0; 32], vec![0; 32]];
    let mut after = before.clone();
    after[0][8] = 1;
    after[0][16] = 2;
    assert!(matches!(
        find_flattened_serializer_offset(&before, &after[..1], &[true, false]),
        Err(SchemaBuilderError::LayoutNotFound {
            candidate_count: 0,
            ..
        })
    ));
    assert!(matches!(
        find_flattened_serializer_offset(&before, &after, &[true]),
        Err(SchemaBuilderError::LayoutNotFound {
            candidate_count: 0,
            ..
        })
    ));
}
