use soular_definitions::StoredGameplay;
use soular_game_data::{
    AuthoredScaling, AuthoredValue, Definition, DefinitionName, Gameplay, PropertyName,
};
use soular_ids::GameVersion;
use soular_test_support::{TemporaryDirectory, TestResult};

use super::*;
use crate::paths::workspace_stores;

#[test]
#[ignore = "requires exact archived gameplay catalogs"]
fn generated_gameplay_matches_every_archived_catalog() -> TestResult {
    let stores = workspace_stores();
    let asset_root = stores.root();
    let catalog_root = asset_root;
    let archive = AssetStore::new(asset_root);
    let archived = archived_versions(asset_root)?;
    assert!(Gameplay::game_versions().eq(archived));
    let libraries = LibraryStore::new(asset_root);
    let stored_gameplay =
        GameplayStore::new(stores.root()).load(&VersionTable::from_directory(stores.root())?)?;
    for version in Gameplay::game_versions() {
        let set = &stored_gameplay.sets[&stored_gameplay.game_versions[&version].set_sha256];
        let gameplay = Gameplay::from_game_version(version).ok_or("missing generated build")?;
        let catalog = Catalog::open(catalog_root, version)?;
        verify_catalog_assets(
            &archive,
            &manifest_path(catalog_root, version),
            catalog.manifest(),
        )?;
        verify_source(gameplay, &catalog);
        verify_heroes_and_weapons(gameplay, &catalog, set, &stored_gameplay)?;
        let path = manifest_path(catalog_root, version);
        let raw = catalog
            .resource(HEROES_RESOURCE_PATH)?
            .ok_or("missing hero resource")?;
        let raw = raw.as_object().ok_or("invalid hero resource")?;
        let native =
            health::native_rule(&libraries.library_of_version(version, GameLibrary::Server)?)?;
        for hero in gameplay.heroes() {
            let expected = health::hero_rule(hero.name(), raw, native, &path)?.unwrap_or(native);
            let actual = gameplay
                .low_health_rule(hero.id())
                .ok_or("missing hero rule")?;
            assert_eq!(
                expected.values().map(f32::to_bits),
                [
                    actual.min_health,
                    actual.max_health,
                    actual.fraction_at_min,
                    actual.fraction_at_max
                ]
                .map(f32::to_bits),
                "{version} {}",
                hero.name()
            );
        }
        assert!(
            gameplay
                .released_heroes()
                .map(soular_game_data::Hero::id)
                .eq(released_heroes(&catalog, raw, &path)?),
            "{version}: released hero IDs differ from VData"
        );
        let value = catalog
            .resource(ABILITIES_RESOURCE_PATH)?
            .ok_or("missing ability resource")?;
        let abilities =
            AbilityDefinitions::from_vdata(&value).ok_or("incorrect ability resource")?;
        assert_eq!(
            gameplay.definitions().count(),
            abilities.definitions().count(),
            "{version}"
        );
        for source in abilities.definitions() {
            let name = DefinitionName::new(source.name());
            let generated = gameplay
                .definition(name)
                .ok_or_else(|| format!("{version} is missing {}", source.name()))?;
            let definition = &stored_gameplay.definitions[&set.definitions[source.name()]];
            verify_definition(generated, source, definition)
                .map_err(|error| format!("{version} {}: {error}", source.name()))?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires installed client and server libraries"]
fn installed_spectator_client_and_server_have_identical_native_health_defaults() -> TestResult {
    crate::schema_builder::refuse_if_steam_runs()?;
    let root = crate::paths::game_root();
    let server = root.join(GameLibrary::Server.relative_path());
    let client = health::native_rule(&server.with_file_name("client.dll"))?;
    let server = health::native_rule(&server)?;
    assert_eq!(
        client.values().map(f32::to_bits),
        server.values().map(f32::to_bits)
    );
    Ok(())
}

#[test]
fn export_requires_the_archived_content_manifest_and_asset_digests() -> TestResult {
    let directory = TemporaryDirectory::new("gameplay-export-source")?;
    let archive_root = &directory.path();
    let archive = AssetStore::new(archive_root);
    let game_version = GameVersion(6821);
    let source_path = manifest_path(archive_root, game_version);
    let sha256 = Sha256::from_content(b"verified asset");
    let sources = soular_game_data::AssetsManifest::new(
        game_version,
        "1".parse()?,
        BTreeMap::from([(
            "game/citadel/steam.inf".to_owned(),
            soular_game_data::StoredAsset {
                size_bytes: 14,
                sha256,
            },
        )]),
    );
    soular_store::replace(
        &source_path,
        soular_definitions::canonical_json(&sources)?.as_bytes(),
    )?;
    let mut manifest = CatalogManifest {
        game_version,
        source_revision: 1,
        content_manifest_id: "1".parse()?,
        library_manifest_id: "2".parse()?,
        assets: BTreeMap::from([(String::from("game/citadel/steam.inf"), sha256)]),
        resources: BTreeMap::new(),
        heroes: BTreeMap::new(),
        weapons: BTreeMap::new(),
    };
    let verify = |manifest: &CatalogManifest| {
        verify_catalog_assets(
            &archive,
            &manifest_path(archive_root, game_version),
            manifest,
        )
    };

    verify(&manifest)?;
    manifest.content_manifest_id = "2".parse()?;
    assert!(matches!(
        verify(&manifest),
        Err(XtaskError::GameData(GameDataError::InvalidGameFile { .. }))
    ));

    manifest.content_manifest_id = "1".parse()?;
    manifest.assets.insert(
        "game/citadel/steam.inf".to_owned(),
        Sha256::from_content(b"different asset"),
    );
    assert!(matches!(
        verify(&manifest),
        Err(XtaskError::GameData(GameDataError::InvalidGameFile { .. }))
    ));
    Ok(())
}

fn verify_source(gameplay: &Gameplay, catalog: &Catalog) {
    let source = gameplay.source();
    let manifest = catalog.manifest();
    assert_eq!(gameplay.game_version(), manifest.game_version);
    assert_eq!(source.revision, manifest.source_revision);
    assert_eq!(
        source.content_manifest_id,
        manifest.content_manifest_id.to_string()
    );
    assert_eq!(
        source.library_manifest_id,
        manifest.library_manifest_id.to_string()
    );
    assert_eq!(
        source.heroes_resource_sha256,
        manifest.resources[HEROES_RESOURCE_PATH].resource_sha256,
    );
    assert_eq!(
        source.abilities_resource_sha256,
        manifest.resources[ABILITIES_RESOURCE_PATH].resource_sha256,
    );
}

fn verify_heroes_and_weapons(
    gameplay: &Gameplay,
    catalog: &Catalog,
    set: &GameplaySet,
    stored: &StoredGameplay,
) -> TestResult {
    assert_eq!(gameplay.heroes().count(), catalog.heroes().count());
    for source in catalog.heroes() {
        let hero = gameplay.hero(source.id).ok_or("missing hero")?;
        assert_eq!(hero.id(), source.id);
        assert_eq!(hero.name(), source.internal_name);
        assert_eq!(hero.name_english(), source.name_english.as_deref());
        assert_eq!(
            hero.primary_weapon_name().map(DefinitionName::source_name),
            source.primary_weapon.as_deref(),
        );
        assert_eq!(
            gameplay
                .primary_weapon(source.id)
                .map(|weapon| weapon.name().source_name()),
            catalog
                .primary_weapon(source.id)
                .map(|weapon| weapon.internal_name.as_str()),
        );
        assert_eq!(hero.starting_stats().count(), source.starting_stats.len());
        let stored_hero = &stored.heroes[&set.heroes[&source.id].sha256];
        for (name, value) in &source.starting_stats {
            verify_authored_field(
                hero.starting_stat(name).ok_or("missing starting stat")?,
                value,
                &stored_hero.starting_stats[name],
            )?;
        }
    }
    assert_eq!(gameplay.weapons().count(), catalog.weapons().count());
    for source in catalog.weapons() {
        let weapon = gameplay
            .weapon(DefinitionName::new(&source.internal_name))
            .ok_or("missing primary weapon")?;
        assert_eq!(
            weapon.primary_profile().map(<[_]>::len),
            source.primary_profile().map(BTreeMap::len),
        );
        let stored_profile = stored.weapons[&set.weapons[&source.internal_name]]
            .primary_profile
            .as_ref();
        for (name, value) in source.primary_profile().into_iter().flatten() {
            verify_authored_field(
                weapon.primary_field(name).ok_or("missing weapon field")?,
                value,
                &stored_profile.ok_or("missing stored weapon profile")?[name],
            )?;
        }
    }
    Ok(())
}

fn verify_definition(
    generated: &Definition,
    source: soular_game_data::AbilityDefinition<'_>,
    stored: &GameplayDefinition,
) -> TestResult {
    assert_eq!(generated.name().source_name(), source.name());
    assert_eq!(generated.kind(), source.kind());
    assert_eq!(generated.item_tier(), source.item_tier());
    assert_eq!(generated.properties().count(), source.properties().count());
    for source in source.properties() {
        let property = generated
            .property(PropertyName::new(source.name()))
            .ok_or("missing property")?;
        let stored = &stored.properties[source.name()];
        let result = (|| {
            verify_property_value(property.base(), source.base(), stored.base.as_ref())?;
            verify_property_value(
                property.street_brawl(),
                source.street_brawl(),
                stored.street_brawl.as_ref(),
            )?;
            verify_property_value(
                property.disabled(),
                source.disabled(),
                stored.disabled.as_ref(),
            )?;
            verify_scaling(
                property.scaling(),
                source.scaling(),
                stored.scaling.as_ref(),
            )
        })();
        result.map_err(|error| format!("{}: {error}", source.name()))?;
    }
    Ok(())
}

fn is_stored_source(stored: Option<&GameplayValue>, source: &Value) -> TestResult<bool> {
    Ok(match stored {
        Some(GameplayValue::Source(json)) => {
            serde_json::from_value::<Value>(json.clone())? == *source
        }
        _ => false,
    })
}

fn verify_authored_field(
    generated: AuthoredValue,
    source: &Value,
    stored: &GameplayValue,
) -> TestResult {
    match generated {
        AuthoredValue::Boolean(value) => assert_eq!(source, &Value::Boolean(value)),
        AuthoredValue::Number(number) => {
            assert_eq!(source.as_f64().map(f64::to_bits), Some(number.to_bits()));
        }
        AuthoredValue::Text(text) => assert_eq!(source.as_str(), Some(text)),
        AuthoredValue::Other => assert!(is_stored_source(Some(stored), source)?),
        AuthoredValue::Meters(_) => return Err("unexpected unit conversion".into()),
    }
    Ok(())
}

fn verify_property_value(
    generated: Option<AuthoredValue>,
    source: Option<PropertyValue<'_>>,
    stored: Option<&GameplayValue>,
) -> TestResult {
    match (generated, source) {
        (None, None) => {}
        (Some(AuthoredValue::Number(value)), Some(PropertyValue::Number(source)))
        | (Some(AuthoredValue::Meters(value)), Some(PropertyValue::Meters(source))) => {
            assert_eq!(value.to_bits(), source.to_bits());
        }
        (Some(AuthoredValue::Text(text)), Some(PropertyValue::Text(source))) => {
            assert_eq!(text, source);
        }
        (Some(AuthoredValue::Other), Some(PropertyValue::Other(source))) => {
            assert!(is_stored_source(stored, source)?);
        }
        _ => return Err(format!("generated {generated:?}, source {source:?}").into()),
    }
    Ok(())
}

fn verify_scaling(
    generated: Option<AuthoredScaling>,
    source: Option<Scaling<'_>>,
    stored: Option<&GameplayScaling>,
) -> TestResult {
    match (generated, source) {
        (None, None) => {}
        (Some(AuthoredScaling::SingleStat(value)), Some(source)) => {
            let source = source.single_stat().ok_or("expected single-stat scaling")?;
            assert_eq!(value.stat, source.stat);
            verify_coefficients(value.coefficients, source.coefficients);
        }
        (Some(AuthoredScaling::HealingBoon(value)), Some(source)) => {
            verify_coefficients(
                value,
                source
                    .healing_boon()
                    .ok_or("expected healing boon scaling")?,
            );
        }
        (Some(AuthoredScaling::HealingSpirit(value)), Some(source)) => {
            verify_coefficients(
                value,
                source
                    .healing_spirit()
                    .ok_or("expected healing spirit scaling")?,
            );
        }
        (Some(AuthoredScaling::Other { class }), Some(source)) => {
            assert_eq!(class, source.class());
            let Some(GameplayScaling::Other { source: json, .. }) = stored else {
                return Err(format!("stored scaling {stored:?}").into());
            };
            assert_eq!(
                serde_json::from_value::<Value>(json.clone())?,
                *source.source()
            );
        }
        _ => return Err(format!("generated {generated:?}, source {source:?}").into()),
    }
    Ok(())
}

fn verify_coefficients(generated: ScaleCoefficients, source: ScaleCoefficients) {
    assert_eq!(
        generated.normal.map(f64::to_bits),
        source.normal.map(f64::to_bits)
    );
    assert_eq!(
        generated.street_brawl.map(f64::to_bits),
        source.street_brawl.map(f64::to_bits)
    );
}

#[test]
fn authored_thresholds_inherit_by_field_and_invalid_overrides_fail_export() -> TestResult {
    let defaults =
        GameplayLowHealthRule::from_values([600., 1200., 0.4, 0.15]).ok_or("invalid fixture")?;
    let parent = Value::Object(BTreeMap::from([(
        "m_flMaxLowHealthPercentage".into(),
        Value::Float32(0.3_f32.to_bits()),
    )]));
    let child = Value::Object(BTreeMap::from([
        ("_base".into(), Value::String("base".into())),
        (
            "m_flMinLowHealthPercentage".into(),
            Value::Float32(0.12_f32.to_bits()),
        ),
    ]));
    let mut raw = BTreeMap::from([("base".into(), parent), ("child".into(), child)]);
    let path = Path::new("heroes.vdata_c");
    let inherited =
        health::hero_rule("child", &raw, defaults, path)?.ok_or("missing authored overrides")?;
    assert_eq!(
        inherited.values().map(f32::to_bits),
        [600., 1200., 0.3, 0.12].map(f32::to_bits)
    );
    raw.insert(
        "base".into(),
        Value::Object(BTreeMap::from([(
            "_base".into(),
            Value::String("child".into()),
        )])),
    );
    assert!(health::hero_rule("child", &raw, defaults, path).is_err());
    raw.insert(
        "base".into(),
        Value::Object(BTreeMap::from([(
            "m_flMaxHealthForThreshold".into(),
            Value::UInt32(0),
        )])),
    );
    assert!(health::hero_rule("child", &raw, defaults, path).is_err());
    Ok(())
}
