use gpui::px;
use gpui_kit::component::{ActiveTheme as _, theme::ThemeConfig};
use soular_test_support::TestResult;

use super::text::TextRole;
use super::{BASE_SIZE, size, space};

#[test]
fn rem_tokens_equal_their_pixels_at_the_base_font_of_the_theme() {
    let cx = crate::test_support::test_context();
    cx.update(|app| {
        crate::test_support::init(app);
        let base = app.theme().font_size;
        assert_eq!(
            base,
            px(BASE_SIZE),
            "theme.json sets another base font size"
        );
        let tokens = [
            (space::ITEM_GAP, 4.),
            (space::SECTION_GAP, 8.),
            (space::CARD_INSET, 12.),
            (space::CHIP_VERTICAL_INSET, 2.),
            (space::LINE_GAP, 2.),
            (space::WIDE_GAP, 12.),
            (space::PAGE_INSET, 12.),
            (TextRole::Screen.size(), 26.),
            (TextRole::Panel.size(), 18.),
            (TextRole::Group.size(), 16.),
            (TextRole::Group.line_height(), 22.),
            (size::HISTORY_PLOT_HEIGHT, 88.),
            (TextRole::Body.size(), 15.),
            (TextRole::Figure.size(), 14.),
            (TextRole::Note.size(), 13.),
            (TextRole::Clock.size(), 14.),
            (size::CLOCK_WIDTH, 55.5),
            (size::CONTROL, 32.),
            (size::PRIMARY_CONTROL, 36.),
            (size::COMPACT_CONTROL, 24.),
            (size::NAV_ROW_HEIGHT, 38.),
            (size::EVENT_ROW_HEIGHT, 40.),
            (size::COMPARISON_ROW_HEIGHT, 45.),
            (size::MIN_WIDE_HERO_CONTENT_WIDTH, 506.),
            (size::MIN_MAP_PANEL_WIDTH, 340.),
            (size::SCOREBOARD_SIDE_BY_SIDE_WIDTH, 976.),
            (size::SCOREBOARD_COMPACT_WIDTH, 560.),
            (size::SCOREBOARD_STACKED_WIDTH, 450.),
            (size::DIALOG_WIDTH, 690.),
            (size::ZOOM_RESET_WIDTH, 37.5),
            (size::SPEED_PICKER_WIDTH, 75.),
            (size::SPEED_MENU_WIDTH, 82.5),
            (size::PICKER_WIDTH, 150.),
            (size::METRIC_PICKER_WIDTH, 180.),
            (size::AXIS_GUTTER, 42.),
            (size::RATE_AXIS_GUTTER, 64.),
            (size::TIE_COLUMN, 22.5),
        ]
        .into_iter()
        .chain(
            size::SCORE_COLUMNS
                .into_iter()
                .zip([36., 52., 52., 70., 70., 78.]),
        )
        .chain(
            size::COMPACT_SCORE_COLUMNS
                .into_iter()
                .zip([30., 46., 46., 58., 58., 66.]),
        );
        for (token, pixels) in tokens {
            assert_eq!(token.to_pixels(base), px(pixels), "{token:?}");
        }
    });
}

#[test]
fn every_text_role_has_a_line_at_least_as_tall_as_its_size() {
    let roles = [
        TextRole::Screen,
        TextRole::Panel,
        TextRole::Group,
        TextRole::Body,
        TextRole::Figure,
        TextRole::Note,
        TextRole::Clock,
    ];
    for role in roles {
        assert!(role.line_height().0 >= role.size().0, "{role:?}");
    }
}

#[test]
fn every_theme_key_names_a_field_of_the_kit_schema() -> TestResult {
    let theme: serde_json::Value = serde_json::from_str(include_str!("../theme.json"))?;
    let schema = serde_json::to_value(ThemeConfig::default())?;
    for (theme, schema) in [(&theme, &schema), (&theme["colors"], &schema["colors"])] {
        let unknown: Vec<_> = theme
            .as_object()
            .ok_or("a theme group is not an object")?
            .keys()
            .filter(|key| schema.get(key.as_str()).is_none())
            .collect();
        assert!(
            unknown.is_empty(),
            "keys the kit does not read: {unknown:?}"
        );
    }
    Ok(())
}

#[test]
fn installed_status_colours_match_health_and_team_accents() {
    let cx = crate::test_support::test_context();
    cx.update(|app| {
        crate::test_support::init(app);
        let theme = app.theme();
        assert_eq!(theme.success, super::color::healthy());
        assert_eq!(theme.warning, super::color::low_health());
        assert_eq!(theme.danger, super::color::critical());
        assert_eq!(
            theme.info,
            super::color::team(soular_analysis::MatchTeam::Sapphire).accent
        );
    });
}

#[test]
fn neutral_kit_colours_are_declared_in_the_theme_file() -> TestResult {
    let theme: serde_json::Value = serde_json::from_str(include_str!("../theme.json"))?;
    let undeclared: Vec<_> = [
        "accent.background",
        "background",
        "border",
        "button.active.background",
        "foreground",
        "group_box.background",
        "input.border",
        "link",
        "muted.background",
        "muted.foreground",
        "overlay",
        "popover.background",
        "primary.background",
        "ring",
        "scrollbar.thumb.background",
        "secondary.background",
        "secondary.hover.background",
        "selection.background",
        "sidebar.background",
        "sidebar.border",
        "sidebar.foreground",
        "slider.background",
        "tab.active.background",
        "tab.active.foreground",
        "tab.foreground",
        "tab_bar.background",
    ]
    .into_iter()
    .filter(|key| theme["colors"].get(key).is_none())
    .collect();
    assert!(
        undeclared.is_empty(),
        "kit colours left at the kit's default: {undeclared:?}"
    );
    Ok(())
}
