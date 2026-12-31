use std::collections::{HashMap, HashSet};

use soular_ids::{ClassId, EntityIndex};

use super::{Entities, Entity, EntityView};
use crate::field_path::FieldPath;
use crate::state::is_same_value;
use crate::value::FieldValue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityDifference {
    pub entity_index: EntityIndex,
    pub class_id: ClassId,
    /// `None` for a missing entity or a serial/class mismatch; otherwise lists each differing field.
    pub path: Option<FieldPath>,
}

impl Entities {
    /// Compares visible entities only, matching full-packet snapshots. Allocates; intended for tests and tools.
    pub fn differences_from(&self, other: &Entities) -> Vec<EntityDifference> {
        let mut differences = Vec::new();
        for (position, (left_entry, right_entry)) in self
            .entities_by_index
            .iter()
            .zip(&other.entities_by_index)
            .enumerate()
        {
            let Some(entity_index) = EntityIndex::from_position(position) else {
                break;
            };
            match (
                visible_entity(left_entry.as_ref()),
                visible_entity(right_entry.as_ref()),
            ) {
                (None, None) => {}
                (Some(left_entity), Some(right_entity))
                    if left_entity.serial_number == right_entity.serial_number
                        && left_entity.class_id == right_entity.class_id =>
                {
                    let (Some(left_class), Some(right_class)) = (
                        self.schema.class(left_entity.class_id),
                        other.schema.class(right_entity.class_id),
                    ) else {
                        continue;
                    };
                    let left_view = EntityView {
                        entity_index,
                        entity: left_entity,
                        class: left_class,
                        schema: &self.schema,
                    };
                    let right_view = EntityView {
                        entity_index,
                        entity: right_entity,
                        class: right_class,
                        schema: &other.schema,
                    };
                    value_differences(&left_view, &right_view, &mut differences);
                }
                (left_entity, right_entity) => {
                    let Some(entity) = left_entity.or(right_entity) else {
                        continue;
                    };
                    differences.push(EntityDifference {
                        entity_index,
                        class_id: entity.class_id,
                        path: None,
                    });
                }
            }
        }
        differences
    }
}

fn value_differences(
    left_view: &EntityView<'_>,
    right_view: &EntityView<'_>,
    differences: &mut Vec<EntityDifference>,
) {
    let mut push_difference = |path: FieldPath| {
        differences.push(EntityDifference {
            entity_index: left_view.entity_index(),
            class_id: left_view.class_id(),
            path: Some(path),
        });
    };
    let left_values = left_view.values();
    let right_values = right_view.values();
    let has_same_paths = left_values.len() == right_values.len()
        && left_values
            .iter()
            .zip(&right_values)
            .all(|((left_path, _), (right_path, _))| left_path == right_path);
    if has_same_paths {
        for ((path, left_value), (_, right_value)) in left_values.iter().zip(&right_values) {
            if !is_same_value(left_value, right_value) {
                push_difference(*path);
            }
        }
        return;
    }
    let right_by_path: HashMap<FieldPath, FieldValue<'_>> = right_values.into_iter().collect();
    let left_paths: HashSet<FieldPath> = left_values.iter().map(|(path, _)| *path).collect();
    for (path, left_value) in &left_values {
        if right_by_path
            .get(path)
            .is_none_or(|right_value| !is_same_value(left_value, right_value))
        {
            push_difference(*path);
        }
    }
    for path in right_by_path
        .keys()
        .filter(|path| !left_paths.contains(path))
    {
        push_difference(*path);
    }
}

fn visible_entity(entry: Option<&Entity>) -> Option<&Entity> {
    entry.filter(|entity| entity.is_visible)
}
