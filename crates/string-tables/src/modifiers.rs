use soular_ids::{EntityHandle, RowIndex, StringToken};
use soular_protos::{CModifierTableEntry, ModifierEntryType, decode};

use crate::error::EntryLocation;
use crate::{Row, RowChange, StringTableError, StringTables};

const ACTIVE_MODIFIERS_TABLE_NAME: &str = "ActiveModifiers";

/// Each row write resends the whole modifier; a new serial replaces the previous modifier.
#[derive(Debug, Clone, PartialEq)]
pub struct Modifier {
    pub row_index: RowIndex,
    /// Unique within a match.
    pub modifier_serial_number: u32,
    pub parent: EntityHandle,
    pub caster: EntityHandle,
    pub ability: EntityHandle,
    pub subclass: StringToken,
    pub ability_subclass: StringToken,
    pub stack_count: i32,
    pub max_stack_count: i32,
    pub creation_game_time_seconds: f32,
    pub last_applied_game_time_seconds: f32,
    /// `None` when the modifier has no end.
    pub duration_seconds: Option<f32>,
    pub aura_provider: EntityHandle,
    pub is_in_aura_range: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ModifierChangeKind {
    Applied,
    Refreshed,
    Removed,
}

impl ModifierChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Refreshed => "refreshed",
            Self::Removed => "removed",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModifierChange {
    pub kind: ModifierChangeKind,
    /// For removals, retains the last active value.
    pub modifier: Modifier,
}

impl StringTables {
    /// Computed from before/after rows without extra state. A removal never observed active
    /// produces no change.
    pub fn modifier_changes(
        &self,
        changes: &[RowChange],
    ) -> Result<Vec<ModifierChange>, StringTableError> {
        let Some(table) = self.table_by_name(ACTIVE_MODIFIERS_TABLE_NAME) else {
            return Ok(Vec::new());
        };
        let mut modifier_changes = Vec::new();
        for change in changes
            .iter()
            .filter(|change| change.table_id == table.id())
        {
            push_modifier_changes(change, &mut modifier_changes)?;
        }
        Ok(modifier_changes)
    }

    pub fn active_modifiers(&self) -> Result<Vec<Modifier>, StringTableError> {
        let Some(table) = self.table_by_name(ACTIVE_MODIFIERS_TABLE_NAME) else {
            return Ok(Vec::new());
        };
        let mut modifiers = Vec::new();
        for (row_index, row) in table.indexed_rows() {
            if let Some(entry) = decode_entry(row_index, row)?
                && is_active(&entry)
            {
                modifiers.push(modifier_from_entry(row_index, &entry));
            }
        }
        Ok(modifiers)
    }
}

fn push_modifier_changes(
    change: &RowChange,
    modifier_changes: &mut Vec<ModifierChange>,
) -> Result<(), StringTableError> {
    let row_index = change.row_index;
    let previous = match &change.previous {
        Some(row) => decode_entry(row_index, row)?.filter(is_active),
        None => None,
    };
    let Some(current) = decode_entry(row_index, &change.current)? else {
        if let Some(previous) = previous {
            modifier_changes.push(removed_change(row_index, &previous));
        }
        return Ok(());
    };
    let is_same_serial_number = previous
        .as_ref()
        .is_some_and(|previous| previous.serial_number == current.serial_number);
    if let Some(previous) = previous.as_ref().filter(|_| !is_same_serial_number) {
        modifier_changes.push(removed_change(row_index, previous));
    }
    if is_active(&current) {
        modifier_changes.push(ModifierChange {
            kind: if is_same_serial_number {
                ModifierChangeKind::Refreshed
            } else {
                ModifierChangeKind::Applied
            },
            modifier: modifier_from_entry(row_index, &current),
        });
    } else if let Some(previous) = previous.as_ref().filter(|_| is_same_serial_number) {
        modifier_changes.push(removed_change(row_index, previous));
    }
    Ok(())
}

fn removed_change(row_index: RowIndex, last_active: &CModifierTableEntry) -> ModifierChange {
    ModifierChange {
        kind: ModifierChangeKind::Removed,
        modifier: modifier_from_entry(row_index, last_active),
    }
}

fn is_active(entry: &CModifierTableEntry) -> bool {
    entry.entry_type() == ModifierEntryType::Active
}

fn decode_entry(
    row_index: RowIndex,
    row: &Row,
) -> Result<Option<CModifierTableEntry>, StringTableError> {
    let Some(value) = row.value() else {
        return Ok(None);
    };
    decode::<CModifierTableEntry>(value)
        .map(Some)
        .map_err(|source| StringTableError::DecodeValue {
            location: EntryLocation {
                table_name: ACTIVE_MODIFIERS_TABLE_NAME.to_owned(),
                row_index: Some(row_index),
            },
            type_name: "CModifierTableEntry",
            source,
        })
}

fn modifier_from_entry(row_index: RowIndex, entry: &CModifierTableEntry) -> Modifier {
    Modifier {
        row_index,
        modifier_serial_number: entry.serial_number(),
        parent: EntityHandle(entry.parent()),
        caster: EntityHandle(entry.caster()),
        ability: EntityHandle(entry.ability()),
        subclass: StringToken(entry.modifier_subclass()),
        ability_subclass: StringToken(entry.ability_subclass()),
        stack_count: entry.stack_count(),
        max_stack_count: entry.max_stack_count(),
        creation_game_time_seconds: entry.creation_time(),
        last_applied_game_time_seconds: entry.last_applied_time(),
        duration_seconds: Some(entry.duration()).filter(|duration| *duration >= 0.0),
        aura_provider: EntityHandle(entry.aura_provider_ehandle()),
        is_in_aura_range: entry.in_aura_range(),
    }
}
