use std::collections::{BTreeMap, BTreeSet};

use soular_corpus::DemoSelection;
use soular_definitions::{GameData, TypeSet, workspace_stores};
use soular_demo::entities::{ClassFilter, EntityChangeKind, EntityOptions, FieldValue};
use soular_demo::ids::GameVersion;
use soular_demo::protos::PACKET_ENTITIES_MESSAGE_ID;
use soular_test_support::valve_names::PLAYER_PAWN_CLASS_NAME;

use crate::support::{CorpusDemo, TestResult, demos, entity_reader, try_in_parallel};

const FIELDS: [(&str, &str, &str); 5] = [
    ("CBeam", "m_nBeamType", "BeamType_t"),
    (
        PLAYER_PAWN_CLASS_NAME,
        "m_eZipLineLaneColor",
        "CMsgLaneColor",
    ),
    ("CCitadelTeam", "m_nFlexSlotsUnlocked", "EFlexSlotTypes_t"),
    (
        "CCitadel_Destroyable_Building",
        "m_nTakeDamageFlags",
        "TakeDamageFlags_t",
    ),
    (
        "CNPC_BaseDefenseSentry",
        "m_nTakeDamageFlags",
        "TakeDamageFlags_t",
    ),
];

const FLAGS_TYPES: [&str; 2] = ["EFlexSlotTypes_t", "TakeDamageFlags_t"];

type Observations = BTreeSet<(GameVersion, Readings)>;
type Declarations = BTreeMap<(GameVersion, &'static str), BTreeSet<i128>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Readings {
    is_signed: bool,
    unsigned: i128,
    signed: i128,
}

impl Readings {
    fn of(value: FieldValue<'_>) -> Option<Self> {
        let bits = match value {
            FieldValue::Signed(signed) => zigzag_encode(signed),
            FieldValue::Unsigned(unsigned) => unsigned,
            FieldValue::Bool(_)
            | FieldValue::Float(_)
            | FieldValue::Floats(_)
            | FieldValue::String(_)
            | FieldValue::Bytes(_)
            | FieldValue::Presence(_)
            | FieldValue::ElementCount(_) => return None,
        };
        Some(Self {
            is_signed: matches!(value, FieldValue::Signed(_)),
            unsigned: i128::from(bits),
            signed: i128::from(zigzag_decode(bits)),
        })
    }
}

#[test]
fn the_varint_enum_fields_have_the_sign_whose_values_are_declared() -> TestResult {
    let game_data = GameData::from_directory(workspace_stores().root())?;
    let corpus_demos = demos(DemoSelection::All)?;
    let seen_per_demo = try_in_parallel(&corpus_demos, seen_values)?;
    let mut seen: BTreeMap<&str, Observations> = BTreeMap::new();
    for demo_seen in seen_per_demo {
        for (type_name, demo_type_seen) in demo_seen {
            seen.entry(type_name).or_default().extend(demo_type_seen);
        }
    }
    assert!(!seen.is_empty(), "no corpus demo has a field of the types");
    let declarations = declared_values(&game_data, &seen)?;
    let mut report = Vec::new();
    let mut undeclared = Vec::new();
    for (&type_name, type_seen) in &seen {
        let mut fitting = [0_usize; 2];
        for &(game_version, readings) in type_seen {
            let declared = declarations
                .get(&(game_version, type_name))
                .ok_or_else(|| format!("{game_version}: no declaration for {type_name}"))?;
            let unsigned = is_declared(type_name, declared, readings.unsigned);
            let signed = is_declared(type_name, declared, readings.signed);
            fitting[0] += usize::from(unsigned);
            fitting[1] += usize::from(signed);
            if readings.is_signed && !signed {
                undeclared.push((game_version, type_name, readings.signed));
            } else if !readings.is_signed && !unsigned {
                undeclared.push((game_version, type_name, readings.unsigned));
            }
        }
        report.push(format!(
            "{type_name}: decoded signed {:?}; {} distinct values; unsigned reading declared {}, signed reading declared {}; values {:?}",
            type_seen.iter().map(|(_, item)| item.is_signed).collect::<BTreeSet<_>>(),
            type_seen.len(),
            fitting[0],
            fitting[1],
            type_seen
                .iter()
                .map(|(_, readings)| (readings.unsigned, readings.signed))
                .collect::<BTreeSet<_>>()
        ));
    }
    assert!(
        undeclared.is_empty(),
        "the decoder's reading gives undeclared values {undeclared:?}\n{}",
        report.join("\n")
    );
    Ok(())
}

fn seen_values(demo: &CorpusDemo) -> TestResult<BTreeMap<&'static str, Observations>> {
    let options = EntityOptions {
        classes: ClassFilter::only(FIELDS.map(|(class_name, _, _)| class_name)),
        ..EntityOptions::default()
    };
    let game_version = demo.manifest_entry.game_version;
    let mut reader = entity_reader(&demo.path, options)?;
    let mut seen: BTreeMap<&'static str, Observations> = BTreeMap::new();
    let mut keys_by_class = Vec::new();
    while let Some(header) = reader.next_header()? {
        if header.message_id != PACKET_ENTITIES_MESSAGE_ID {
            continue;
        }
        let Some(entities) = reader.entities() else {
            continue;
        };
        if keys_by_class.is_empty() {
            for (class_name, field_name, type_name) in FIELDS {
                if let Ok(key) = entities.schema().field_key(class_name, field_name) {
                    let index = key.class_id().as_usize();
                    if index >= keys_by_class.len() {
                        keys_by_class.resize_with(index + 1, Vec::new);
                    }
                    keys_by_class[index].push((key, type_name));
                }
            }
        }
        for change in reader.entity_changes() {
            let Some(keys) = keys_by_class.get(change.class_id().as_usize()) else {
                continue;
            };
            for (key, type_name) in keys {
                if change.kind() == EntityChangeKind::Updated
                    && !change.paths().contains(&key.path())
                {
                    continue;
                }
                let Some(value) = entities
                    .get(change.entity_index())
                    .and_then(|entity| entity.value(key))
                else {
                    continue;
                };
                let Some(readings) = Readings::of(value) else {
                    continue;
                };
                seen.entry(type_name)
                    .or_default()
                    .insert((game_version, readings));
            }
        }
    }
    Ok(seen)
}

fn declared_values(
    game_data: &GameData,
    seen: &BTreeMap<&'static str, Observations>,
) -> TestResult<Declarations> {
    let versions: BTreeSet<_> = seen
        .values()
        .flat_map(|values| values.iter().map(|(version, _)| *version))
        .collect();
    let mut declarations = BTreeMap::new();
    for module in &game_data.type_sets {
        if !module
            .game_versions
            .iter()
            .any(|version| versions.contains(version))
        {
            continue;
        }
        let type_set = TypeSet::from_store(&game_data.store, &module.sha256)?;
        for enumeration in type_set.enums {
            let Some((&type_name, _)) = seen.get_key_value(enumeration.name.as_str()) else {
                continue;
            };
            let values: BTreeSet<_> = enumeration.values.iter().map(|value| value.value).collect();
            for &version in &module.game_versions {
                declarations.insert((version, type_name), values.clone());
            }
        }
    }
    Ok(declarations)
}

fn is_declared(type_name: &str, declared: &BTreeSet<i128>, value: i128) -> bool {
    if FLAGS_TYPES.contains(&type_name) {
        let every_flag = declared.iter().fold(0, |flags, flag| flags | flag);
        value >= 0 && value & !every_flag == 0
    } else {
        declared.contains(&value)
    }
}

fn zigzag_encode(value: i64) -> u64 {
    (value.cast_unsigned() << 1) ^ (value >> 63).cast_unsigned()
}

fn zigzag_decode(bits: u64) -> i64 {
    (bits >> 1).cast_signed() ^ -((bits & 1).cast_signed())
}
