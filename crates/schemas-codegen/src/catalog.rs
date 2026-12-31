use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;

use soular_definitions::{EnumType, ScalarType, WrapperType, rust_type_name};

use crate::model::{Block, BlockId, Nested, NestedId, NumberId, TypeId};

#[derive(Debug)]
pub(crate) struct Interned<T> {
    entries: Vec<(T, String)>,
    ids: HashMap<T, usize>,
    taken: BTreeSet<String>,
    numbered: BTreeMap<(String, String), usize>,
}

impl<T: Clone + Eq + Hash> Interned<T> {
    fn intern(&mut self, value: T, base_name: &str, module_name: &str) -> usize {
        if let Some(id) = self.ids.get(&value) {
            return *id;
        }
        let name = if self.taken.insert(base_name.to_owned()) {
            base_name.to_owned()
        } else {
            let number = self
                .numbered
                .entry((base_name.to_owned(), module_name.to_owned()))
                .or_default();
            *number += 1;
            format!("{base_name}__{module_name}_{number}")
        };
        let id = self.entries.len();
        self.entries.push((value.clone(), name));
        self.ids.insert(value, id);
        id
    }

    pub(crate) fn get(&self, id: usize) -> (&T, &str) {
        let (value, name) = &self.entries[id];
        (value, name)
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (usize, &T, &str)> {
        self.entries
            .iter()
            .enumerate()
            .map(|(id, (value, name))| (id, value, name.as_str()))
    }
}

impl<T> Default for Interned<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            ids: HashMap::new(),
            taken: BTreeSet::new(),
            numbered: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TypeDefinition {
    Enum(EnumType),
    Wrapper(WrapperType),
}

#[derive(Debug)]
pub(crate) struct TypeEntry {
    pub(crate) definition: TypeDefinition,
    pub(crate) path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct NumberType {
    pub(crate) valve_name: String,
    pub(crate) scalar: ScalarType,
}

#[derive(Debug, Default)]
pub(crate) struct Catalog {
    pub(crate) blocks: Interned<Block>,
    pub(crate) nested: Interned<Nested>,
    pub(crate) numbers: Interned<NumberType>,
    pub(crate) types: Vec<TypeEntry>,
    pub(crate) resource_kinds: BTreeSet<String>,
    pub(crate) families: BTreeSet<String>,
    pub(crate) types_path: &'static str,
}

impl Catalog {
    pub(crate) fn block(&mut self, block: Block, module_name: &str) -> BlockId {
        let base_name = block.class_name.clone();
        BlockId(self.blocks.intern(block, &base_name, module_name))
    }

    pub(crate) fn nested(&mut self, nested: Nested, module_name: &str) -> NestedId {
        let base_name = nested.serializer_name.clone();
        NestedId(self.nested.intern(nested, &base_name, module_name))
    }

    pub(crate) fn number(&mut self, number: NumberType, module_name: &str) -> NumberId {
        let base_name = rust_type_name(&number.valve_name);
        NumberId(self.numbers.intern(number, &base_name, module_name))
    }

    pub(crate) fn type_id(&mut self, definition: TypeDefinition, type_module_name: &str) -> TypeId {
        if let Some(position) = self
            .types
            .iter()
            .position(|entry| entry.definition == definition)
        {
            return TypeId(position);
        }
        let valve_name = match &definition {
            TypeDefinition::Enum(enumeration) => &enumeration.name,
            TypeDefinition::Wrapper(wrapper) => &wrapper.name,
        };
        let path = format!(
            "{}::{type_module_name}::{}",
            self.types_path,
            rust_type_name(valve_name)
        );
        self.types.push(TypeEntry { definition, path });
        TypeId(self.types.len() - 1)
    }

    pub(crate) fn type_path(&self, type_id: TypeId) -> &str {
        &self.types[type_id.0].path
    }

    pub(crate) fn family_indices(&self) -> BTreeMap<&str, u32> {
        (0..)
            .zip(&self.families)
            .map(|(index, name)| (name.as_str(), index))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_different_value_gets_the_module_and_a_number() {
        let mut interned = Interned::default();
        assert_eq!(interned.intern(1, "CBaseEntity", "v6745"), 0);
        assert_eq!(interned.intern(2, "CBaseEntity", "v6745"), 1);
        assert_eq!(interned.intern(1, "CBaseEntity", "v6805"), 0);
        assert_eq!(interned.intern(3, "CBaseEntity", "v6805"), 2);
        let names: Vec<&str> = interned.iter().map(|(_, _, name)| name).collect();
        assert_eq!(
            names,
            [
                "CBaseEntity",
                "CBaseEntity__v6745_1",
                "CBaseEntity__v6805_1"
            ]
        );
    }
}
