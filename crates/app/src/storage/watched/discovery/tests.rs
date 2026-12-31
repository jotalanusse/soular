use std::fs;
use std::path::Path;

use steamlocate::SteamDir;

use soular_test_support::TestResult;

use super::{DEADLOCK_APP_ID, normalize, replay_directories};

fn manifest(root: &Path, app_id: u32, name: &str) -> TestResult {
    let apps = root.join("steamapps");
    fs::create_dir_all(&apps)?;
    fs::write(
        apps.join(format!("appmanifest_{DEADLOCK_APP_ID}.acf")),
        format!(r#""AppState" {{ "appid" "{app_id}" "installdir" "{name}" }}"#),
    )?;
    Ok(())
}

#[test]
fn secondary_library_appears_when_the_replay_directory_exists() -> TestResult {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("Steam");
    let other = temp.path().join("Other library");
    let game = other.join("steamapps/common/Custom name/game/citadel");
    fs::create_dir_all(&game)?;
    manifest(&other, DEADLOCK_APP_ID, "Custom name")?;
    fs::create_dir_all(home.join("steamapps"))?;
    let path = other.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        home.join("steamapps/libraryfolders.vdf"),
        format!(r#""libraryfolders" {{ "0" {{ "path" "{path}" }} }}"#),
    )?;
    assert_eq!(
        replay_directories(vec![SteamDir::from_dir(&home)?]).len(),
        0
    );
    fs::create_dir(game.join("replays"))?;
    let directories = replay_directories(vec![SteamDir::from_dir(&home)?]);
    assert_eq!(directories, [game.canonicalize()?.join("replays")]);
    Ok(())
}

#[test]
fn primary_library_survives_a_bad_index_and_duplicate_installations() -> TestResult {
    let temp = tempfile::tempdir()?;
    let home = temp.path();
    let game = home.join("steamapps/common/Deadlock/game/citadel");
    fs::create_dir_all(game.join("addons/replays"))?;
    fs::create_dir_all(game.join("replays"))?;
    manifest(home, DEADLOCK_APP_ID, "Deadlock")?;
    fs::write(home.join("steamapps/libraryfolders.vdf"), "invalid")?;
    let directories =
        replay_directories(vec![SteamDir::from_dir(home)?, SteamDir::from_dir(home)?]);
    let game = game.canonicalize()?;
    assert_eq!(
        directories,
        [game.join("addons/replays"), game.join("replays")]
    );
    Ok(())
}

#[test]
fn discovery_follows_the_current_manifest_even_if_the_previous_installation_remains() -> TestResult
{
    let temp = tempfile::tempdir()?;
    let home = temp.path();
    for name in ["Original", "Relocated"] {
        let game = home
            .join("steamapps/common")
            .join(name)
            .join("game/citadel");
        fs::create_dir_all(game.join("replays"))?;
        manifest(home, DEADLOCK_APP_ID, name)?;
        let directories = replay_directories(vec![SteamDir::from_dir(home)?]);
        assert_eq!(directories, [game.canonicalize()?.join("replays")]);
    }
    fs::remove_file(home.join(format!("steamapps/appmanifest_{DEADLOCK_APP_ID}.acf")))?;
    assert_eq!(replay_directories(vec![SteamDir::from_dir(home)?]).len(), 0);
    Ok(())
}

#[test]
fn wrong_app_or_escaping_manifest_cannot_add_a_directory() -> TestResult {
    let temp = tempfile::tempdir()?;
    let home = temp.path();
    fs::create_dir_all(home.join("steamapps/common/Other/game/citadel/replays"))?;
    fs::create_dir_all(home.join("steamapps/Other/game/citadel/replays"))?;
    for (id, directory) in [(1, "Other"), (DEADLOCK_APP_ID, "../Other")] {
        manifest(home, id, directory)?;
        assert_eq!(replay_directories(vec![SteamDir::from_dir(home)?]).len(), 0);
    }
    Ok(())
}

#[test]
fn manual_roots_must_be_directories_below_a_volume_root() -> TestResult {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let file = dir.join("file");
    fs::write(&file, [])?;
    assert_eq!(normalize(&dir.join(".")), Some(dir.clone()));
    assert_eq!(normalize(&file), None);
    assert_eq!(normalize(&dir.join("missing")), None);
    assert_eq!(normalize(dir.ancestors().last().ok_or("no root")?), None);
    Ok(())
}

#[test]
fn an_unrelated_manifest_field_cannot_hide_a_valid_installation() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let game = root.join("steamapps/common/Deadlock/game/citadel");
    fs::create_dir_all(game.join("replays"))?;
    fs::write(
        root.join(format!("steamapps/appmanifest_{DEADLOCK_APP_ID}.acf")),
        format!(
            r#""AppState"
            {{
                "appid" "{DEADLOCK_APP_ID}"
                "installdir" "Deadlock"
                "LastOwner" ""
                "UserConfig" {{ "custom" {{ "format" "changed" }} }}
            }}"#
        ),
    )?;
    assert_eq!(
        replay_directories(vec![SteamDir::from_dir(root)?]),
        [game.canonicalize()?.join("replays")]
    );
    Ok(())
}

#[test]
fn modern_and_legacy_libraries_survive_invalid_entries_in_the_same_index() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let legacy = root.join("Legacy");
    let modern = root.join("Modern");
    let mut expected = Vec::new();
    for library in [&legacy, &modern] {
        let game = library.join("steamapps/common/Deadlock/game/citadel");
        fs::create_dir_all(game.join("replays"))?;
        manifest(library, DEADLOCK_APP_ID, "Deadlock")?;
        expected.push(game.canonicalize()?.join("replays"));
    }
    fs::create_dir_all(root.join("steamapps"))?;
    let legacy = legacy.to_string_lossy().replace('\\', "\\\\");
    let modern = modern.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        root.join("steamapps/libraryfolders.vdf"),
        format!(
            r#""LibraryFolders"
            {{
                "0" {{ "label" "no path" }}
                "1" "{legacy}"
                "2" {{ "path" "relative" }}
                "3" {{ "Path" "{modern}" }}
            }}"#
        ),
    )?;
    assert_eq!(
        replay_directories(vec![SteamDir::from_dir(root)?]),
        expected
    );
    Ok(())
}

#[test]
fn ambiguous_manifest_fields_and_missing_game_files_do_not_register_a_directory() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    manifest(root, DEADLOCK_APP_ID, "Missing")?;
    assert_eq!(replay_directories(vec![SteamDir::from_dir(root)?]).len(), 0);
    fs::create_dir_all(root.join("steamapps/common/Deadlock/game/citadel/replays"))?;
    fs::write(
        root.join(format!("steamapps/appmanifest_{DEADLOCK_APP_ID}.acf")),
        format!(
            r#""AppState" {{ "appid" "{DEADLOCK_APP_ID}" "AppId" "1" "installdir" "Deadlock" }}"#
        ),
    )?;
    assert_eq!(replay_directories(vec![SteamDir::from_dir(root)?]).len(), 0);
    Ok(())
}
