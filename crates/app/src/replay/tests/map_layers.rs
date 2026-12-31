use gpui::{
    Entity, Hsla, Modifiers, PathPaint, TestAppContext, VisualTestContext, point, px, size,
};
use gpui_kit::component::ActiveTheme as _;
use soular_analysis::{GameTick, MatchTeam};
use soular_test_support::TestResult;

use crate::replay::dashboard::Dashboard;
use crate::replay::drawn_paths::scene_paints;
use crate::replay::map::MapLayer;
use crate::replay::map::painted_bounds::MapBounds as _;
use crate::replay::marker_geometry::marker_fill;

pub(super) fn check_controls(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    dashboard: &Entity<Dashboard>,
) -> TestResult {
    let tick = cx.read(|cx| dashboard.read(cx).displayed_tick());
    let walkers = painted_walkers(visual)?;
    assert!(walkers > 0, "expected live Walkers on the map");
    toggle("Team structures", visual, cx)?;
    assert_eq!(painted_walkers(visual)?, 0);
    assert!(visual.map_bounds("map-amber-patron").is_some());
    toggle("Team structures", visual, cx)?;
    assert_eq!(painted_walkers(visual)?, walkers);

    for (layer, markers) in [
        ("Players", &["map-player", "map-player-image"][..]),
        ("Patrons", &["map-amber-patron", "map-sapphire-patron"][..]),
        ("Mid boss", &["map-mid-boss"][..]),
        ("Shops", &["map-shop"][..]),
        ("Camps", &["map-camp"][..]),
    ] {
        for &id in markers {
            assert!(visual.map_bounds(id).is_some(), "{id}");
        }
        toggle(layer, visual, cx)?;
        for &id in markers {
            assert!(visual.map_bounds(id).is_none(), "{id} still visible");
        }
        assert!(visual.map_bounds("map-sacrifice").is_some());
        assert_eq!(painted_walkers(visual)?, walkers);
        cx.read(|cx| {
            let view = dashboard.read(cx);
            assert_eq!(view.displayed_map_tick(), Some(tick));
            assert!(view.map_layers.visible(MapLayer::Trails));
        });
        toggle(layer, visual, cx)?;
        for &id in markers {
            assert!(visual.map_bounds(id).is_some(), "{id} did not return");
        }
    }

    dashboard.update(cx, |view, cx| view.pin_tick(GameTick(19_202), cx));
    cx.refresh()?;
    assert!(visual.map_bounds("map-bridge-buff").is_some());
    toggle("Bridge buffs", visual, cx)?;
    assert!(visual.map_bounds("map-bridge-buff").is_none());
    assert!(visual.map_bounds("map-shop").is_some());
    toggle("Bridge buffs", visual, cx)?;
    assert!(visual.map_bounds("map-bridge-buff").is_some());
    check_hero_stacking(visual, cx, dashboard)?;
    dashboard.update(cx, |view, cx| view.pin_tick(tick, cx));
    cx.refresh()?;
    Ok(())
}

pub(super) fn toggle(
    label: &str,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) -> TestResult {
    let trigger = visual
        .debug_bounds("map-layers-trigger")
        .ok_or("missing layer picker")?;
    assert!(trigger.size.height >= px(32.));
    visual.simulate_click(
        point(trigger.center().x, trigger.bottom() - px(2.)),
        Modifiers::default(),
    );
    cx.refresh()?;
    visual.simulate_input(label);
    cx.refresh()?;
    visual.simulate_keystrokes("enter escape");
    cx.refresh()?;
    Ok(())
}

fn check_hero_stacking(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    dashboard: &Entity<Dashboard>,
) -> TestResult {
    let mut saw_walker = false;
    let mut saw_patron = false;
    for tick in [3, 19_202, 31_122, 50_766, 90_000, 109_256, 135_000] {
        dashboard.update(cx, |view, cx| view.pin_tick(GameTick(tick), cx));
        cx.refresh()?;
        let map = visual.debug_bounds("tactical-map").ok_or("missing map")?;
        let pits = ["map-amber-patron", "map-sapphire-patron"].map(|id| visual.map_bounds(id));
        visual.update(|window, app| {
            let scale = window.scale_factor();
            let map = map.scale(scale);
            let teams = MatchTeam::ALL.map(|team| crate::theme::color::team(team).accent);
            let interiors = teams.map(|color| marker_fill(color, app.theme().group_box));
            let paints = scene_paints(window.rendered_scene());
            let on_map = paints
                .iter()
                .enumerate()
                .filter(|(_, p)| map.contains(&p.bounds.center()));
            for (hero_order, hero) in on_map.clone().filter(|(_, p)| {
                p.color.as_solid().is_some_and(|c| interiors.contains(&c))
                    && (px(17.9).scale(scale)..=px(24.1).scale(scale))
                        .contains(&p.bounds.size.width)
                    && (p.bounds.size.width - p.bounds.size.height).0.abs() < 0.1
            }) {
                for (shape_order, shape) in on_map
                    .clone()
                    .filter(|(_, p)| p.bounds.intersects(&hero.bounds))
                {
                    if is_walker_interior(shape, scale, &interiors) {
                        assert!(hero_order < shape_order, "Walker behind hero at {tick}");
                        saw_walker = true;
                    } else if shape.color.as_solid().is_some_and(|c| teams.contains(&c))
                        && pits.iter().flatten().any(|pit| {
                            let expected = pit.scale(scale);
                            (shape.bounds.center().x - expected.center().x).0.abs() < 0.2
                                && (shape.bounds.center().y - expected.center().y).0.abs() < 0.2
                                && (shape.bounds.size.width - expected.size.width).0.abs() < 0.35
                        })
                    {
                        assert!(shape_order < hero_order, "Patron above hero at {tick}");
                        saw_patron = true;
                    }
                }
            }
        });
        if saw_walker && saw_patron {
            return Ok(());
        }
    }
    Err(
        format!("missing rendered overlap with a Walker ({saw_walker}) or Patron ({saw_patron})")
            .into(),
    )
}

fn painted_walkers(visual: &mut VisualTestContext) -> TestResult<usize> {
    let map = visual.debug_bounds("tactical-map").ok_or("missing map")?;
    Ok(visual.update(|window, app| {
        let scale = window.scale_factor();
        let interiors = MatchTeam::ALL.map(|team| {
            marker_fill(
                crate::theme::color::team(team).accent,
                app.theme().group_box,
            )
        });
        scene_paints(window.rendered_scene())
            .iter()
            .filter(|path| {
                is_walker_interior(path, scale, &interiors)
                    && map.scale(scale).contains(&path.bounds.center())
            })
            .count()
    }))
}

fn is_walker_interior(path: &PathPaint, scale: f32, interiors: &[Hsla; 2]) -> bool {
    let side = px(15.) - px(1.5) * 2.;
    path.bounds.size == size(side, side).scale(scale)
        && path
            .color
            .as_solid()
            .is_some_and(|color| interiors.contains(&color))
}
