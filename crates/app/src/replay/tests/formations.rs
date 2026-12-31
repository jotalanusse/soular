use gpui::Axis;

use super::*;
use crate::replay::model::proximity::Radius;
use crate::test_support::selector;

const AT_32_MINUTES: GameTick = GameTick(126_302);
const HALF_MINUTE_LATER: GameTick = GameTick(128_222);

#[test]
fn formation_links_match_independent_ticks_across_windows_seeks_and_a_pause() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let loaded = shared_replay(&recording)?;
    let replay = loaded.replay;
    let teams = replay.formations.as_ref().ok_or("missing formations")?;
    let link_between = |team: MatchTeam, slots: [u32; 2]| {
        let formation = &teams[team.index()];
        formation.links.iter().find(|link| {
            let mut pair = [link.first, link.second].map(|index| {
                replay.roster[formation.members[index]]
                    .player
                    .lobby_player_slot
                    .0
            });
            pair.sort_unstable();
            pair == slots
        })
    };
    let pair = link_between(MatchTeam::Amber, [1, 2]).ok_or("missing lane partners")?;
    for (tick, seconds, ticks) in [
        (HALF_MINUTE_LATER, 60., [253_u16, 1846, 2267, 2310, 2354]),
        (HALF_MINUTE_LATER, 45., [171, 964, 1307, 1350, 1394]),
        (AT_32_MINUTES, 30., [207, 1472, 1824, 1846, 1871]),
        (AT_32_MINUTES, 15., [125, 590, 864, 886, 911]),
        (GameTick(124_403), 15., [0, 1, 21, 35, 48]),
        (GameTick(124_402), 15., [0, 0, 20, 34, 47]),
        (replay.time.start, 60., [0; 5]),
    ] {
        let now = replay.clock().game_time_at(tick);
        for (radius, ticks) in Radius::ALL.into_iter().zip(ticks) {
            let elapsed = pair.seconds(radius, now, seconds);
            assert_eq!(
                elapsed.to_bits(),
                (f32::from(ticks) / 64.).to_bits(),
                "tick {}, {seconds} s, {} m, got {elapsed} seconds",
                tick.0,
                radius.meters()
            );
        }
    }
    let separated = link_between(MatchTeam::Sapphire, [8, 12]).ok_or("missing teammates")?;
    let death = GameTick(126_333);
    for (offset, ticks) in [(0, 921_u16), (1, 921), (480, 480), (960, 0)] {
        let now = replay.clock().game_time_at(GameTick(death.0 + offset));
        assert_eq!(
            separated.seconds(Radius::Thirty, now, 15.).to_bits(),
            (f32::from(ticks) / 64.).to_bits()
        );
    }
    let pause = replay.clock().pauses().next().ok_or("missing pause")?;
    let start = replay.clock().game_time_at(pause.start);
    let end = replay
        .clock()
        .game_time_at(GameTick(pause.resume.ok_or("missing resume")?.0 - 1));
    let mut positive = false;
    for link in teams.iter().flat_map(|team| &team.links) {
        let before = link.seconds(Radius::Fifteen, start, 30.);
        positive |= before > 0.;
        assert_eq!(
            before.to_bits(),
            link.seconds(Radius::Fifteen, end, 30.).to_bits()
        );
    }
    assert!(positive);
    Ok(())
}

#[test]
fn formations_follow_the_playback_cursor_and_native_controls() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(1440.), px(1350.)))? else {
        return Ok(());
    };
    click(&mut page.visual, "replay-tab-Comparison")?;
    page.cx.refresh()?;
    page.dashboard.update(&mut page.cx, |dashboard, cx| {
        dashboard.pin_tick(AT_32_MINUTES, cx);
    });
    page.cx.refresh()?;
    check_comparison_layout(&mut page.visual, Axis::Horizontal)?;
    check_hexagons(&mut page)?;
    check_formation_captions(&mut page.visual)?;
    assert_eq!(link_counts(&mut page.visual)?, [5, 6]);
    for (id, keys, counts) in [
        ("formation-window", "down enter", [6, 6]),
        ("formation-radius", "down enter", [7, 6]),
    ] {
        click(&mut page.visual, id)?;
        page.cx.refresh()?;
        page.visual.simulate_keystrokes(keys);
        page.cx.refresh()?;
        assert_eq!(link_counts(&mut page.visual)?, counts, "{id}");
        assert_eq!(page.displayed(), AT_32_MINUTES);
    }
    page.dashboard.update(&mut page.cx, |dashboard, cx| {
        dashboard.pin_tick(HALF_MINUTE_LATER, cx);
    });
    page.cx.refresh()?;
    assert_eq!(link_counts(&mut page.visual)?, [11, 8]);
    let selected = |page: &ReplayPage, slot| {
        page.cx.read(|app| {
            page.dashboard
                .read(app)
                .is_hero_selected(LobbyPlayerSlot(slot))
        })
    };
    check_formation_targets(&mut page)?;
    click(&mut page.visual, "formation-name-1")?;
    page.cx.refresh()?;
    assert!(!selected(&page, 1));
    for picked in [true, false, true] {
        click(&mut page.visual, "formation-icon-1")?;
        page.cx.refresh()?;
        assert_eq!(selected(&page, 1), picked);
        check_formation_targets(&mut page)?;
    }
    click(&mut page.visual, "formations-team-1")?;
    page.cx.refresh()?;
    assert!(!selected(&page, 1));
    assert!(selected(&page, 9));
    for (width, axis) in [
        (960., Axis::Vertical),
        (550., Axis::Vertical),
        (1023., Axis::Vertical),
        (1024., Axis::Horizontal),
        (1280., Axis::Horizontal),
        (1920., Axis::Horizontal),
    ] {
        page.cx
            .simulate_window_resize(page.window, size(px(width), px(1800.)));
        page.cx.refresh()?;
        check_comparison_layout(&mut page.visual, axis)?;
        check_hexagons(&mut page)?;
        check_formation_captions(&mut page.visual)?;
    }
    Ok(())
}

fn check_formation_targets(page: &mut ReplayPage) -> TestResult {
    let player = bounds(&mut page.visual, "formation-player-1")?;
    let icon = bounds(&mut page.visual, "formation-icon-1")?;
    let name = bounds(&mut page.visual, "formation-name-1")?;
    let background = player_presentation::painted_fill(&mut page.visual, "formation-icon-1")?;
    for target in [name, icon] {
        page.visual
            .simulate_mouse_move(target.center(), None, Modifiers::default());
        page.cx.refresh()?;
        assert_eq!(
            player_presentation::painted_fill(&mut page.visual, "formation-icon-1")?,
            background
        );
        page.visual.update(|window, _| {
            let frame = window
                .pixel_snap_bounds(player)
                .scale(window.scale_factor());
            assert!(
                window
                    .painted_quads()
                    .iter()
                    .all(|quad| quad.bounds != frame || quad.background.is_transparent())
            );
        });
    }
    Ok(())
}

fn check_comparison_layout(visual: &mut VisualTestContext, axis: Axis) -> TestResult {
    let lanes = bounds(visual, "lane-comparison-card")?;
    let formations = bounds(visual, "formations-card")?;
    let tabs = bounds(visual, "replay-tabs")?;
    let gap = crate::test_support::pixels(visual, crate::theme::space::SECTION_GAP);
    assert_eq!(lanes.left(), tabs.left());
    assert_eq!(formations.right(), tabs.right());
    if axis == Axis::Horizontal {
        assert_eq!(lanes.top(), formations.top());
        assert_eq!(lanes.right() + gap, formations.left());
        assert!((lanes.size.width - formations.size.width).abs() <= crate::theme::border::HAIRLINE);
    } else {
        assert_eq!(lanes.bottom() + gap, formations.top());
        assert_eq!(lanes.left(), formations.left());
        assert_eq!(lanes.right(), formations.right());
    }
    for (card, control) in [
        (lanes, "lane-comparison-metric"),
        (lanes, "lane-comparison-metric-period"),
        (formations, "formation-window"),
        (formations, "formation-radius"),
    ] {
        let picker = bounds(visual, control)?;
        assert!(
            card.contains(&picker.origin) && card.contains(&picker.bottom_right()),
            "{control}"
        );
    }
    Ok(())
}

fn check_formation_captions(visual: &mut VisualTestContext) -> TestResult {
    for id in ["formation-window", "formation-radius"] {
        let caption = bounds(visual, selector(format!("{id}-caption")))?;
        let picker = bounds(visual, id)?;
        assert!(caption.size.width > px(0.) && caption.right() < picker.left());
        assert!(caption.center().y >= picker.top() && caption.center().y <= picker.bottom());
    }
    Ok(())
}

fn link_counts(visual: &mut VisualTestContext) -> TestResult<[usize; 2]> {
    let mut counts = [0; 2];
    for team in MatchTeam::ALL {
        let plot = bounds(visual, selector(format!("formation-plot-{}", team.index())))?;
        let accent = crate::theme::color::team(team).accent;
        counts[team.index()] = visual.update(|window, _| {
            let plot = plot.scale(window.scale_factor());
            scene_paints(window.rendered_scene())
                .iter()
                .filter(|paint| {
                    paint.color.as_solid() == Some(accent) && plot.contains(&paint.bounds.center())
                })
                .count()
        });
    }
    Ok(counts)
}

fn check_hexagons(page: &mut ReplayPage) -> TestResult {
    let teams = page
        .prepared
        .formations
        .as_ref()
        .ok_or("missing formations")?;
    let visual = &mut page.visual;
    let card = bounds(visual, "formations-card")?;
    let mut plots = Vec::new();
    for (index, team) in teams.iter().enumerate() {
        let plot = bounds(visual, selector(format!("formation-plot-{index}")))?;
        plots.push(plot);
        assert!(card.contains(&plot.origin) && card.contains(&plot.bottom_right()));
        let mut centers = Vec::new();
        for (vertex, &member) in team.members.iter().enumerate() {
            let slot = page.prepared.roster[member].player.lobby_player_slot.0;
            let icon = bounds(visual, selector(format!("formation-icon-{slot}")))?;
            let name = bounds(visual, selector(format!("formation-name-{slot}")))?;
            let player = bounds(visual, selector(format!("formation-player-{slot}")))?;
            let outside = match vertex {
                0 => name.bottom() < icon.top(),
                1 | 2 => name.left() > icon.right(),
                3 => name.top() > icon.bottom(),
                _ => name.right() < icon.left(),
            };
            assert!(outside, "name {name:?} inside formation at {icon:?}");
            assert_eq!(
                player.intersect(&name),
                name,
                "vertex {vertex} in {player:?}"
            );
            assert!(plot.contains(&icon.center()) && plot.contains(&name.center()));
            centers.push(icon.center());
        }
        assert_eq!(centers.len(), 6);
        let center = (centers[0] + centers[3]) / 2.;
        let radius = centers[3].y - center.y;
        assert!(radius > crate::theme::size::PORTRAIT);
        for (start, end) in centers.iter().zip(centers.iter().cycle().skip(1)) {
            for offset in [*end - *start, *start - center] {
                let length = f32::from(offset.x).hypot(f32::from(offset.y));
                assert!(
                    (px(length) - radius).abs() <= px(1.5),
                    "side {length}, radius {radius:?}"
                );
            }
        }
    }
    assert!(plots[0].right() <= plots[1].left() || plots[0].bottom() <= plots[1].top());
    Ok(())
}
