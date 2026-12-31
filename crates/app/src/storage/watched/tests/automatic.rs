use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use gpui::{AppContext as _, VisualTestContext, px, size};
use steamlocate::SteamDir;

use soular_test_support::TestResult;

use super::{install, settle};
use crate::settings::SettingsPage;
use crate::storage::tests::install_temporary;
use crate::storage::watched::{
    Discovery, State, add,
    discovery::{DEADLOCK_APP_ID, replay_directories},
    toggle_discovery,
};
use crate::test_support::{bounds, click, open_window, test_context};

#[test]
fn settings_toggle_steam_discovery_without_losing_a_manual_watch() -> TestResult {
    static STEAM: OnceLock<PathBuf> = OnceLock::new();
    let root = tempfile::tempdir()?;
    let steam = root.path().join("Steam");
    let apps = steam.join("steamapps");
    let replays = apps.join("common/Deadlock/game/citadel/replays");
    fs::create_dir_all(&replays)?;
    let replays = replays.canonicalize()?;
    fs::write(
        apps.join(format!("appmanifest_{DEADLOCK_APP_ID}.acf")),
        format!(r#""AppState" {{ "appid" "{DEADLOCK_APP_ID}" "installdir" "Deadlock" }}"#),
    )?;
    STEAM.set(steam).expect("first installation");
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    cx.update(|app| {
        app.set_reduce_motion(true);
        install(app, || {
            let steam = SteamDir::from_dir(STEAM.get().expect("test installation"))
                .expect("temporary Steam directory");
            replay_directories(vec![steam])
        });
        assert_eq!(app.global::<State>().discovery, Discovery::Checking);
        toggle_discovery(app);
        assert!(!app.global::<State>().is_busy);
    });
    settle(&mut cx)?;
    let (window, _) = open_window(&mut cx, |_, app| app.new(SettingsPage::new))?;
    cx.simulate_window_resize(window, size(px(1280.), px(960.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let check_automatic = |visual: &mut VisualTestContext| -> TestResult {
        bounds(visual, "directory-path-0")?;
        assert!(visual.debug_bounds("remove-directory-0").is_none());
        visual.update(|_, app| {
            let state = app.global::<State>();
            assert_eq!(state.discovery, Discovery::Enabled);
            assert_eq!(state.directories.len(), 1);
            assert_eq!(state.directories[0].path, replays);
        });
        Ok(())
    };
    check_automatic(&mut visual)?;
    let automatic = bounds(&mut visual, "directory-path-0")?;
    click(&mut visual, "find-replays")?;
    settle(&mut cx)?;
    cx.refresh()?;
    assert!(visual.debug_bounds("directory-path-0").is_none());
    assert!(cx.read(|app| matches!(app.global::<State>().discovery, Discovery::Disabled)));
    cx.update(|app| add(app, replays.clone()));
    settle(&mut cx)?;
    cx.refresh()?;
    bounds(&mut visual, "remove-directory-0")?;
    assert_eq!(
        bounds(&mut visual, "directory-path-0")?.size.height,
        automatic.size.height
    );
    click(&mut visual, "find-replays")?;
    settle(&mut cx)?;
    cx.refresh()?;
    check_automatic(&mut visual)?;
    click(&mut visual, "find-replays")?;
    settle(&mut cx)?;
    cx.refresh()?;
    bounds(&mut visual, "remove-directory-0")?;
    cx.read(|app| {
        let state = app.global::<State>();
        assert_eq!(state.directories.len(), 1);
        assert_eq!(state.directories[0].path, replays);
        assert!(!state.directories[0].is_automatic);
    });
    cx.quit();
    Ok(())
}
