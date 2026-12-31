use gpui_kit::component::ActiveTheme as _;

use super::*;

fn check_portrait_paint(visual: &mut VisualTestContext) -> TestResult {
    let art = crate::artwork::hero_card(soular_ids::HeroId(6)).ok_or("missing Abrams portrait")?;
    let bytes = gpui::AssetSource::load(&crate::artwork::AppAssets, art.path)?
        .ok_or("missing portrait bytes")?;
    let image = image::load_from_memory(&bytes)?;
    let portrait = bounds(visual, "lineup-portrait-9")?;
    let source_size = size(image.width().into(), image.height().into());
    let expected = gpui::ObjectFit::Contain.get_bounds(portrait, source_size);
    let header = bounds(visual, "lineup-header-9")?;
    assert_eq!(portrait.left(), header.left());
    visual.update(|window, cx| {
        let header = window
            .pixel_snap_bounds(header)
            .scale(window.scale_factor());
        let radius = cx.theme().radius.scale(window.scale_factor());
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.bounds == header
                    && quad.background.as_solid() == Some(cx.theme().group_box)
                    && quad.corner_radii == gpui::Corners::all(radius)),
            "missing rounded lineup header"
        );
        let left_corners = gpui::Corners {
            top_left: radius,
            bottom_left: radius,
            ..Default::default()
        };
        let painted = gpui::Bounds::from_corners(
            window.pixel_snap_point(expected.origin),
            window.pixel_snap_point(expected.bottom_right()),
        )
        .scale(window.scale_factor());
        assert!(
            window
                .rendered_scene()
                .polychrome_sprites
                .iter()
                .any(|sprite| sprite.bounds == painted
                    && sprite.tile.bounds.size
                        == expected.size.to_device_pixels(window.scale_factor())
                    && sprite.corner_radii == left_corners
                    && sprite.opacity.to_bits() == 1_f32.to_bits()
                    && !sprite.grayscale.as_bool()),
            "missing full-color uncropped portrait, expected {painted:?}"
        );
    });
    Ok(())
}

fn check_tile_paint(
    visual: &mut VisualTestContext,
    tile: gpui::Bounds<Pixels>,
    art: gpui::Bounds<Pixels>,
) -> TestResult {
    visual.update(|window, cx| {
        let scale = window.scale_factor();
        let snap = |bounds| window.pixel_snap_bounds(bounds).scale(scale);
        assert!(cx.theme().radius > px(0.));
        let radii = gpui::Corners::all(cx.theme().radius.scale(scale));
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.bounds == snap(tile)
                    && quad.background.as_solid() == Some(cx.theme().group_box)
                    && quad.corner_radii == radii),
            "missing rounded tile background at {tile:?}"
        );
        let sprite = window
            .rendered_scene()
            .polychrome_sprites
            .iter()
            .find(|sprite| sprite.bounds == snap(art))
            .ok_or_else(|| format!("missing artwork sprite at {art:?}"))?;
        assert_eq!(sprite.corner_radii, radii, "all four artwork corners");
        assert_eq!(
            sprite.tile.bounds.size,
            art.size.to_device_pixels(scale),
            "artwork prepared at display resolution"
        );
        Ok(())
    })
}

fn check_shop_names(build: GameVersion, expected: &[(&str, &str)]) -> TestResult {
    let images = crate::artwork::shop_item_images(build);
    for &(definition, name) in expected {
        let item = images
            .iter()
            .find(|image| image.definition == definition)
            .ok_or(definition)?;
        assert_eq!(item.name_english.as_deref(), Some(name), "{definition}");
    }
    Ok(())
}

#[test]
fn seasonal_shop_tooltips_distinguish_the_hatched_item() -> TestResult {
    check_shop_names(
        GameVersion(6965),
        &[
            ("upgrade_six_geese_a_laying", "Six Geese A-Laying"),
            (
                "upgrade_six_geese_a_laying_hatched",
                "Six Geese A-Laying (Hatched)",
            ),
        ],
    )
}

#[test]
fn lineup_sorts_by_shop_tier_and_seeks_across_purchases_and_sales() -> TestResult {
    let headless = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui_wgpu::CosmicTextSystem::new("IBM Plex Sans")),
        Arc::new(crate::artwork::AppAssets),
    );
    let cx = crate::test_support::headless_test_context(&headless);
    let Some(mut page) = ReplayPage::open_in(cx, LINEUP_PAGE_SIZE)? else {
        return Ok(());
    };
    check_shop_names(
        page.prepared.game_version,
        &[
            ("upgrade_medic_bullets", "Restorative Shot"),
            ("upgrade_endurance", "Extra Regen"),
            ("upgrade_close_range", "Close Quarters"),
            ("upgrade_weapon_backstabber", "Stalker"),
        ],
    )?;
    let image_bounds = |visual: &mut VisualTestContext, name: &str| {
        visual.debug_bounds(crate::test_support::selector(format!(
            "lineup-item-image-9-{}",
            soular_ids::StringToken::from_name(name)
        )))
    };
    for (tick, expected) in [
        (
            25_509,
            &[
                "upgrade_medic_bullets",
                "upgrade_endurance",
                "upgrade_close_range",
                "upgrade_weapon_backstabber",
            ][..],
        ),
        (
            25_508,
            &[
                "upgrade_medic_bullets",
                "upgrade_endurance",
                "upgrade_weapon_backstabber",
            ][..],
        ),
        (7_047, &["upgrade_medic_bullets"][..]),
        (7_046, &[][..]),
    ] {
        page.dashboard.update(&mut page.cx, |dashboard, cx| {
            dashboard.pin_tick(GameTick(tick), cx);
        });
        page.cx.refresh()?;
        headless.run_until_parked();
        page.cx.refresh()?;
        if tick == 25_509 {
            check_portrait_paint(&mut page.visual)?;
            resizing::check_equipment_spacing(&mut page.visual)?;
            let tile = bounds(&mut page.visual, "lineup-ability-9-3")?;
            let art = bounds(&mut page.visual, "lineup-ability-art-9-3")?;
            assert_eq!(art, tile.dilate(-crate::theme::size::ABILITY_ART_INSET));
            check_tile_paint(&mut page.visual, tile, art)?;
        }
        for (index, name) in expected.iter().enumerate() {
            let slot = page
                .visual
                .debug_bounds(crate::test_support::selector(format!(
                    "lineup-item-9-{index}"
                )))
                .ok_or("missing slot")?;
            let icon = image_bounds(&mut page.visual, name)
                .ok_or_else(|| format!("missing {name} at {tick}"))?;
            assert_eq!(icon, slot, "{name} must fill slot {index} at tick {tick}");
            check_tile_paint(&mut page.visual, slot, icon)?;
        }
        check_hover_tooltips(
            &mut page.cx,
            &mut page.visual,
            &[
                ("lineup-item-9-0", !expected.is_empty()),
                ("lineup-item-9-2", expected.len() > 2),
                ("lineup-item-9-11", false),
            ],
        )?;
        assert_eq!(
            image_bounds(&mut page.visual, "upgrade_close_range").is_some(),
            tick == 25_509
        );
        assert_eq!(
            image_bounds(&mut page.visual, "upgrade_medic_bullets").is_some(),
            tick >= 7_047
        );
    }
    for (tick, present) in [(220_755, false), (220_754, true)] {
        page.dashboard.update(&mut page.cx, |dashboard, cx| {
            dashboard.pin_tick(GameTick(tick), cx);
        });
        page.cx.refresh()?;
        let sold = page.visual.debug_bounds("lineup-item-image-9-3791587546");
        assert_eq!(sold.is_some(), present, "sale at tick {tick}");
    }
    Ok(())
}
