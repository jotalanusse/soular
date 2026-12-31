use std::collections::BTreeMap;

use serde_json::Value;

#[derive(Default)]
struct Version {
    replay_count: u64,
    descriptor: Option<Value>,
    catalog: Option<Value>,
    protobuf: BTreeMap<String, Value>,
    entities: BTreeMap<String, Value>,
}

pub(super) fn aggregate(mut report: Value) -> Result<Value, String> {
    let replays = report
        .get_mut("replays")
        .and_then(Value::as_array_mut)
        .ok_or("missing replay evidence array")?;
    let mut versions = BTreeMap::<u64, Version>::new();
    for replay in replays {
        let row = replay.as_object_mut().ok_or("invalid replay evidence")?;
        let version = row
            .get("game_version")
            .and_then(Value::as_u64)
            .ok_or("missing game version")?;
        let target = versions.entry(version).or_default();
        target.replay_count += 1;
        identity(&mut target.descriptor, row.get("descriptor_sha256"))?;
        identity(&mut target.catalog, row.get("message_catalog_sha256"))?;
        fields(
            &mut target.protobuf,
            row.remove("protobuf_fields"),
            &["message_type", "field_number"],
        )?;
        fields(
            &mut target.entities,
            row.remove("entity_fields"),
            &["class_id", "field_path"],
        )?;
    }
    let versions = versions
        .into_iter()
        .map(|(version, evidence)| {
            serde_json::json!({
                "game_version": version,
                "replay_count": evidence.replay_count,
                "descriptor_sha256": evidence.descriptor,
                "message_catalog_sha256": evidence.catalog,
                "protobuf_fields": evidence.protobuf.into_values().collect::<Vec<_>>(),
                "entity_fields": evidence.entities.into_values().collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    let root = report.as_object_mut().ok_or("report is not an object")?;
    root.insert("inventory_layout".to_owned(), Value::from("per_version_v1"));
    root.insert("versions".to_owned(), Value::Array(versions));
    Ok(report)
}

fn identity(target: &mut Option<Value>, value: Option<&Value>) -> Result<(), String> {
    let value = value.ok_or("missing version source identity")?;
    if let Some(target) = target {
        if target != value {
            return Err("conflicting source identities within one version".to_owned());
        }
    } else {
        *target = Some(value.clone());
    }
    Ok(())
}

fn fields(
    target: &mut BTreeMap<String, Value>,
    fields: Option<Value>,
    identities: &[&str],
) -> Result<(), String> {
    let Some(Value::Array(fields)) = fields else {
        return Err("missing field inventory".to_owned());
    };
    for field in fields {
        let object = field.as_object().ok_or("invalid field inventory record")?;
        let key = serde_json::to_string(
            &identities
                .iter()
                .map(|key| object.get(*key).ok_or("missing field identity"))
                .collect::<Result<Vec<_>, _>>()?,
        )
        .map_err(|_| "field identity serialization")?;
        if let Some(previous) = target.get_mut(&key) {
            let previous = previous.as_object_mut().ok_or("invalid target field")?;
            for (name, value) in object {
                if !identities.contains(&name.as_str()) {
                    merge(
                        previous.entry(name.clone()).or_insert(Value::from(0)),
                        value,
                    )?;
                }
            }
        } else {
            target.insert(key, field);
        }
    }
    Ok(())
}

fn merge(target: &mut Value, source: &Value) -> Result<(), String> {
    match (target, source) {
        (Value::Number(target), Value::Number(source)) => {
            let sum = target
                .as_u64()
                .and_then(|target| {
                    source
                        .as_u64()
                        .and_then(|source| target.checked_add(source))
                })
                .ok_or("invalid or overflowing inventory counter")?;
            *target = sum.into();
        }
        (Value::Object(target), Value::Object(source)) => {
            for (key, source) in source {
                if let Some(target) = target.get_mut(key) {
                    merge(target, source)?;
                } else {
                    target.insert(key.clone(), source.clone());
                }
            }
        }
        _ => return Err("non-counter field in inventory aggregation".to_owned()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn replay(version: u64, occurrences: u64) -> Value {
        json!({"game_version":version,"descriptor_sha256":"descriptor","message_catalog_sha256":"catalog","metadata_sha256":"unchanged","region_count":19,
          "protobuf_fields":[{"message_type":"M","field_number":3,"wire_occurrences":occurrences,"regions_by_status":{"opaque":{"spans":2,"bits":16}}}],
          "entity_fields":[{"class_id":4,"field_path":[2,7],"observed":{"spans":occurrences,"bits":9},"presence_selectors":{"31":1},"negative_zero_components":1}]
        })
    }

    #[test]
    fn version_aggregation_adds_only_counter_units_and_keeps_replay_commitments()
    -> Result<(), String> {
        let source = json!({"schema_version":1,"replays":[replay(1,3),replay(1,5),replay(2,7)]});
        let result = aggregate(source.clone())?;
        assert_eq!(
            result["replays"][0]["metadata_sha256"],
            source["replays"][0]["metadata_sha256"]
        );
        assert_eq!(result["replays"][0]["region_count"], 19);
        assert!(result["replays"][0].get("entity_fields").is_none());
        assert_eq!(result["versions"][0]["replay_count"], 2);
        assert_eq!(
            result["versions"][0]["protobuf_fields"][0]["wire_occurrences"],
            8
        );
        assert_eq!(
            result["versions"][0]["protobuf_fields"][0]["regions_by_status"]["opaque"]["bits"],
            32
        );
        assert_eq!(
            result["versions"][0]["entity_fields"][0]["presence_selectors"]["31"],
            2
        );
        assert_eq!(
            result["versions"][0]["entity_fields"][0]["negative_zero_components"],
            2
        );
        assert_eq!(
            result["versions"][1]["protobuf_fields"][0]["wire_occurrences"],
            7
        );
        Ok(())
    }

    #[test]
    fn aggregation_rejects_identity_conflicts_and_counter_overflow() {
        let mut conflicting = replay(1, 1);
        conflicting["message_catalog_sha256"] = Value::from("different");
        assert!(aggregate(json!({"replays":[replay(1,1),conflicting]})).is_err());
        assert!(aggregate(json!({"replays":[replay(1,u64::MAX),replay(1,1)]})).is_err());
        let mut target = Value::Object(serde_json::Map::new());
        assert!(merge(&mut target, &Value::from(1)).is_err());
    }
}
