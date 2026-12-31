use super::*;

pub(super) fn check_equipment_spacing(visual: &mut VisualTestContext) -> TestResult {
    let player = bounds(visual, "lineup-player-9")?;
    let divider = bounds(visual, "lineup-equipment-divider-9")?;
    let mut columns = Vec::new();
    for ability in 1..=4 {
        columns.push(bounds(
            visual,
            crate::test_support::selector(format!("lineup-ability-9-{ability}")),
        )?);
    }
    let header = bounds(visual, "lineup-header-9")?;
    let inset = px(4.) + crate::theme::border::HAIRLINE;
    assert_eq!(header.top() - player.top(), inset);
    assert_eq!(header.left() - player.left(), inset);
    assert_eq!(player.right() - header.right(), inset);
    assert_eq!(
        player.bottom() - bounds(visual, "lineup-item-9-11")?.bottom(),
        inset
    );
    for adjacent in columns.windows(2) {
        assert_eq!(adjacent[1].left() - adjacent[0].right(), px(4.));
    }
    assert_eq!(divider.left(), columns[0].left());
    assert_eq!(divider.right(), columns[3].right());
    assert_eq!(divider.size.height, crate::theme::border::HAIRLINE);
    assert_eq!(columns[0].top() - header.bottom(), px(4.));
    assert_eq!(divider.top() - columns[0].bottom(), px(4.));
    let mut expected_top = divider.bottom() + px(4.);
    for row in 0..3 {
        for (column, ability) in columns.iter().enumerate() {
            let slot = row * 4 + column;
            let item = bounds(
                visual,
                crate::test_support::selector(format!("lineup-item-9-{slot}")),
            )?;
            assert_eq!(item.size, ability.size);
            assert_eq!(item.left(), ability.left(), "inventory slot {slot}");
            assert_eq!(item.top(), expected_top, "inventory slot {slot}");
            assert!(item.right() < player.right() && item.bottom() < player.bottom());
        }
        expected_top += columns[0].size.height + px(4.);
    }
    Ok(())
}

#[test]
fn lineup_keeps_lane_order_when_teams_stack() -> TestResult {
    let Some(mut page) = ReplayPage::open(LINEUP_PAGE_SIZE)? else {
        return Ok(());
    };
    check_lineup_layout(&mut page.cx, &mut page.visual, page.window)
}

#[test]
fn the_lineup_keeps_lane_pairs_and_stacks_only_below_thirty_pixel_tiles() -> TestResult {
    let headless = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui_wgpu::CosmicTextSystem::new("IBM Plex Sans")),
        Arc::new(crate::artwork::AppAssets),
    );
    let cx = crate::test_support::headless_test_context(&headless);
    let Some(mut page) = ReplayPage::open_in(cx, size(px(2372.), px(1080.)))? else {
        return Ok(());
    };
    page.dashboard
        .update(&mut page.cx, |view, cx| view.pin_tick(GameTick(25_509), cx));
    page.cx.refresh()?;
    for (panel_width, tile_size, together) in [
        (2116., 36., true),
        (1649., 44., false),
        (1827., 30., true),
        (1826., 44., false),
    ] {
        let panel = bounds(&mut page.visual, "hero-lineup")?;
        let viewport = page.visual.update(|window, _| window.viewport_size());
        let width = px(panel_width) + viewport.width - panel.size.width;
        page.cx
            .simulate_window_resize(page.window, size(width, viewport.height));
        page.cx.refresh()?;
        headless.run_until_parked();
        page.cx.refresh()?;
        let visual = &mut page.visual;
        assert_eq!(bounds(visual, "hero-lineup")?.size.width, px(panel_width));
        let amber = bounds(visual, "lineup-team-0")?;
        let sapphire = bounds(visual, "lineup-team-1")?;
        assert_eq!(
            amber.top() == sapphire.top(),
            together,
            "panel {panel_width}"
        );
        for slot in 1..=12 {
            let get = |prefix: &str, suffix: &str| {
                crate::test_support::selector(format!("lineup-{prefix}-{slot}{suffix}"))
            };
            let last_item = bounds(visual, get("item", "-11"))?;
            let card = bounds(visual, get("player", ""))?;
            assert_eq!(last_item.size, size(px(tile_size), px(tile_size)));
            let first_item = bounds(visual, get("item", "-0"))?;
            let left = first_item.left() - card.left();
            let right = card.right() - last_item.right();
            assert!(
                left >= px(5.) && right >= px(5.) && (left - right).abs() <= px(1.),
                "slot {slot} at {panel_width}"
            );
        }
        check_equipment_spacing(visual)?;
        player_presentation::check_lineup_portrait_fit(visual)?;
    }
    Ok(())
}

fn check_lineup_name_width(visual: &mut VisualTestContext) -> TestResult {
    let mut bounds = |id| visual.debug_bounds(id).ok_or(id);
    let header = bounds("lineup-header-1")?;
    let portrait = bounds("lineup-portrait-1")?;
    let name = bounds("lineup-name-1")?;
    assert_eq!(name.left() - portrait.right(), px(4.));
    assert_eq!(header.right() - name.right(), px(4.));
    Ok(())
}

fn check_lineup_layout(
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
) -> TestResult {
    cx.simulate_window_resize(window, size(px(1920.), px(1400.)));
    cx.refresh()?;
    let wide = visual
        .debug_bounds("lineup-team-1")
        .ok_or("missing Sapphire control")?;
    let amber = visual
        .debug_bounds("lineup-team-0")
        .ok_or("missing Amber control")?;
    assert_eq!(wide.top(), amber.top());
    check_equipment_spacing(visual)?;
    check_lineup_name_width(visual)?;
    player_presentation::check_lineup_portrait_fit(visual)?;
    let lineup = visual.debug_bounds("hero-lineup").ok_or("missing lineup")?;

    for (first, second) in [
        ("lineup-player-5", "lineup-player-1"),
        ("lineup-player-2", "lineup-player-3"),
        ("lineup-player-9", "lineup-player-11"),
        ("lineup-player-12", "lineup-player-7"),
    ] {
        let first = visual.debug_bounds(first).ok_or(first)?;
        let second = visual.debug_bounds(second).ok_or(second)?;
        assert!(second.left() >= first.right() + px(8.));
    }
    let first = visual
        .debug_bounds("lineup-player-7")
        .ok_or("missing first lane row")?;
    let second = visual
        .debug_bounds("lineup-player-8")
        .ok_or("missing second lane row")?;
    assert!(first.top() >= lineup.top() && second.bottom() <= lineup.bottom());
    assert_eq!(first.top(), second.top());
    assert!((second.left() - first.right() - px(8.)).abs() <= px(1.));
    cx.simulate_window_resize(window, size(px(960.0), px(1400.0)));
    cx.refresh()?;
    check_equipment_spacing(visual)?;
    check_lineup_name_width(visual)?;
    player_presentation::check_lineup_portrait_fit(visual)?;
    let stacked = visual
        .debug_bounds("lineup-team-1")
        .ok_or("missing stacked Sapphire control")?;
    let amber = visual
        .debug_bounds("lineup-team-0")
        .ok_or("missing stacked Amber control")?;
    assert!(stacked.top() > amber.bottom());
    let york = visual
        .debug_bounds("lineup-player-5")
        .ok_or("missing York card")?;
    let broadway = visual
        .debug_bounds("lineup-player-1")
        .ok_or("missing Broadway card")?;
    let greenwich = visual
        .debug_bounds("lineup-player-3")
        .ok_or("missing Greenwich card")?;
    assert!(york.right() <= broadway.left());
    assert_eq!(york.top(), broadway.top());
    assert!(broadway.right() <= greenwich.left());
    assert_eq!(greenwich.top(), york.top());
    Ok(())
}
