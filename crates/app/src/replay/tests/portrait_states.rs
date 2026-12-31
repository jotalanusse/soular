use gpui::{VisualTestContext, px, size};
use soular_analysis::GameTick;
use soular_corpus::Corpus;
use soular_test_support::TestResult;

use super::{open_test_window, shared_replay, show_replay};
use crate::artwork::map_image;
use crate::replay::dashboard::DashboardPage;
use crate::test_support::selector;

#[test]
fn hero_cards_show_the_normal_gloat_and_critical_images_and_the_health_fill() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    cx.simulate_window_resize(window, size(px(1480.), px(2000.)));
    show_replay(&mut cx, &view, shared_replay(&demo)?)?;
    let dashboard = cx
        .read(|app| view.read(app).dashboard.clone())
        .ok_or("missing dashboard")?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let card = map_image("heroes/hero_necro/card").ok_or("missing card")?;
    let gloat = map_image("heroes/hero_necro/gloat-card").ok_or("missing gloat card")?;
    let critical = map_image("heroes/hero_necro/critical-card").ok_or("missing critical card")?;
    let icon = map_image("heroes/hero_necro/small-portrait").ok_or("missing small portrait")?;
    let normal_card = selector(format!("hero-card-image-{card}"));
    let gloat_card = selector(format!("hero-card-image-{gloat}"));
    let critical_card = selector(format!("hero-card-image-{critical}"));
    let comparison = selector(format!("lane-comparison-portrait-image-{icon}"));
    let formation_icon = selector(format!("formation-portrait-image-{icon}"));
    let excluded = [
        selector(format!("score-portrait-image-{critical}")),
        selector(format!("score-portrait-image-{gloat}")),
        selector(format!("transcript-portrait-image-{critical}")),
        selector(format!("transcript-portrait-image-{gloat}")),
    ];
    for (tick, image, low_health) in [
        (172_462, normal_card, false),
        (172_463, gloat_card, false),
        (184_875, gloat_card, false),
        (186_008, gloat_card, false),
        (186_009, critical_card, true),
        (186_014, critical_card, true),
        (186_015, gloat_card, false),
        (186_014, critical_card, true),
        (172_462, normal_card, false),
    ] {
        dashboard.update(&mut cx, |view, cx| view.pin_tick(GameTick(tick), cx));
        cx.refresh()?;
        let fill = super::player_presentation::painted_fill(&mut visual, "lineup-health-fill-5")?;
        assert_eq!(
            fill == crate::theme::color::critical(),
            low_health,
            "health bar at {tick}"
        );
        check_overview_artwork(&mut visual, tick, image, &excluded)?;
    }
    for tick in [186_009, 186_015] {
        dashboard.update(&mut cx, |view, cx| {
            view.select_page(DashboardPage::Comparison, cx);
            view.pin_tick(GameTick(tick), cx);
        });
        cx.refresh()?;
        let icon = visual
            .debug_bounds("lane-comparison-portrait-5")
            .ok_or("missing comparison icon")?;
        assert_eq!(visual.debug_bounds(comparison), Some(icon));
        let formation = visual
            .debug_bounds("formation-icon-5")
            .ok_or("missing formation badge")?;
        let image = visual
            .debug_bounds(formation_icon)
            .ok_or("missing formation icon")?;
        assert_eq!(image.center(), formation.center());
        assert_eq!(image.size, icon.size);
    }
    Ok(())
}

fn check_overview_artwork(
    visual: &mut VisualTestContext,
    tick: u32,
    image: &'static str,
    excluded: &[&'static str],
) -> TestResult {
    let portrait = visual
        .debug_bounds("lineup-portrait-5")
        .ok_or("missing Graves's portrait")?;
    assert_eq!(
        visual.debug_bounds(image),
        Some(portrait),
        "tick {tick}, {image}"
    );
    assert!(visual.debug_bounds("score-portrait-5").is_some());
    for &full_card in excluded {
        assert!(
            visual.debug_bounds(full_card).is_none(),
            "replay row used {full_card} at {tick}"
        );
    }
    Ok(())
}
