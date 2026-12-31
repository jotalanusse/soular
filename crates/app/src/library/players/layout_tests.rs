use std::sync::atomic::Ordering;

use gpui::{AppContext as _, Pixels, VisualTestContext, block_on, px, size};
use gpui_kit::base::test_support::texts;
use gpui_kit::component::{ActiveTheme as _, scroll::Scrollbar};
use soular_analysis::{HeroId, MatchId};
use soular_game_data::HeroArt;
use soular_ids::SteamId;
use soular_test_support::{TemporaryDirectory, TestResult};

use super::{Library, Route};
use crate::database::{self, DatabaseError, history};
use crate::storage::{
    self,
    tests::{flush, install_temporary, query_count},
};
use crate::test_support::{bounds, click, open_window, pixels, selector, test_context};
use crate::theme::{border, size, space};

#[test]
fn profile_keeps_the_portrait_divider_and_all_hero_totals_at_each_width() -> TestResult {
    let root = TemporaryDirectory::new("profile-rows")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let player = block_on(cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            let game = history::tests::game();
            let id = history::record(&mut db.connection, profile, &game, &database::new_id(), 1)?
                .ok_or(DatabaseError::InvalidData)?;
            history::scoreboard(&mut db.connection, profile, &id)?
                .into_iter()
                .find_map(|score| score.player_id)
                .ok_or(DatabaseError::InvalidData)
        })
    }))?;
    let (window, library) = open_window(&mut cx, |window, app| {
        app.new(|cx| Library::new(window, cx))
    })?;
    library.update(&mut cx, |view, cx| view.show(Route::Player(player), cx));
    flush(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let inset = pixels(&mut visual, space::ITEM_GAP);
    for width in [
        size::MIN_WINDOW.width - size::WIDE_SIDEBAR_WIDTH,
        size::MIN_WINDOW.width,
        size::DEFAULT_WINDOW.width - size::WIDE_SIDEBAR_WIDTH,
        size::DEFAULT_WINDOW.width,
    ] {
        cx.simulate_window_resize(window, size(width, size::DEFAULT_WINDOW.height));
        cx.refresh()?;
        check_profile_summary(&mut visual)?;
        let row = bounds(&mut visual, "hero-row-0")?;
        let labels = bounds(&mut visual, "profile-hero-labels")?;
        let heading = bounds(&mut visual, "profile-hero-heading-hero")?;
        let hero = bounds(&mut visual, "profile-hero-name-0")?;
        let share = bounds(&mut visual, "profile-hero-heading-share")?;
        assert_eq!(labels.bottom(), row.top());
        assert_eq!(hero.left(), heading.left());
        assert_eq!(hero.right(), heading.right());
        assert_eq!(hero.left() - row.left(), inset);
        assert!(hero.top() - row.top() >= inset + border::HAIRLINE);
        assert!(row.bottom() - hero.bottom() >= inset);
        assert!(share.left() >= hero.right() + inset);
        assert_eq!(
            share.size.width,
            pixels(&mut visual, size::HERO_SHARE_WIDTH)
        );
        assert!(visual.update(|window, _| {
            texts(window).into_iter().any(|label| {
                label.visible()
                    && label.text() == "100.0%"
                    && row.contains(&label.bounds().center())
                    && label.bounds().left() == share.left()
                    && label.bounds().right() <= share.right()
            })
        }));
        check_hero_columns(&mut visual)?;
    }
    cx.quit();
    Ok(())
}

fn check_hero_columns(visual: &mut VisualTestContext) -> TestResult {
    let row = bounds(visual, "hero-row-0")?;
    let mut last = bounds(visual, "profile-hero-heading-win-rate")?;
    for key in [
        "kills",
        "deaths",
        "assists",
        "healing",
        "damage",
        "net-worth",
    ] {
        let heading = bounds(visual, selector(format!("profile-hero-heading-{key}")))?;
        assert!(heading.left() >= last.right() + pixels(visual, space::ITEM_GAP));
        last = heading;
    }
    let right = row.right() - pixels(visual, space::ITEM_GAP);
    assert_eq!(last.right(), right);
    let badge = bounds(visual, "outcome")?;
    let width = pixels(visual, size::OUTCOME_BADGE.width);
    let height = pixels(visual, size::OUTCOME_BADGE.height);
    assert_eq!(badge.size, size(width, height));
    Ok(())
}

fn check_profile_summary(visual: &mut VisualTestContext) -> TestResult {
    let art = crate::artwork::portrait(HeroId(1), HeroArt::Card).ok_or("missing hero card")?;
    let portrait = bounds(visual, "profile-portrait")?;
    let image = bounds(visual, selector(format!("hero-card-image-{}", art.path)))?;
    let identity = bounds(visual, "profile-identity")?;
    let summary = bounds(visual, "player-summary")?;
    assert_eq!(image, portrait);
    assert_eq!(portrait.left(), summary.left() + border::HAIRLINE);
    assert_eq!(portrait.top(), summary.top() + border::HAIRLINE);
    assert_eq!(portrait.bottom(), summary.bottom() - border::HAIRLINE);
    assert!(portrait.size.width > px(0.));
    assert!(
        (portrait.size.width - portrait.size.height * art.aspect_ratio).abs() <= border::HAIRLINE
    );
    assert_eq!(
        identity.left() - portrait.right(),
        border::HAIRLINE + pixels(visual, space::CARD_INSET)
    );
    assert!(portrait.is_contained_within(&summary));
    let totals = bounds(visual, "profile-totals")?;
    assert!(totals.is_contained_within(&summary));
    if summary.size.width < pixels(visual, size::PROFILE_SUMMARY_WIDTH) {
        assert_eq!(identity.left(), totals.left());
        assert!(totals.top() >= identity.bottom() + pixels(visual, space::SECTION_GAP));
    } else {
        assert!(totals.left() >= identity.right() + pixels(visual, space::SECTION_GAP));
    }
    visual.update(|window, cx| {
        let scale = window.scale_factor();
        let radius = (cx.theme().radius_lg - border::HAIRLINE).scale(scale);
        let corners = gpui::Corners {
            top_left: radius,
            bottom_left: radius,
            ..Default::default()
        };
        let area = window.pixel_snap_bounds(portrait).scale(scale);
        let quads = window.painted_quads();
        assert!(
            quads
                .iter()
                .any(|quad| quad.bounds == area && quad.corner_radii == corners),
            "missing rounded left portrait frame at {area:?}"
        );
        let divider = gpui::Bounds::new(
            area.top_right(),
            size(
                window.pixel_snap(border::HAIRLINE).scale(scale),
                area.size.height,
            ),
        );
        assert!(
            quads.iter().any(|quad| {
                quad.bounds.intersect(&quad.content_mask.bounds) == divider
                    && quad.background.as_solid() == Some(cx.theme().border)
            }),
            "missing portrait divider at {divider:?}"
        );
    });
    for identifier in ["profile-steam-id", "profile-friend-code"] {
        let field = bounds(visual, identifier)?;
        assert!(identity.contains(&field.origin));
        assert!(
            field.right() <= identity.right()
                && field.bottom() <= identity.bottom() + border::HAIRLINE
        );
    }
    let total = bounds(visual, "profile-total-Games")?;
    let wins = bounds(visual, "profile-total-Wins")?;
    assert!(wins.left() - total.right() >= pixels(visual, space::WIDE_GAP));
    Ok(())
}

#[test]
fn shared_matches_fill_the_space_below_the_tabs_and_resize_both_pages() -> TestResult {
    let root = TemporaryDirectory::new("shared-height")?;
    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    let player = seed_shared_history(&cx)?;
    let (window, library) = open_window(&mut cx, |window, app| {
        app.new(|cx| Library::new(window, cx))
    })?;
    library.update(&mut cx, |view, cx| view.show(Route::Player(player), cx));
    flush(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for fifth in ["leader-with-4", "leader-against-4"] {
        bounds(&mut visual, fifth)?;
    }
    for sixth in ["leader-with-5", "leader-against-5"] {
        assert!(visual.debug_bounds(sixth).is_none());
    }
    let queries = query_count(&cx)?;
    click(&mut visual, "profile-tab-shared")?;
    cx.refresh()?;
    bounds(&mut visual, "peer-all-1")?;
    bounds(&mut visual, "encounter-1")?;
    let mut capacities = (0, 0);
    let split = size(shared_split_width(&mut visual), size::MIN_WINDOW.height);
    for dimensions in [split, size::DEFAULT_WINDOW] {
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
        let list = bounds(&mut visual, "shared-list")?;
        let encounters = bounds(&mut visual, "shared-encounters")?;
        let inset = pixels(&mut visual, space::PAGE_INSET);
        assert_eq!(list.bottom(), dimensions.height - inset);
        assert_eq!(list.bottom(), encounters.bottom());
        assert!(list.right() < encounters.left());
        for (left, right) in [
            ("shared-title", "encounter-title"),
            ("peer-headings", "encounter-headings"),
            ("peer-row-0", "encounter-0"),
        ] {
            assert_eq!(
                bounds(&mut visual, left)?.top(),
                bounds(&mut visual, right)?.top()
            );
        }
        check_encounter_columns(&mut visual)?;
        assert!(bounds(&mut visual, "peers-pagination")?.is_contained_within(&list));
        assert!(bounds(&mut visual, "encounters-pagination")?.is_contained_within(&encounters));
        let layout = cx.read(|app| library.read(app).profile.shared_layout);
        let visible = (layout.peer_page_size(), layout.encounters());
        bounds(&mut visual, selector(format!("peer-all-{}", visible.0 - 1)))?;
        bounds(
            &mut visual,
            selector(format!("encounter-{}", visible.1 - 1)),
        )?;
        flush(&mut cx)?;
        cx.refresh()?;
        assert_eq!(bounds(&mut visual, "shared-list")?, list);
        assert_eq!(bounds(&mut visual, "shared-encounters")?, encounters);
        assert!(visible.0 > capacities.0 && visible.1 > capacities.1);
        capacities = visible;
    }
    let initial_match = visible_match(&mut visual)?;
    click(&mut visual, "encounters-next")?;
    cx.refresh()?;
    assert_ne!(visible_match(&mut visual)?, initial_match);
    click(&mut visual, "peer-with-0")?;
    cx.refresh()?;
    assert_eq!(visible_match(&mut visual)?, initial_match);
    click(&mut visual, "peers-next")?;
    flush(&mut cx)?;
    cx.refresh()?;
    bounds(&mut visual, "peers-prev")?;
    bounds(&mut visual, "encounters-page-count")?;
    assert!(visual.debug_bounds("encounter-1").is_none());
    click(&mut visual, "peer-all-7")?;
    cx.refresh()?;
    let selected = bounds(&mut visual, "encounter-0")?;
    assert!(selected.is_contained_within(&bounds(&mut visual, "shared-encounters")?));
    let encounter = visible_match(&mut visual)?;
    for dimensions in [size::MIN_WINDOW, size::DEFAULT_WINDOW, size::MIN_WINDOW] {
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
    }
    flush(&mut cx)?;
    cx.refresh()?;
    assert_eq!(visible_match(&mut visual)?, encounter);
    cx.simulate_window_resize(window, size(split.width - border::HAIRLINE, split.height));
    cx.refresh()?;
    let list = bounds(&mut visual, "shared-list")?;
    let encounters = bounds(&mut visual, "shared-encounters")?;
    assert!(list.bottom() < encounters.top());
    assert_eq!(list.size.width, encounters.size.width);
    check_encounter_columns(&mut visual)?;
    assert_eq!(queries.load(Ordering::Relaxed), 0);
    cx.quit();
    Ok(())
}

fn seed_shared_history(cx: &gpui::TestAppContext) -> database::Result<String> {
    block_on(cx.read(|app| {
        storage::request(app, "test", |db, profile| {
            let mut game = history::tests::game();
            let mut player = None;
            for index in 1..=30 {
                game.match_id = Some(MatchId(index));
                game.players[2].steam_id = Some(SteamId(76_561_197_960_265_800 + index));
                game.players[3].steam_id = Some(SteamId(76_561_197_960_265_900 + index));
                game.players[3].team = game.players[0].team;
                let id =
                    history::record(&mut db.connection, profile, &game, &database::new_id(), 1)?
                        .ok_or(DatabaseError::InvalidData)?;
                if player.is_none() {
                    player = history::scoreboard(&mut db.connection, profile, &id)?
                        .into_iter()
                        .find_map(|score| score.player_id);
                }
            }
            player.ok_or(DatabaseError::InvalidData)
        })
    }))
}

fn shared_split_width(visual: &mut VisualTestContext) -> Pixels {
    let columns = size::PROFILE_RECORD_WIDTH
        + size::MATCH_ID_WIDTH
        + size::MATCH_AGE_WIDTH
        + size::PLAYER_TOTAL_WIDTH
        + size::PROFILE_COUNT_WIDTH;
    let encounters = columns + space::SECTION_GAP * 4. + (space::CARD_INSET + space::ITEM_GAP) * 2.;
    let panes = size::PROFILE_PANEL_MIN_WIDTH + space::SECTION_GAP + encounters;
    pixels(visual, panes + space::PAGE_INSET * 2.) + border::HAIRLINE * 2. + Scrollbar::width()
}

fn check_encounter_columns(visual: &mut VisualTestContext) -> TestResult {
    let header = bounds(visual, "encounter-headings")?;
    let row = bounds(visual, "encounter-0")?;
    assert_eq!(header.bottom(), row.top());
    assert_eq!(
        row.size.height,
        visual.update(|window, _| crate::table::row_height(window))
    );
    let mut previous = row.left();
    for key in ["players", "match", "played", "duration", "result"] {
        let cell = bounds(visual, selector(format!("encounter-cell-{key}-0")))?;
        assert!(cell.is_contained_within(&row), "{key} {cell:?} {row:?}");
        assert!(previous < cell.left(), "{key}");
        previous = cell.right();
    }
    Ok(())
}

fn visible_match(visual: &mut VisualTestContext) -> TestResult<String> {
    let row = bounds(visual, "encounter-cell-match-0")?;
    visual.update(|window, _| {
        texts(window)
            .into_iter()
            .find(|label| label.visible() && row.contains(&label.bounds().center()))
            .map(|label| label.text().to_owned())
            .ok_or_else(|| "missing shared match".into())
    })
}
