use std::sync::Arc;

use gpui::{
    AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement, NoopTextSystem,
    ParentElement as _, Pixels, Render, Styled as _, Subscription, Window, WindowHandle, div,
    point, px, size,
};
use soular_game_data::HeroArt;
use soular_ids::{GameVersion, HeroId};
use soular_test_support::TestResult;

use super::{Cache, CacheStats, SIZES_PER_SOURCE};
use crate::artwork::{AppAssets, Tone, icon, portrait};
use crate::window_resize::{Phase, SETTLE, observe};

struct Pair {
    path: &'static str,
    side: Pixels,
    _resize: Subscription,
}

impl Render for Pair {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .children([Tone::Original, Tone::Grayscale].map(|tone| {
                div()
                    .size(self.side)
                    .child(icon(self.path, self.side, tone))
            }))
    }
}

struct Terrain {
    path: &'static str,
    bounds: Bounds<Pixels>,
}

impl Render for Terrain {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bounds = self.bounds;
        let path = self.path;
        gpui::canvas(
            |_, _, _| (),
            move |viewport, (), window, cx| {
                if let Some(image) = crate::artwork::terrain(path, bounds, window, cx) {
                    window
                        .paint_image(
                            viewport,
                            viewport,
                            gpui::Corners::default(),
                            image,
                            0,
                            false,
                        )
                        .expect("the terrain paints");
                }
            },
        )
        .size_full()
    }
}

fn pair(app: &mut HeadlessAppContext, path: &'static str) -> TestResult<WindowHandle<Pair>> {
    Ok(app.open_window(size(px(120.), px(80.)), |window, app| {
        window.set_scale_factor(1.);
        app.new(|cx| Pair {
            path,
            side: px(20.),
            _resize: observe(window, cx),
        })
    })?)
}

#[test]
fn icon_tints_share_device_pixels_and_resizing_releases_old_tiles() -> TestResult {
    let path = portrait(HeroId(6), HeroArt::SmallPortrait)
        .ok_or("missing small portrait")?
        .path;
    let mut app =
        HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), Arc::new(AppAssets));
    let window = pair(&mut app, path)?;
    let mut first = None;
    for (side, scale, expected, requests) in [
        (20., 1., 20, 1),
        (20., 2., 40, 2),
        (32., 1.25, 40, 2),
        (24., 1., 24, 3),
        (25., 1., 25, 4),
    ] {
        window.update(&mut app, |view, window, cx| {
            view.side = px(side);
            window.set_scale_factor(scale);
            cx.notify();
        })?;
        app.run_until_parked();
        app.update_window(window.into(), |_, window, cx| -> TestResult {
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            let [normal, muted] = scene.polychrome_sprites.as_slice() else {
                return Err("expected two painted icons".into());
            };
            assert_eq!(normal.tile.bounds, muted.tile.bounds);
            assert_eq!(normal.tile.bounds.size.width.0, expected);
            assert_ne!(normal.grayscale.as_bool(), muted.grayscale.as_bool());
            let stats = CacheStats::read(cx);
            assert_eq!(stats.pending, 0);
            assert_eq!(stats.requests, requests);
            assert!(stats.images <= SIZES_PER_SOURCE);
            let source = &cx.global::<Cache>().sources[path];
            if first.is_none() {
                first.clone_from(&source.variants[0].image);
            }
            Ok(())
        })??;
    }
    let first = first.ok_or("missing initial icon")?;
    window.update(&mut app, |_, window, cx| {
        assert!(!window.has_image_atlas_entry(&first));
        let stats = CacheStats::read(cx);
        assert_eq!(stats.images, SIZES_PER_SOURCE);
        let original = cx.global::<Cache>().sources[path].original.get();
        let original = original.and_then(Result::ok);
        assert_eq!(
            stats.bytes,
            original.as_deref().map_or(0, super::bytes) + (40 * 40 + 24 * 24 + 25 * 25) * 4
        );
        assert!(stats.hits > 0);
    })?;
    Ok(())
}

#[test]
fn resizing_reuses_the_nearest_tile_in_one_window_until_the_last_resize_settles() -> TestResult {
    let path = portrait(HeroId(6), HeroArt::SmallPortrait)
        .ok_or("missing small portrait")?
        .path;
    let mut app =
        HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), Arc::new(AppAssets));
    let first = pair(&mut app, path)?;
    let second = pair(&mut app, path)?;
    let cx = crate::test_support::headless_test_context(&app);
    app.simulate_window_scale_factor_change(first.into(), 1.);
    app.run_until_parked();
    let painted_edge = |app: &mut HeadlessAppContext, handle: WindowHandle<Pair>| {
        app.update_window(handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            window
                .rendered_scene()
                .polychrome_sprites
                .first()
                .map(|sprite| sprite.tile.bounds.size.width.0)
        })
    };
    assert_eq!(painted_edge(&mut app, first)?, Some(20));
    for side in [22., 26.] {
        cx.simulate_window_resize(first.into(), size(px(100. + side), px(80.)));
        first.update(&mut app, |view, _, cx| {
            view.side = px(side);
            cx.notify();
        })?;
        second.update(&mut app, |view, _, cx| {
            view.side = px(40.);
            cx.notify();
        })?;
        app.run_until_parked();
        app.advance_clock(SETTLE / 2);
        app.run_until_parked();
        assert_eq!(painted_edge(&mut app, second)?, Some(40));
        assert_eq!(painted_edge(&mut app, first)?, Some(20));
        first.update(&mut app, |_, _, cx| {
            assert_eq!(CacheStats::read(cx).requests, 2);
        })?;
    }
    app.advance_clock(SETTLE);
    app.run_until_parked();
    assert_eq!(painted_edge(&mut app, first)?, Some(26));
    first.update(&mut app, |_, _, cx| {
        assert_eq!(CacheStats::read(cx).requests, 3);
        assert_eq!(Phase::read(first.into(), cx), Phase::Settled);
    })?;
    cx.simulate_window_resize(first.into(), size(px(135.), px(80.)));
    app.run_until_parked();
    assert_eq!(
        app.update(|app| Phase::read(first.into(), app)),
        Phase::Active
    );
    app.update_window(first.into(), |_, window, _| window.remove_window())?;
    app.run_until_parked();
    assert_eq!(
        app.update(|app| Phase::read(first.into(), app)),
        Phase::Settled
    );
    Ok(())
}

#[test]
fn panning_reuses_terrain_and_zoom_stops_at_the_source_resolution() -> TestResult {
    let map =
        crate::artwork::replay_map_artwork(GameVersion(6819), "start").ok_or("missing Midtown")?;
    let path = crate::artwork::map_image(&map.surface).ok_or("missing surface")?;
    let mut app =
        HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), Arc::new(AppAssets));
    let window = app.open_window(size(px(512.), px(512.)), |window, app| {
        window.set_scale_factor(1.);
        app.new(|_| Terrain {
            path,
            bounds: Bounds::default(),
        })
    })?;
    for (offset, edge, expected, requests) in [
        (0., 350., Some(384), 1),
        (-60., 350., Some(384), 1),
        (-50., 383., Some(384), 1),
        (-70., 385., Some(512), 2),
        (-50., 360., Some(384), 2),
        (-50., 4096., None, 2),
    ] {
        window.update(&mut app, |view, _, cx| {
            view.bounds = Bounds::new(point(px(offset), px(offset)), size(px(edge), px(edge)));
            cx.notify();
        })?;
        app.run_until_parked();
        app.update_window(window.into(), |_, window, cx| -> TestResult {
            window.draw(cx).clear(cx);
            let sprite = window
                .rendered_scene()
                .polychrome_sprites
                .first()
                .ok_or("missing terrain")?;
            let source = cx.global::<Cache>().sources[path]
                .original
                .get()
                .ok_or("missing map source")??;
            assert_eq!(
                sprite.tile.bounds.size.width.0,
                expected.unwrap_or_else(|| source.size(0).width.0)
            );
            assert_eq!(CacheStats::read(cx).requests, requests);
            Ok(())
        })??;
    }
    Ok(())
}
