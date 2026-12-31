use std::sync::Arc;

use gpui::{
    AppContext as _, Context, HeadlessAppContext, IntoElement, NoopTextSystem, Render, Styled as _,
    Window, canvas, point, px, size,
};
use soular_analysis::GameTick;
use soular_test_support::TestResult;

use super::super::{MapStyle, MatchMap, players::HeroBubble, sprite::MarkerFrame};
use crate::replay::{drawn_paths::scene_paints, model::PreparedReplay, selection::Emphasis};

struct BubbleView {
    images: std::rc::Rc<std::cell::RefCell<super::super::MarkerImages>>,
    bubble: HeroBubble,
    frame: MarkerFrame,
    style: MapStyle,
}

impl Render for BubbleView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (bubble, frame, style) = (self.bubble, self.frame, self.style);
        let images = self.images.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, app| {
                bubble.paint(frame, style, &mut images.borrow_mut(), window, app);
            },
        )
        .size_full()
    }
}

pub(super) fn check_bubble(prepared: &PreparedReplay, map: &MatchMap) -> TestResult {
    let tick = GameTick(50_700);
    let snapshot = map.snapshot(tick).ok_or("missing map snapshot")?;
    let hero = snapshot
        .players
        .iter()
        .find(|hero| map.portraits.contains_key(&hero.hero))
        .ok_or("missing mapped hero portrait")?;
    let mut app = HeadlessAppContext::with_asset_source(
        Arc::new(NoopTextSystem),
        Arc::new(crate::artwork::AppAssets),
    );
    app.update(gpui_kit::init);
    let window = app.open_window(size(px(120.), px(120.)), |window, app| {
        window.set_scale_factor(1.);
        app.new(|cx| {
            let style = MapStyle::new(cx);
            BubbleView {
                images: std::rc::Rc::default(),
                bubble: map.hero_bubble(*hero, tick, prepared, style, Emphasis::Full),
                frame: MarkerFrame {
                    center: point(px(55.231), px(52.681)),
                    radius: px(16.),
                },
                style,
            }
        })
    })?;
    app.update_window(window.into(), |_, window, app| window.draw(app).clear(app))?;
    app.run_until_parked();
    check_subpixel_steps(&mut app, window)?;
    for display_scale in [1., 1.25, 2.] {
        for bubble_scale in [1., 0.964, 0.871, 0.75] {
            let radius = px(16. * bubble_scale);
            let center = point(px(55.231 + bubble_scale), px(52.681 - bubble_scale));
            window.update(&mut app, |view, window, cx| {
                view.frame = MarkerFrame { center, radius };
                window.set_scale_factor(display_scale);
                cx.notify();
            })?;
            app.run_until_parked();
            app.update_window(window.into(), |_, window, app| {
                window.draw(app).clear(app);
                check_bubble_geometry(
                    window.rendered_scene(),
                    center.scale(display_scale),
                    bubble_scale * display_scale,
                )
            })??;
        }
    }
    let tiles = window.update(&mut app, |view, window, cx| {
        let tiles = view.images.borrow().resident_images();
        assert_eq!(
            tiles.len(),
            3,
            "only a display scale change needs another tile"
        );
        assert!(tiles.iter().all(|tile| window.has_image_atlas_entry(tile)));
        view.bubble.portrait = None;
        view.images.borrow_mut().release(cx);
        cx.notify();
        tiles
    })?;
    app.run_until_parked();
    window.update(&mut app, |view, window, _| {
        assert_eq!(view.images.borrow().resident_images().len(), 0);
        assert!(tiles.iter().all(|tile| !window.has_image_atlas_entry(tile)));
    })?;
    Ok(())
}

fn check_bubble_geometry(
    scene: &gpui::Scene,
    center: gpui::Point<gpui::ScaledPixels>,
    scale: f32,
) -> TestResult {
    let expected = size(
        gpui::ScaledPixels(20. * scale),
        gpui::ScaledPixels(20. * scale),
    );
    let sprite = scene
        .polychrome_sprites
        .first()
        .ok_or("missing painted hero texture")?;
    let content = gpui::Bounds::new(
        center - point(expected.width / 2., expected.height / 2.),
        expected,
    );
    assert!(
        sprite.bounds.left().0 <= content.left().0
            && content.left().0 - sprite.bounds.left().0 < 1.001
    );
    assert!(
        sprite.bounds.right().0 >= content.right().0
            && sprite.bounds.right().0 - content.right().0 < 1.001
    );
    assert!(
        sprite.bounds.top().0 <= content.top().0 && content.top().0 - sprite.bounds.top().0 < 1.001
    );
    assert!(
        sprite.bounds.bottom().0 >= content.bottom().0
            && sprite.bounds.bottom().0 - content.bottom().0 < 1.001
    );
    for diameter in [24., 27., 32.] {
        assert!(
            scene_paints(scene).iter().any(|path| {
                (path.bounds.center().x.0 - center.x.0).abs() < 0.3 * scale
                    && (path.bounds.center().y.0 - center.y.0).abs() < 0.3 * scale
                    && (path.bounds.size.width.0 - diameter * scale).abs() < 0.4 * scale
                    && (path.bounds.size.height.0 - diameter * scale).abs() < 0.4 * scale
            }),
            "missing {diameter}px concentric layer at {scale}"
        );
    }
    Ok(())
}

fn check_subpixel_steps(
    app: &mut HeadlessAppContext,
    window: gpui::WindowHandle<BubbleView>,
) -> TestResult {
    let mut center_texel = None;
    let mut worst = 0_f64;
    let mut positions = Vec::new();
    for step in 0_u16..=32 {
        let center = 60. + f32::from(step) / 32.;
        window.update(app, |view, _, cx| {
            view.frame.center = point(px(center), px(60.));
            cx.notify();
        })?;
        let rendered =
            app.update_window(window.into(), |_, window, app| -> TestResult<f64> {
                window.draw(app).clear(app);
                let sprite = window
                    .rendered_scene()
                    .polychrome_sprites
                    .first()
                    .ok_or("missing marker")?;
                let crop = sprite.tile.bounds;
                let origin = f64::from(crop.origin.x.0);
                let width = f64::from(crop.size.width.0);
                let middle = *center_texel.get_or_insert(origin + width / 2.);
                Ok(f64::from(sprite.bounds.origin.x.0)
                    + (middle - origin) / width * f64::from(sprite.bounds.size.width.0))
            })??;
        worst = worst.max((rendered - f64::from(center)).abs());
        positions.push(rendered);
    }
    assert!(positions.is_sorted(), "subpixel motion went backwards");
    positions.dedup();
    assert!(
        worst <= 1. / 16.,
        "portrait has {} positions, worst error {worst} device pixels",
        positions.len()
    );
    Ok(())
}
