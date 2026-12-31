use soular_ids::HeroId;
use soular_test_support::TestResult;

use super::stats::Category;
use super::*;

type StatValues = Vec<(&'static str, Vec<f64>)>;

#[test]
fn each_hero_groups_all_authored_stats_and_keeps_missing_values() -> TestResult {
    let catalog =
        Gameplay::from_game_version(GameVersion(6864)).ok_or("missing game version 6864")?;
    let heroes = stats::roster(catalog);
    let infernus = heroes
        .iter()
        .find(|hero| hero.id == HeroId(1))
        .ok_or("missing Infernus")?;
    assert_eq!(infernus.name, "Infernus");
    let values = infernus.groups.each_ref().map(|group| {
        group
            .iter()
            .map(|stat| stat.value.as_ref())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        values,
        [
            vec!["5.5", "27", "0.11", "2.25"],
            vec!["1", "1", "1", "—"],
            vec!["830", "2", "3", "0.22"],
        ]
    );
    for (game_version, regen) in [(6821, "2.5"), (6864, "3")] {
        let catalog =
            Gameplay::from_game_version(GameVersion(game_version)).ok_or("missing catalog")?;
        let heroes = stats::roster(catalog);
        let silver = heroes
            .iter()
            .find(|hero| hero.id == HeroId(80))
            .ok_or("missing Silver")?;
        let vitality = Category::ALL
            .into_iter()
            .zip(&silver.groups)
            .find_map(|(category, group)| matches!(category, Category::Vitality).then_some(group))
            .ok_or("missing Vitality")?;
        assert_eq!(vitality[1].value.as_ref(), regen);
    }
    Ok(())
}

#[test]
fn displayed_stats_have_at_most_two_decimal_places_in_every_catalog() -> TestResult {
    for game_version in Gameplay::game_versions() {
        let catalog = Gameplay::from_game_version(game_version).ok_or("missing catalog")?;
        for hero in stats::roster(catalog) {
            for stat in hero.groups.iter().flatten() {
                if matches!(stat.label, "Starting health" | "Stamina" | "Magazine") {
                    assert!(
                        !stat.value.contains('.'),
                        "game version {game_version}, {} {} = {}",
                        hero.name,
                        stat.label,
                        stat.value
                    );
                }
                if let Some((_, fraction)) = stat.value.split_once('.') {
                    assert!(
                        fraction.len() <= 2 && !fraction.ends_with('0'),
                        "game version {game_version}, {} {} = {}",
                        hero.name,
                        stat.label,
                        stat.value
                    );
                }
            }
        }
    }
    Ok(())
}

fn displayed_values() -> TestResult<Vec<(GameVersion, StatValues)>> {
    let mut catalogs = Vec::new();
    for game_version in Gameplay::game_versions() {
        let catalog = Gameplay::from_game_version(game_version).ok_or("missing catalog")?;
        let heroes = stats::roster(catalog);
        let mut stats = StatValues::new();
        for hero in &heroes {
            for (index, stat) in hero.groups.iter().flatten().enumerate() {
                if stats.len() == index {
                    stats.push((stat.label, Vec::new()));
                }
                stats[index].1.extend(stat.value.parse::<f64>().ok());
            }
        }
        catalogs.push((game_version, stats));
    }
    Ok(catalogs)
}

#[test]
fn every_displayed_stat_has_a_finite_value_for_a_hero_of_every_catalog() -> TestResult {
    for (game_version, stats) in displayed_values()? {
        for (label, values) in stats {
            assert!(
                values.iter().any(|value| value.is_finite()),
                "game version {game_version}: no hero has a {label}"
            );
        }
    }
    Ok(())
}

#[test]
fn spirit_resist_is_a_percentage_in_every_catalog() -> TestResult {
    let mut largest = 0_f64;
    for (game_version, stats) in displayed_values()? {
        for (_, values) in stats.iter().filter(|(label, _)| *label == "Resist (%)") {
            for value in values {
                assert!(
                    (-100. ..=100.).contains(value),
                    "game version {game_version}: resist {value}"
                );
                largest = largest.max(value.abs());
            }
        }
    }
    assert!(
        largest > 1.,
        "every resist lies within one, as a fraction would"
    );
    Ok(())
}

#[test]
fn build_selection_prefers_the_replay_and_allows_an_exact_override() {
    let latest = Some(GameVersion(6864));
    let replay = Some(GameVersion(6821));
    let resolve = |choice: GameVersionChoice, replay_game_version| {
        choice
            .catalog(replay_game_version, latest)
            .map(Gameplay::game_version)
    };
    assert_eq!(resolve(GameVersionChoice::Automatic, None), latest);
    assert_eq!(resolve(GameVersionChoice::Automatic, replay), replay);
    assert_eq!(
        resolve(GameVersionChoice::Automatic, Some(GameVersion(0))),
        latest
    );
    assert_eq!(
        resolve(GameVersionChoice::Exact(GameVersion(6826)), replay),
        Some(GameVersion(6826))
    );
    assert_eq!(
        resolve(GameVersionChoice::Exact(GameVersion(0)), replay),
        None
    );
}

#[test]
fn only_an_unavailable_replay_catalog_needs_a_version_notice() -> TestResult {
    use crate::test_support::{open_window, test_context};
    use gpui::VisualTestContext;
    use gpui_kit::base::test_support::{TextSnapshot, texts};

    let mut cx = test_context();
    let (window, view) = open_window(&mut cx, |window, app| {
        app.new(|cx| HeroesView::new(window, cx))
    })?;
    let latest = Gameplay::game_versions().last().ok_or("no hero catalog")?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let notice = format!("Stats unavailable for 1. Showing {latest}.");
    for (version, expected) in [
        (None, false),
        (Some(GameVersion(1)), true),
        (Some(latest), false),
    ] {
        view.update(&mut cx, |view, cx| {
            view.set_replay_game_version(version, cx);
        });
        cx.refresh()?;
        let labels = visual.update(|window, _| texts(window));
        let mut visible = labels
            .iter()
            .filter(|label| label.visible())
            .map(TextSnapshot::text);
        assert_eq!(visible.clone().any(|text| text == notice), expected);
        assert!(!visible.any(|text| text == "Hero base stats" || text.contains(" heroes · ")));
    }
    cx.quit();
    Ok(())
}

#[test]
fn the_view_uses_the_builds_released_roster_and_localized_names() -> TestResult {
    for (game_version, count, baba_released) in [(6711, 38, false), (6864, 44, true)] {
        let catalog =
            Gameplay::from_game_version(GameVersion(game_version)).ok_or("missing catalog")?;
        let heroes = stats::roster(catalog);
        assert_eq!(heroes.len(), count);
        assert_eq!(heroes.iter().any(|hero| hero.name == "Baba"), baba_released);
        assert!(
            heroes
                .iter()
                .any(|hero| hero.id == HeroId(14) && hero.name == "Holliday")
        );
        assert_eq!(
            catalog
                .hero(HeroId(38))
                .and_then(soular_game_data::Hero::name_english),
            Some("Gunslinger")
        );
        for id in [HeroId(0), HeroId(38), HeroId(55), HeroId(83)] {
            assert!(catalog.hero(id).is_some());
            assert!(!heroes.iter().any(|hero| hero.id == id));
        }
    }
    Ok(())
}
