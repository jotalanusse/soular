mod heroes;
mod library;
mod navigation;
mod performance;
mod reference;

use gpui::{AppContext as _, Modifiers, TestAppContext, VisualTestContext, px, size};
use gpui_kit::component::ActiveTheme as _;
use soular_test_support::TestResult;

use super::{Page, Workspace};

const REPORT_WINDOW: gpui::Size<gpui::Pixels> = size(px(1920.), px(1100.));

#[test]
fn every_sidebar_destination_has_a_bundled_icon() -> TestResult {
    use gpui::AssetSource as _;

    for page in Page::PRIMARY.into_iter().chain([Page::About]) {
        let path = page.icon().path();
        let image = crate::artwork::AppAssets.load(&path)?;
        assert!(
            image.is_some_and(|bytes| !bytes.is_empty()),
            "{}",
            page.label()
        );
    }
    Ok(())
}

#[test]
fn about_previews_and_copies_the_same_system_and_graphics_snapshot() -> TestResult {
    let mut cx = crate::test_support::test_context();
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, REPORT_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    visual.simulate_scale_factor_change(1.);
    cx.refresh()?;
    click_control("about", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("changelog").is_some());
    click_control("create-report", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("report-preview").is_some());
    assert!(cx.read_from_clipboard().is_none());
    visual.simulate_keystrokes("escape");
    cx.refresh()?;
    assert!(visual.debug_bounds("report-preview").is_none());
    assert!(cx.read_from_clipboard().is_none());
    click_control("create-report", &mut visual, &mut cx)?;
    visual.simulate_scale_factor_change(2.);
    cx.refresh()?;
    click_control("copy-report", &mut visual, &mut cx)?;
    let text = cx
        .read(|app| app.read_from_clipboard().and_then(|item| item.text()))
        .ok_or("missing version report")?;
    assert!(text.starts_with("# Soular debug information"));
    assert!(text.contains(&format!("Application version: {}", env!("SOULAR_VERSION"))));
    for label in [
        "Processor",
        "CPU cores",
        "RAM available to the OS",
        "Installed memory modules",
        "Motherboard",
    ] {
        assert!(
            text.lines()
                .any(|line| line.starts_with(&format!("- {label}: "))),
            "{label}"
        );
    }
    assert!(text.contains(&format!(
        "- Artwork manifest SHA-256: {}",
        env!("SOULAR_ARTWORK_SHA256")
    )));
    assert!(text.contains("Replay game version: No replay open"));
    for (heading, first_line) in [
        ("Software", "- Application version:"),
        ("System", "- Operating system:"),
        ("Graphics", "- Graphics adapter:"),
        ("Performance", "- Collection:"),
        ("Library", "- Library unavailable"),
        ("Recent errors", "- None recorded this session"),
    ] {
        assert!(
            text.contains(&format!("## {heading}\n{first_line}")),
            "{heading}"
        );
    }
    assert!(text.contains("- Graphics adapter: —"));
    assert!(text.contains("- Last replay playback frame rate: —"));
    assert!(text.contains("- Display refresh rate: 60.00 Hz"));
    assert!(text.contains("- Display scale: 100%"));
    click_control("create-report", &mut visual, &mut cx)?;
    click_control("copy-report", &mut visual, &mut cx)?;
    let updated = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .ok_or("missing second report")?;
    assert!(updated.contains("- Display scale: 200%"));
    visual.simulate_scale_factor_change(1.);
    cx.refresh()?;
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("## "))
            .collect::<Vec<_>>(),
        [
            "## Software",
            "## System",
            "## Graphics",
            "## Performance",
            "## Library",
            "## Recent errors"
        ]
    );
    click_control("project-repository", &mut visual, &mut cx)?;
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/jotalanusse/soular")
    );
    check_about_geometry(window, &mut visual, &mut cx)?;
    check_sidebar_geometry(window, &mut visual, &mut cx)
}

#[test]
fn debug_report_freezes_library_and_error_details_until_a_new_preview() -> TestResult {
    use crate::database::history::tests::game;
    use crate::storage::ReplayOpening;
    use crate::storage::tests::{flush, install_temporary};

    let _console = crate::logging::capture::console();
    let root = tempfile::tempdir()?;
    let mut cx = crate::test_support::test_context();
    install_temporary(&mut cx, root.path())?;
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, REPORT_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("about", &mut visual, &mut cx)?;
    tracing::warn!(
        event = "replay.failed",
        reason = "private.dem",
        "private failure"
    );
    click_control("create-report", &mut visual, &mut cx)?;
    flush(&mut cx)?;
    cx.refresh()?;
    assert!(visual.debug_bounds("report-preview").is_some());
    cx.update(|app| ReplayOpening::begin(app).accept(app, None, Some(game().into())));
    flush(&mut cx)?;
    tracing::error!(event = "artwork.failed", "another private failure");
    click_control("copy-report", &mut visual, &mut cx)?;
    let first = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .ok_or("missing first report")?;
    assert!(first.contains(
        "## Library\n- Saved matches: 0\n- Oldest match ID: —\n- Oldest match data revision: —"
    ));
    assert!(first.ends_with("WARN replay.failed — Could not load the replay\n"));
    assert!(!first.contains("private"));
    click_control("create-report", &mut visual, &mut cx)?;
    flush(&mut cx)?;
    cx.refresh()?;
    click_control("copy-report", &mut visual, &mut cx)?;
    let next = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .ok_or("missing second report")?;
    let (_, details) = next
        .split_once("## Library\n- Saved matches: 1\n- Oldest match ID: 123\n- Oldest match data revision: ")
        .ok_or("missing saved match summary")?;
    let (revision, errors) = details
        .split_once("\n\n## Recent errors\n")
        .ok_or("missing error section")?;
    assert!(revision.parse::<u64>()? > 0);
    assert!(
        errors
            .lines()
            .next()
            .is_some_and(|line| line.contains("ERROR artwork.failed"))
    );
    assert!(errors.ends_with("WARN replay.failed — Could not load the replay\n"));
    assert!(!next.contains("private"));
    cx.quit();
    Ok(())
}

fn latest_changelog_version() -> &'static str {
    include_str!("../../CHANGELOG.md")
        .lines()
        .find_map(|line| line.strip_prefix("## "))
        .expect("missing changelog heading")
}

#[test]
fn debug_report_stays_centered_in_the_page_and_allows_sidebar_navigation() -> TestResult {
    use crate::test_support::{bounds, selector};

    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    cx.simulate_window_resize(window, REPORT_WINDOW);
    cx.refresh()?;
    click_control("about", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("about-dialog").is_none());
    click_control("create-report", &mut visual, &mut cx)?;
    let heading = selector(format!("{}-heading", latest_changelog_version()));
    let release = bounds(&mut visual, heading)?;
    assert!(!bounds(&mut visual, "about-dialog")?.contains(&release.center()));
    visual.simulate_click(release.center(), Modifiers::default());
    cx.refresh()?;
    assert!(visual.debug_bounds("about-dialog").is_none());
    assert!(visual.debug_bounds("about-version-card").is_some());
    click_control("create-report", &mut visual, &mut cx)?;
    let original = check_dialog_bounds(&mut visual)?;
    click_control("sidebar-toggle", &mut visual, &mut cx)?;
    assert_ne!(original, check_dialog_bounds(&mut visual)?);
    cx.simulate_window_resize(window, crate::theme::size::MIN_WINDOW);
    cx.refresh()?;
    check_dialog_bounds(&mut visual)?;
    click_control("sidebar-Replays", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("about-region").is_none());
    assert!(visual.debug_bounds("about-dialog").is_none());
    click_control("about", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("about-dialog").is_none());
    assert!(cx.read_from_clipboard().is_none());
    Ok(())
}

fn check_dialog_bounds(visual: &mut VisualTestContext) -> TestResult<gpui::Pixels> {
    let page = visual
        .debug_bounds("about-region")
        .ok_or("missing About page")?;
    let backdrop = visual
        .debug_bounds("about-dialog-backdrop")
        .ok_or("missing backdrop")?;
    let dialog = visual
        .debug_bounds("about-dialog")
        .ok_or("missing dialog")?;
    let sidebar = visual
        .debug_bounds("sidebar-toggle")
        .ok_or("missing sidebar toggle")?;
    assert_eq!(backdrop, page);
    assert!(sidebar.right() <= backdrop.left());
    assert!(page.contains(&dialog.origin) && page.contains(&dialog.bottom_right()));
    assert!((dialog.center().x - page.center().x).abs() <= px(1.));
    assert!((dialog.center().y - page.center().y).abs() <= px(1.));
    let close = visual
        .debug_bounds("about-dialog-close")
        .ok_or("missing close button")?;
    assert_eq!(
        dialog.right() - close.right(),
        crate::test_support::card_content_inset(visual)
    );
    assert_eq!(close.size, size(px(24.), px(24.)), "a compact button");
    Ok(page.left())
}

fn check_about_geometry(
    window: gpui::AnyWindowHandle,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) -> TestResult {
    use crate::test_support::bounds;

    let credit = bounds(visual, "about-credit")?;
    for selector in ["report-problem", "create-report"] {
        let control = bounds(visual, selector)?;
        assert!((control.center().y - credit.center().y).abs() <= px(1.));
        assert!(credit.right() <= control.left(), "{selector}");
    }
    for (dimensions, stacked) in [
        (REPORT_WINDOW, false),
        (crate::theme::size::MIN_WINDOW, true),
    ] {
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
        let page = bounds(visual, "about-page")?;
        for selector in ["about-version-card", "project-repository"] {
            let element = bounds(visual, selector)?;
            assert_eq!(
                page.intersect(&element),
                element,
                "{selector} at {dimensions:?}"
            );
        }
        let memory = bounds(visual, "about-field-Installed memory modules")?;
        let cpu = bounds(visual, "about-field-Processor")?;
        assert_eq!(memory.size.height, cpu.size.height);
        assert_eq!(memory.left(), cpu.left());
        for (field, value) in [
            (
                "about-field-Project repository",
                "about-value-Project repository",
            ),
            (
                "about-field-Installed memory modules",
                "about-value-Installed memory modules",
            ),
        ] {
            let label = bounds(visual, field)?;
            let value = bounds(visual, value)?;
            if stacked {
                assert_eq!(label.left(), value.left(), "{field}");
                assert!(label.bottom() <= value.top(), "{field}");
            } else {
                assert_eq!(label.top(), value.top(), "{field}");
                assert!(label.right() <= value.left(), "{field}");
            }
            assert!(value.right() <= page.right(), "{field}");
        }
    }
    assert!(
        visual
            .debug_bounds("about-field-Supported game versions")
            .is_none()
    );
    let row = bounds(visual, "about-row-Application version")?;
    visual.update(|window, _| {
        let bounds = window.pixel_snap_bounds(row).scale(window.scale_factor());
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.bounds == bounds && !quad.background.is_transparent()),
            "the row has no divider above it"
        );
    });
    Ok(())
}

#[test]
fn about_and_changelog_share_card_insets_and_vertical_spacing() -> TestResult {
    use crate::test_support::{bounds, card_content_inset, pixels, selector};

    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, size(px(1920.), px(2400.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let inset = card_content_inset(&mut visual);
    let gap = pixels(&mut visual, crate::theme::space::SECTION_GAP);
    click_control("about", &mut visual, &mut cx)?;
    for (page, cards) in [
        ("about-page", &["about-version", "about-system"][..]),
        ("changelog-page", &[latest_changelog_version()][..]),
    ] {
        let area = bounds(&mut visual, page)?;
        let mut next_top = area.top();
        for id in cards {
            let card = bounds(&mut visual, selector(format!("{id}-card")))?;
            let heading = bounds(&mut visual, selector(format!("{id}-heading")))?;
            assert_eq!(card.top(), next_top, "{id}");
            assert_eq!(card.left(), area.left(), "{id}");
            assert_eq!(card.right(), area.right(), "{id}");
            assert_eq!(heading.left() - card.left(), inset, "{id}");
            assert_eq!(heading.top() - card.top(), inset, "{id}");
            next_top = card.bottom() + gap;
        }
    }
    Ok(())
}

#[test]
fn about_keeps_two_columns_at_minimum_default_and_wide_window_sizes() -> TestResult {
    use crate::test_support::{bounds, pixels, selector, test_context};
    use crate::theme::{
        size::{DEFAULT_WINDOW, MIN_WINDOW},
        space,
    };

    let mut cx = test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("about", &mut visual, &mut cx)?;
    let gap = pixels(&mut visual, space::SECTION_GAP);
    let inset = pixels(&mut visual, space::PAGE_INSET);
    let release_id = selector(format!("{}-card", latest_changelog_version()));
    for dimensions in [MIN_WINDOW, DEFAULT_WINDOW, REPORT_WINDOW] {
        cx.simulate_window_resize(window, dimensions);
        cx.refresh()?;
        let region = bounds(&mut visual, "about-region")?;
        let left = bounds(&mut visual, "about-page")?;
        let right = bounds(&mut visual, "changelog-page")?;
        assert_eq!(left.left(), region.left() + inset);
        assert_eq!(right.left(), region.center().x + gap / 2.);
        assert!(left.right() + gap <= right.left());
        for pane in [left, right] {
            assert_eq!(pane.top(), region.top() + inset);
            assert_eq!(pane.bottom(), region.bottom() - inset);
        }
        for (first, second) in [
            (
                "about-row-Application version",
                "about-row-Project repository",
            ),
            ("about-row-Operating system", "about-row-Kernel"),
        ] {
            let first = bounds(&mut visual, first)?;
            let second = bounds(&mut visual, second)?;
            assert_eq!(first.left(), second.left());
            assert_eq!(second.top(), first.bottom());
        }
        let release = bounds(&mut visual, release_id)?;
        assert_eq!(release.left(), right.left());
        assert_eq!(release.top(), right.top());
        assert_eq!(release.right(), right.right());
    }
    Ok(())
}

#[test]
fn about_and_changelog_scroll_independently_and_reopen_at_the_top() -> TestResult {
    use crate::test_support::bounds;
    use gpui::{ScrollDelta, ScrollEvent, point};

    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, crate::theme::size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("about", &mut visual, &mut cx)?;
    let left = bounds(&mut visual, "about-page")?;
    let right = bounds(&mut visual, "changelog-page")?;
    let version = bounds(&mut visual, "about-version-card")?;
    let changelog = bounds(&mut visual, "changelog")?;
    assert!(changelog.bottom() > right.bottom());
    let scroll = |visual: &mut VisualTestContext, position, distance: gpui::Pixels| {
        visual.simulate_mouse_move(position, None, Modifiers::default());
        visual.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), -distance)),
            ..Default::default()
        });
    };
    scroll(&mut visual, right.center(), changelog.bottom());
    cx.refresh()?;
    let scrolled = bounds(&mut visual, "changelog")?;
    assert!(scrolled.top() < changelog.top());
    assert!(scrolled.bottom() <= right.bottom());
    assert_eq!(bounds(&mut visual, "about-version-card")?, version);
    let report = bounds(&mut visual, "create-report")?;
    assert!(report.bottom() > left.bottom());
    scroll(&mut visual, left.center(), report.bottom());
    cx.refresh()?;
    let visible = bounds(&mut visual, "create-report")?;
    assert_eq!(
        left.intersect(&visible),
        visible,
        "report button after scrolling"
    );
    assert_eq!(bounds(&mut visual, "changelog")?, scrolled);
    click_control("sidebar-Replays", &mut visual, &mut cx)?;
    click_control("about", &mut visual, &mut cx)?;
    assert_eq!(bounds(&mut visual, "about-version-card")?, version);
    assert_eq!(bounds(&mut visual, "changelog")?, changelog);
    Ok(())
}

fn check_sidebar_geometry(
    window: gpui::AnyWindowHandle,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) -> TestResult {
    let viewport = size(px(1024.), px(1000.));
    cx.simulate_window_resize(window, viewport);
    cx.refresh()?;
    let nav_bounds = |visual: &mut VisualTestContext| {
        [
            "sidebar-Replays",
            "sidebar-Players",
            "sidebar-Matches",
            "sidebar-Heroes",
            "sidebar-Reference",
            "sidebar-Performance",
            "sidebar-Settings",
            "sidebar-About",
        ]
        .into_iter()
        .map(|selector| crate::test_support::bounds(visual, selector))
        .collect::<TestResult<Vec<_>>>()
    };
    let expanded = nav_bounds(visual)?;
    let gap = crate::test_support::pixels(visual, crate::theme::space::SECTION_GAP);
    for rows in expanded.windows(2) {
        assert!(rows[0].bottom() + gap <= rows[1].top());
    }
    let about = expanded.last().ok_or("missing About row")?;
    assert_eq!(about.bottom() + gap, viewport.height);
    let toggle = visual
        .debug_bounds("sidebar-toggle")
        .ok_or("missing sidebar toggle")?;
    let control = crate::test_support::pixels(visual, crate::theme::size::CONTROL);
    assert_eq!(toggle.size, size(control, control), "an icon button");
    let row_height = crate::test_support::pixels(visual, crate::theme::size::NAV_ROW_HEIGHT);
    for collapsed in [true, false] {
        let toggle = visual
            .debug_bounds("sidebar-toggle")
            .ok_or("missing sidebar toggle")?;
        visual.simulate_click(toggle.center(), Modifiers::default());
        cx.refresh()?;
        for (before, after) in expanded.iter().zip(nav_bounds(visual)?) {
            assert_eq!(after.top(), before.top());
            assert_eq!(after.size.height, row_height);
        }
        if collapsed {
            let about = visual.debug_bounds("about").ok_or("missing About button")?;
            let rail = crate::theme::size::COLLAPSED_SIDEBAR_WIDTH;
            assert!(about.left() >= px(0.) && about.right() <= rail);
            assert_eq!(
                about.left(),
                rail - crate::theme::border::HAIRLINE - about.right()
            );
        }
    }
    Ok(())
}

#[test]
fn debug_report_uses_the_open_replay_build_and_omits_its_file_path() -> TestResult {
    let Some(replay) = soular_corpus::Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, workspace) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    workspace.update(&mut cx, Workspace::choose_replay);
    cx.simulate_path_prompt_response(|_| Some(vec![replay.path.clone()]));
    cx.run_until_parked();
    cx.refresh()?;
    cx.simulate_window_resize(window, REPORT_WINDOW);
    cx.refresh()?;
    for selector in ["about", "create-report", "copy-report"] {
        click_control(selector, &mut visual, &mut cx)?;
    }
    let text = cx
        .read(|app| app.read_from_clipboard().and_then(|item| item.text()))
        .ok_or("missing replay report")?;
    assert!(text.contains(&format!(
        "Replay game version: {}",
        replay.manifest_entry.game_version
    )));
    assert!(!text.contains(replay.path.to_string_lossy().as_ref()));
    Ok(())
}

#[test]
fn debug_report_names_the_replay_failure_and_omits_its_file_path() -> TestResult {
    let directory = soular_test_support::TemporaryDirectory::new("app-report-failure")?;
    let path = directory.path().join("missing.dem");
    let mut cx = crate::test_support::test_context();
    let (window, workspace) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    workspace.update(&mut cx, Workspace::choose_replay);
    cx.simulate_path_prompt_response(|_| Some(vec![path.clone()]));
    cx.run_until_parked();
    cx.simulate_window_resize(window, REPORT_WINDOW);
    cx.refresh()?;
    for selector in ["about", "create-report", "copy-report"] {
        click_control(selector, &mut visual, &mut cx)?;
    }
    let text = cx
        .read(|app| app.read_from_clipboard().and_then(|item| item.text()))
        .ok_or("missing replay report")?;
    assert!(
        text.contains("- Replay failure: Open::DemoUnreadable\n"),
        "{text}"
    );
    assert!(!text.contains(path.to_string_lossy().as_ref()));
    Ok(())
}

#[test]
fn the_close_button_closes_the_report_dialog() -> TestResult {
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, REPORT_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for selector in ["about", "create-report"] {
        click_control(selector, &mut visual, &mut cx)?;
    }
    assert!(visual.debug_bounds("copy-report").is_some());
    click_control("about-dialog-close", &mut visual, &mut cx)?;
    assert!(visual.debug_bounds("copy-report").is_none());
    assert!(visual.debug_bounds("create-report").is_some());
    Ok(())
}

#[test]
fn escape_closes_the_report_dialog_with_only_soulars_key_bindings() -> TestResult {
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, REPORT_WINDOW);
    cx.refresh()?;
    cx.update(|app| {
        app.clear_key_bindings();
        crate::app::bind_keys(app);
    });
    let mut visual = VisualTestContext::from_window(window, &cx);
    for selector in ["about", "create-report"] {
        click_control(selector, &mut visual, &mut cx)?;
    }
    assert!(visual.debug_bounds("about-dialog").is_some());
    visual.simulate_keystrokes("escape");
    cx.refresh()?;
    assert_eq!(visual.debug_bounds("about-dialog"), None);
    Ok(())
}

#[test]
fn choosing_a_game_version_changes_the_hero_stats() -> TestResult {
    use soular_game_data::Gameplay;

    let (Some(earliest), Some(latest)) = (
        Gameplay::game_versions().next(),
        Gameplay::game_versions().last(),
    ) else {
        return Ok(());
    };
    let released = |game_version| {
        Gameplay::from_game_version(game_version).map(|catalog| {
            catalog
                .released_heroes()
                .map(soular_game_data::Hero::id)
                .collect::<Vec<_>>()
        })
    };
    let earlier = released(earliest).ok_or("missing earliest catalog")?;
    let added = released(latest)
        .ok_or("missing latest catalog")?
        .into_iter()
        .find(|hero| !earlier.contains(hero))
        .ok_or("no hero released after the earliest catalog")?;
    let card = crate::test_support::selector(format!("catalog-card-{}", added.0));
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, size(px(1600.), px(6000.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    click_control("sidebar-Heroes", &mut visual, &mut cx)?;
    assert!(
        visual.debug_bounds(card).is_some(),
        "{card} in the latest catalog"
    );
    click_control("hero-game-version", &mut visual, &mut cx)?;
    visual.simulate_input(&earliest.to_string());
    cx.refresh()?;
    visual.simulate_keystrokes("enter");
    cx.refresh()?;
    assert!(visual.debug_bounds(card).is_none(), "{card} in {earliest}");
    Ok(())
}

#[test]
fn the_sidebar_and_the_page_margin_keep_their_width_in_a_window_below_its_minimum() -> TestResult {
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let inset = crate::test_support::pixels(&mut visual, crate::theme::space::CARD_INSET);
    for viewport in [crate::theme::size::MIN_WINDOW, size(px(360.), px(320.))] {
        cx.simulate_window_resize(window, viewport);
        cx.refresh()?;
        assert_eq!(
            replay_viewport(&mut visual)?.left(),
            crate::theme::size::WIDE_SIDEBAR_WIDTH
        );
        let content = cx.update_window(window, |_, window, app| {
            crate::app::content_width(window, app)
        })?;
        assert_eq!(
            content,
            (viewport.width - crate::theme::size::WIDE_SIDEBAR_WIDTH - inset * 2.).max(px(0.))
        );
    }
    Ok(())
}

fn open_workspace(
    cx: &mut TestAppContext,
) -> TestResult<(gpui::AnyWindowHandle, gpui::Entity<Workspace>)> {
    crate::test_support::open_window(cx, |window, app| {
        app.set_global(super::SidebarPreference::default());
        app.new(|cx| Workspace::new(window, cx))
    })
}

fn click_control(
    id: &'static str,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) -> TestResult {
    crate::test_support::click(visual, id)?;
    cx.run_until_parked();
    cx.refresh()?;
    Ok(())
}

#[test]
fn hero_catalog_fits_the_portrait_and_sizes_the_name_band_to_its_text() -> TestResult {
    let mut cx = crate::test_support::test_context();
    let (window, _) = open_workspace(&mut cx)?;
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let tab = visual
        .debug_bounds("sidebar-Heroes")
        .ok_or("missing Heroes tab")?;
    visual.simulate_click(tab.center(), Modifiers::default());
    let art = crate::artwork::hero_card(soular_ids::HeroId(6));
    let aspect_ratio = art.map_or(1., |art| art.aspect_ratio);
    for (width, stacked) in [(1600., false), (960., false), (600., true)] {
        cx.simulate_window_resize(window, size(px(width), px(900.)));
        cx.refresh()?;
        let card = visual
            .debug_bounds("catalog-card-6")
            .ok_or("missing Abrams card")?;
        let portrait = visual
            .debug_bounds("catalog-portrait-6")
            .ok_or("missing Abrams portrait")?;
        let band = visual
            .debug_bounds("catalog-name-6")
            .ok_or("missing Abrams name")?;
        assert!(
            (portrait.size.width - portrait.size.height * aspect_ratio).abs() <= px(1.),
            "{portrait:?}"
        );
        assert_eq!(portrait.left(), card.left() + px(1.));
        assert_eq!(portrait.top(), card.top() + px(1.));
        assert_eq!(band.bottom(), portrait.bottom());
        assert_eq!(band.size.width, portrait.size.width);
        let gun = visual.debug_bounds("catalog-6-Gun").ok_or("missing Gun")?;
        let spirit = visual
            .debug_bounds("catalog-6-Spirit")
            .ok_or("missing Spirit")?;
        let vitality = visual
            .debug_bounds("catalog-6-Vitality")
            .ok_or("missing Vitality")?;
        assert_eq!(gun.left(), portrait.right() + px(1.));
        assert_eq!(vitality.right(), card.right() - px(1.));
        if stacked {
            assert_eq!(gun.bottom(), spirit.top());
            assert_eq!(spirit.bottom(), vitality.top());
            assert!(portrait.bottom() < card.bottom() - px(1.));
        } else {
            assert_eq!(gun.right(), spirit.left());
            assert_eq!(spirit.right(), vitality.left());
            assert_eq!(portrait.bottom(), card.bottom() - px(1.));
        }
        visual.update(|window, app| {
            let rem = window.rem_size();
            let band_height =
                gpui::rems(1.25).to_pixels(rem) + crate::theme::space::LINE_GAP.to_pixels(rem) * 2.;
            assert!((band.size.height - band_height).abs() <= px(1.), "{band:?}");
            let quads = window.painted_quads();
            for (bounds, color) in [
                (card, app.theme().group_box),
                (portrait, app.theme().group_box),
                (band, crate::theme::color::artwork_band()),
            ] {
                let bounds = window
                    .pixel_snap_bounds(bounds)
                    .scale(window.scale_factor());
                assert!(
                    quads
                        .iter()
                        .any(|q| q.bounds == bounds && q.background.as_solid() == Some(color))
                );
            }
        });
    }
    Ok(())
}

#[test]
fn overflowing_picker_shows_the_thumb_on_the_menu_surface() -> TestResult {
    use gpui_kit::component::scroll::Scrollbar;

    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, _) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, crate::theme::size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for id in ["sidebar-Heroes", "hero-game-version"] {
        let control = visual.debug_bounds(id).ok_or(id)?;
        visual.simulate_click(control.center(), Modifiers::default());
        cx.refresh()?;
    }
    let options = visual
        .debug_bounds("picker-scrolling-options")
        .ok_or("no overflowing options")?;
    for position in [
        options.center(),
        options.bottom_right() - gpui::point(px(2.), px(2.)),
    ] {
        visual.simulate_mouse_move(position, None, Modifiers::default());
        cx.refresh()?;
        visual.update(|window, app| {
            let scale = window.scale_factor();
            let area = window.pixel_snap_bounds(options).scale(scale);
            let track = Scrollbar::width().scale(scale);
            let theme = app.theme();
            let quads = window.painted_quads();
            assert!(
                quads.iter().any(|quad| {
                    area.contains(&quad.bounds.center())
                        && quad.bounds.left() >= area.right() - track
                        && quad.bounds.size.height < area.size.height
                        && quad.background.as_solid() == Some(theme.scrollbar_thumb)
                }),
                "missing scrollbar thumb"
            );
            assert!(
                quads.iter().all(|quad| {
                    quad.bounds.top() != area.top()
                        || quad.bounds.bottom() != area.bottom()
                        || quad.bounds.right() != area.right()
                        || quad.bounds.size.width > track
                        || quad.background.is_transparent()
                        || quad.background.as_solid() == Some(theme.popover)
                }),
                "scrollbar track obscures the menu surface"
            );
        });
    }
    Ok(())
}

#[test]
fn replay_pages_share_panel_insets_and_keep_the_active_chip_inside_the_tab_bar() -> TestResult {
    let Some(replay) = soular_corpus::Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    cx.update(|app| app.set_reduce_motion(true));
    let (window, workspace) = open_workspace(&mut cx)?;
    cx.simulate_window_resize(window, crate::theme::size::MIN_WINDOW);
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert_eq!(
        replay_viewport(&mut visual)?.right(),
        crate::theme::size::MIN_WINDOW.width
    );
    workspace.update(&mut cx, Workspace::choose_replay);
    cx.simulate_path_prompt_response(|_| Some(vec![replay.path.clone()]));
    cx.run_until_parked();
    cx.refresh()?;
    assert_eq!(
        crate::theme::size::MIN_WINDOW.width - replay_viewport(&mut visual)?.right(),
        gpui_kit::component::scroll::Scrollbar::width()
    );
    let content_inset = crate::test_support::card_content_inset(&mut visual);
    let chip_inset = crate::test_support::pixels(&mut visual, crate::theme::space::ITEM_GAP)
        + crate::theme::border::HAIRLINE;
    for (viewport, sidebar) in [
        (
            size(px(1440.), px(1400.)),
            crate::theme::size::WIDE_SIDEBAR_WIDTH,
        ),
        (
            crate::theme::size::MIN_WINDOW,
            crate::theme::size::WIDE_SIDEBAR_WIDTH,
        ),
    ] {
        cx.simulate_window_resize(window, viewport);
        cx.refresh()?;
        let inset = crate::test_support::pixels(&mut visual, crate::theme::space::PAGE_INSET);
        let bar = check_replay_tabs(&mut visual, sidebar, inset)?;
        assert!(visual.debug_bounds("replay-tab-Events").is_none());
        assert!(visual.debug_bounds("replay-tab-Map").is_none());
        for (tab, card, heading) in [
            (
                "replay-tab-Overview",
                "replay-map-card",
                "replay-map-heading",
            ),
            (
                "replay-tab-Comparison",
                "lane-comparison-card",
                "lane-comparison-heading",
            ),
        ] {
            let chip = visual.debug_bounds(tab).ok_or(tab)?;
            assert!(bar.contains(&chip.origin) && bar.contains(&chip.bottom_right()));
            assert!(
                chip.top() >= bar.top() + chip_inset && chip.bottom() <= bar.bottom() - chip_inset
            );
            visual.simulate_click(chip.center(), Modifiers::default());
            cx.refresh()?;
            check_selected_chip(&mut visual, tab)?;
            let card = visual.debug_bounds(card).ok_or(card)?;
            let heading = visual.debug_bounds(heading).ok_or(heading)?;
            assert_eq!(heading.left() - card.left(), content_inset);
            assert_eq!(heading.top() - card.top(), content_inset);
            assert_eq!(card.right() - heading.right(), content_inset);
        }
        click_control("replay-tab-Overview", &mut visual, &mut cx)?;
        check_selected_chip(&mut visual, "replay-tab-Overview")?;
        assert!(visual.debug_bounds("replay-map-card").is_some());
        cx.executor().advance_clock(crate::window_resize::SETTLE);
        cx.run_until_parked();
        cx.refresh()?;
        assert!(visual.debug_bounds("match-events-heading").is_some());
    }
    let replays = visual
        .debug_bounds("sidebar-Replays")
        .ok_or("missing Replays")?;
    visual.simulate_click(replays.center(), Modifiers::default());
    cx.simulate_window_resize(window, crate::theme::size::MIN_WINDOW);
    cx.refresh()?;
    assert_eq!(
        replay_viewport(&mut visual)?.right(),
        crate::theme::size::MIN_WINDOW.width
    );
    Ok(())
}

fn replay_viewport(visual: &mut VisualTestContext) -> TestResult<gpui::Bounds<gpui::Pixels>> {
    visual
        .debug_bounds("replay-content")
        .ok_or_else(|| "missing replay viewport".into())
}

fn check_replay_tabs(
    visual: &mut VisualTestContext,
    sidebar: gpui::Pixels,
    inset: gpui::Pixels,
) -> TestResult<gpui::Bounds<gpui::Pixels>> {
    let bar = visual
        .debug_bounds("replay-tabs")
        .ok_or("missing tab bar")?;
    assert_eq!(bar.left(), sidebar + inset, "tab bar {bar:?}");
    assert_eq!(replay_viewport(visual)?.right() - bar.right(), inset);
    assert_eq!(bar.top(), inset);
    assert!(visual.debug_bounds("replay-header").is_none());
    Ok(bar)
}

fn check_selected_chip(visual: &mut VisualTestContext, tab: &'static str) -> TestResult {
    let chip = visual.debug_bounds(tab).ok_or(tab)?;
    visual.update(|window, app| {
        let painted = window.pixel_snap_bounds(chip).scale(window.scale_factor());
        let selected = app.theme().tab_active.into();
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.bounds == painted
                    && quad.background == selected
                    && quad.corner_radii.top_left > px(0.).scale(window.scale_factor())),
            "missing rounded selection on {tab}"
        );
    });
    Ok(())
}
