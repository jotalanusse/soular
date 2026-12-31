use super::*;
use crate::replay::map::MapLayer;
use crate::replay::model::statistics::{Measurement, Period};

#[test]
fn dashboard_choices_last_until_the_next_replay_opens() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(2200.), px(2000.)))? else {
        return Ok(());
    };
    page.visual.simulate_keystrokes("up");
    page.cx.refresh()?;
    map_layers::toggle("Players", &mut page.visual, &mut page.cx)?;
    select_statistic(
        &mut page.visual,
        &mut page.cx,
        "trend-picker",
        "Hero damage",
    )?;
    click(&mut page.visual, "trend-picker-period")?;
    page.cx.refresh()?;
    page.visual.simulate_keystrokes("down enter");
    page.cx.refresh()?;
    click(&mut page.visual, "replay-tab-Comparison")?;
    page.cx.refresh()?;
    assert!(page.visual.debug_bounds("lane-comparison-metric").is_some());
    page.cx.read(|app| {
        let dashboard = page.dashboard.read(app);
        assert_eq!(
            dashboard.plots()[0].measurement(),
            Measurement::new(Statistic::HeroDamage, Period::ThirtySeconds)
        );
        assert_eq!(
            dashboard.selected_playback_speed(app),
            Some(PlaybackSpeed::Double)
        );
        assert!(!dashboard.map_layers.visible(MapLayer::Players));
    });

    let replay = Arc::clone(&page.prepared);
    page.view.update(&mut page.cx, |view, cx| {
        let path = view.opened.as_ref().expect("open replay").path.clone();
        let load = PendingLoad::start_with(path, cx, move |path, _, _, _, _| {
            Ok(OpenedReplay {
                path: path.to_path_buf(),
                record: None,
                replay,
            })
        });
        view.begin_load(load, cx);
    });
    page.cx.run_until_parked();
    page.cx.refresh()?;
    assert!(page.visual.debug_bounds("trend-picker").is_some());
    page.cx.read(|app| {
        let dashboard = page
            .view
            .read(app)
            .dashboard
            .as_ref()
            .expect("dashboard reopened")
            .read(app);
        for plot in dashboard.plots() {
            assert_eq!(
                plot.measurement(),
                Measurement::new(Statistic::NetWorth, Period::Cumulative)
            );
        }
        assert_eq!(
            dashboard.selected_playback_speed(app),
            Some(PlaybackSpeed::Normal)
        );
        #[cfg(not(feature = "frame-bench"))]
        assert!(dashboard.map_layers.visible(MapLayer::Players));
        assert_eq!(dashboard.displayed_tick(), page.prepared.time.victory);
    });
    Ok(())
}
