use gpui::{Pixels, Size, VisualTestContext, px, size};
use soular_test_support::TestResult;

use super::{
    FREQUENT_PLAYER, bounds, follow, install_temporary, labels, open_workspace, pixels,
    save_players, selector, settle_resize, test_context, theme,
};

#[test]
fn wide_player_rows_copy_both_identifiers_without_opening_the_profile() -> TestResult {
    check_identifiers(size(px(1440.), px(980.)))
}

#[test]
fn default_player_rows_hide_identifiers_and_keep_scores_inline() -> TestResult {
    check_identifiers(theme::size::DEFAULT_WINDOW)
}

#[test]
fn narrow_player_rows_hide_identifiers_and_keep_scores_inline() -> TestResult {
    check_identifiers(theme::size::MIN_WINDOW)
}

#[test]
fn most_played_hero_stays_centered_in_the_identity_slot_even_with_wide_transparent_margins()
-> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let [frequent, _] = save_players(&cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Players", &mut visual, &mut cx)?;
    let row = bounds(&mut visual, frequent)?;
    let path = crate::artwork::map_image("heroes/hero_haze/small-portrait")
        .ok_or("missing Haze portrait")?;
    let haze = selector(format!("library-portrait-image-{path}"));
    let image = bounds(&mut visual, haze)?;
    let side = theme::size::PORTRAIT;
    assert_eq!(image.size, size(side, side));
    assert_eq!(image.left(), row.left());
    assert_eq!(image.center().y, row.center().y);
    assert_eq!(
        image.right() + pixels(&mut visual, theme::space::SECTION_GAP),
        bounds(&mut visual, "player-name-0")?.left()
    );
    follow("sidebar-Matches", &mut visual, &mut cx)?;
    follow("saved-match-0", &mut visual, &mut cx)?;
    let hero = crate::artwork::portrait(
        soular_analysis::HeroId(1),
        soular_game_data::HeroArt::SmallPortrait,
    )
    .ok_or("missing Infernus portrait")?;
    let icon = selector(format!("library-portrait-image-{}", hero.path));
    assert_eq!(
        bounds(&mut visual, icon)?,
        bounds(&mut visual, "score-account-icon-0")?
    );
    assert!(visual.debug_bounds(haze).is_none());
    cx.quit();
    Ok(())
}

#[test]
fn player_pages_fit_whole_rows_and_keep_the_first_player_visible_on_resize() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    install_temporary(&mut cx, root.path())?;
    save_players(&cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Players", &mut visual, &mut cx)?;
    let compact = check_full_page(&mut visual)?;
    let row_height = bounds(&mut visual, "library-player-0")?.size.height;
    follow("library-next", &mut visual, &mut cx)?;
    let offset = compact;
    let compact_anchor = labels(&mut visual, "player-name-0")?;
    assert_eq!(compact_anchor.len(), 1);
    let minimum = theme::size::MIN_WINDOW;
    for extra in [1., 2.] {
        let dimensions = size(minimum.width, minimum.height + row_height * extra);
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
        settle_resize(&mut cx)?;
        let capacity = check_full_page(&mut visual)?;
        let anchor = selector(format!("player-name-{}", offset % capacity));
        assert_eq!(labels(&mut visual, anchor)?, compact_anchor);
    }
    cx.simulate_window_resize(window, size(px(1440.), px(980.)));
    cx.refresh()?;
    settle_resize(&mut cx)?;
    let tall = check_full_page(&mut visual)?;
    assert!(tall > offset);
    assert_eq!(
        labels(&mut visual, selector(format!("player-name-{offset}")))?,
        compact_anchor
    );
    follow("library-next", &mut visual, &mut cx)?;
    let tall_anchor = labels(&mut visual, "player-name-0")?;
    assert_eq!(tall_anchor.len(), 1);
    cx.simulate_window_resize(window, theme::size::MIN_WINDOW);
    cx.refresh()?;
    settle_resize(&mut cx)?;
    let anchor = selector(format!("player-name-{}", tall % compact));
    assert_eq!(labels(&mut visual, anchor)?, tall_anchor);
    assert!(bounds(&mut visual, anchor)?.is_contained_within(&bounds(&mut visual, "library")?));
    cx.quit();
    Ok(())
}

fn check_full_page(visual: &mut VisualTestContext) -> TestResult<usize> {
    let viewport = bounds(visual, "library")?;
    let table = bounds(visual, "player-table")?;
    let pager = bounds(visual, "library-pagination")?;
    let first = bounds(visual, "library-player-0")?;
    let gap = pixels(visual, theme::space::SECTION_GAP);
    let search = bounds(visual, "player-search")?;
    assert_eq!(search.bottom() + gap, table.top());
    assert_eq!(table.bottom() + gap, pager.top());
    assert_eq!(
        pager.bottom(),
        viewport.bottom() - pixels(visual, theme::space::PAGE_INSET)
    );
    let content_bottom = table.bottom() - crate::test_support::card_content_inset(visual);
    let capacity = usize::from(content_bottom - first.top()) / usize::from(first.size.height);
    assert!(capacity > 0);
    let last = bounds(visual, selector(format!("library-player-{}", capacity - 1)))?;
    assert!(last.bottom() <= content_bottom);
    assert!(last.bottom() + first.size.height > content_bottom);
    assert!(
        visual
            .debug_bounds(selector(format!("library-player-{capacity}")))
            .is_none()
    );
    Ok(capacity)
}

fn check_identifiers(dimensions: Size<Pixels>) -> TestResult {
    let root = tempfile::tempdir()?;
    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    install_temporary(&mut cx, root.path())?;
    save_players(&cx)?;
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, dimensions);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    follow("sidebar-Players", &mut visual, &mut cx)?;
    assert_eq!(
        visual.debug_bounds("player-sort-steam-id").is_some(),
        dimensions.width > theme::size::DEFAULT_WINDOW.width
    );
    check_player_columns(&mut visual)?;
    if dimensions.width <= theme::size::DEFAULT_WINDOW.width {
        for id in [
            "player-steam-id-0",
            "player-friend-code-0",
            "player-sort-friend-code",
        ] {
            assert!(visual.debug_bounds(id).is_none());
        }
        super::check_sort_layout(
            &mut visual,
            &mut cx,
            "player",
            &[
                ("wins", "Wins"),
                ("losses", "Losses"),
                ("win-rate", "Win rate"),
                ("kills", "Kills"),
                ("deaths", "Deaths"),
                ("assists", "Assists"),
                ("healing", "Healing"),
                ("damage", "Damage"),
                ("net-worth", "Net worth"),
                ("matches", "Games"),
            ],
        )?;
        cx.quit();
        return Ok(());
    }
    let row = bounds(&mut visual, "library-player-0")?;
    for (selector, expected, notifications) in [
        ("player-steam-id-0", FREQUENT_PLAYER.to_string(), 1),
        ("player-steam-id-0", FREQUENT_PLAYER.to_string(), 2),
        (
            "player-friend-code-0",
            FREQUENT_PLAYER.account_id().to_string(),
            3,
        ),
    ] {
        let control = bounds(&mut visual, selector)?;
        assert!(control.is_contained_within(&row));
        follow(selector, &mut visual, &mut cx)?;
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some(expected.as_str()));
        assert_eq!(bounds(&mut visual, "library-player-0")?, row);
        assert!(visual.debug_bounds("player-summary").is_none());
        let copied: Vec<_> = labels(&mut visual, "toast-stack")?
            .into_iter()
            .filter(|text| text.ends_with(" copied"))
            .collect();
        assert_eq!(copied.len(), notifications);
        assert_eq!(copied[0], "Steam ID copied");
        if notifications == 3 {
            assert_eq!(
                copied,
                ["Steam ID copied", "Steam ID copied", "Friend code copied"]
            );
        }
        bounds(&mut visual, "toast-success")?;
    }
    follow("player-name-0", &mut visual, &mut cx)?;
    bounds(&mut visual, "player-summary")?;
    cx.quit();
    Ok(())
}

fn check_player_columns(visual: &mut VisualTestContext) -> TestResult {
    let row = bounds(visual, "library-player-0")?;
    let mut previous = row.left();
    let gap = pixels(visual, theme::space::SECTION_GAP);
    for (column, title) in [
        ("matches", "Games"),
        ("wins", "Wins"),
        ("losses", "Losses"),
        ("win-rate", "Win rate"),
        ("kills", "Kills"),
        ("deaths", "Deaths"),
        ("assists", "Assists"),
        ("healing", "Healing"),
        ("damage", "Damage"),
        ("net-worth", "Net worth"),
    ] {
        let button = selector(format!("player-sort-{column}"));
        let heading = bounds(visual, button)?;
        let text = super::text_bounds(visual, button, title)?;
        assert!(
            text.is_contained_within(&heading),
            "{title}: {text:?} {heading:?}"
        );
        if column == "matches" {
            let arrow = bounds(visual, "player-sort-arrow-matches")?;
            assert!(arrow.is_contained_within(&heading) && text.right() <= arrow.left());
        }
        let id = selector(format!("player-{column}-0"));
        let field = bounds(visual, id)?;
        assert!(field.is_contained_within(&row));
        assert!(previous + gap <= field.left());
        assert_eq!(heading.left(), field.left());
        let number = labels(visual, id)?
            .into_iter()
            .next()
            .ok_or("missing score")?;
        let start = super::text_bounds(visual, id, &number)?.left();
        assert!(
            (start - heading.left()).abs() <= px(1.),
            "{column} {start:?} {heading:?}"
        );
        previous = field.right();
    }
    Ok(())
}
