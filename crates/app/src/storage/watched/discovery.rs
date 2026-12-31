#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use keyvalues_parser::{Obj, Value};
use steamlocate::SteamDir;

pub(super) const DEADLOCK_APP_ID: u32 = 1_422_450;

pub(super) fn defaults() -> Vec<PathBuf> {
    replay_directories(steamlocate::locate_all().unwrap_or_default())
}

pub(super) fn normalize(path: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    path.to_str()?;
    path.parent()?;
    path.is_dir().then_some(path)
}

pub(super) fn replay_directories(installations: Vec<SteamDir>) -> Vec<PathBuf> {
    let mut libraries = BTreeSet::new();
    for installation in installations {
        let root = installation.path();
        if root.is_absolute() {
            libraries.insert(root.to_owned());
            add_libraries(root, &mut libraries);
        }
    }
    let mut directories = BTreeSet::new();
    for library in libraries {
        if let Some(game) = deadlock_directory(&library) {
            for path in [game.join("replays"), game.join("addons/replays")] {
                if normalize(&path).as_ref() == Some(&path) {
                    directories.insert(path);
                }
            }
        }
    }
    directories.into_iter().collect()
}

fn add_libraries(root: &Path, libraries: &mut BTreeSet<PathBuf>) {
    let Ok(text) = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) else {
        return;
    };
    let Some(index) = object(&text, "libraryfolders") else {
        return;
    };
    for (key, entries) in index.iter() {
        if key.parse::<u32>().is_err() {
            continue;
        }
        for entry in entries {
            let path = match entry {
                Value::Str(path) => Some(path.as_ref()),
                Value::Obj(fields) => field(fields, "path"),
            };
            if let Some(path) = path.map(Path::new).filter(|path| path.is_absolute()) {
                libraries.insert(path.to_owned());
            }
        }
    }
}

fn deadlock_directory(root: &Path) -> Option<PathBuf> {
    let apps = root.join("steamapps");
    let text = fs::read_to_string(apps.join(format!("appmanifest_{DEADLOCK_APP_ID}.acf"))).ok()?;
    let app = object(&text, "AppState")?;
    if field(&app, "appid")?.parse::<u32>().ok()? != DEADLOCK_APP_ID {
        return None;
    }
    let name = Path::new(field(&app, "installdir")?);
    let mut components = name.components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return None;
    }
    normalize(&apps.join("common").join(name).join("game/citadel"))
}

fn object<'text>(text: &'text str, name: &str) -> Option<Obj<'text>> {
    let document = keyvalues_parser::parse(text.trim_start_matches('\u{feff}')).ok()?;
    match document.value {
        Value::Obj(fields) if document.key.eq_ignore_ascii_case(name) => Some(fields),
        Value::Str(_) | Value::Obj(_) => None,
    }
}

fn field<'a>(fields: &'a Obj<'_>, name: &str) -> Option<&'a str> {
    let mut values = fields
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case(name))
        .flat_map(|(_, values)| values);
    let value = values.next()?.get_str()?;
    values.next().is_none().then_some(value)
}
