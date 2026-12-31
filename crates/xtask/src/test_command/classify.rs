use std::collections::BTreeSet;

use super::Suite;
use crate::error::{TestError, XtaskError};

pub(super) const SOURCE_REBUILD_TEST: &str =
    "schema_builder::tests::rebuilt_source_libraries_match_the_imported_schema_data";

pub(super) const RULES: &[Rule] = &[
    Rule::of("soular-bitstream", TestPattern::Every, Suite::Logic),
    Rule::of("soular-protobuf", TestPattern::Every, Suite::Logic),
    Rule::of("soular-string-tables", TestPattern::Every, Suite::Logic),
    Rule::of("soular-ids", TestPattern::Every, Suite::Logic),
    Rule::of("soular-jobs", TestPattern::Every, Suite::Logic),
    Rule::of("soular-release", TestPattern::Every, Suite::Logic),
    Rule::of("soular-replay-file", TestPattern::Every, Suite::Logic),
    Rule::of("soular-test-support", TestPattern::Every, Suite::Logic),
    Rule::of("soular-game-data", TestPattern::Every, Suite::Logic),
    Rule::of(
        "soular-container",
        TestPattern::StartingWith("frames::"),
        Suite::Production,
    ),
    Rule::of("soular-container", TestPattern::Every, Suite::Logic),
    Rule::of(
        "soular-entities",
        TestPattern::Named(
            "data::tests::every_integer_type_of_every_stored_schema_has_the_sign_the_game_data_gives",
        ),
        Suite::Schemas,
    ),
    Rule::of(
        "soular-entities",
        TestPattern::StartingWith("synthetic::fingerprints::"),
        Suite::Schemas,
    ),
    Rule::of("soular-entities", TestPattern::Every, Suite::Logic),
    Rule::in_binary(
        "soular-analysis",
        "empty_slots",
        TestPattern::Every,
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-analysis",
        "parry_rate",
        TestPattern::Every,
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-analysis",
        "soular_analysis",
        TestPattern::Every,
        Suite::Logic,
    ),
    Rule::in_binary(
        "soular-analysis",
        "analysis",
        TestPattern::StartingWith("combat::"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-analysis",
        "analysis",
        TestPattern::StartingWith("corpus::"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-analysis",
        "analysis",
        TestPattern::StartingWith("hero_states::"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-analysis",
        "analysis",
        TestPattern::StartingWith("player_counters::"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-analysis",
        "analysis",
        TestPattern::StartingWith("spatial::"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-analysis",
        "analysis",
        TestPattern::StartingWith("spectator_timers::"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-analysis",
        "analysis",
        TestPattern::StartingWith("world::"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-match-summary",
        "soular_match_summary",
        TestPattern::Every,
        Suite::Logic,
    ),
    Rule::in_binary(
        "soular-match-summary",
        "match_summary",
        TestPattern::Every,
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-demo",
        "soular_demo",
        TestPattern::Every,
        Suite::Logic,
    ),
    Rule::in_binary(
        "soular-demo-audit",
        "soular_demo_audit",
        TestPattern::Every,
        Suite::Logic,
    ),
    Rule::in_binary(
        "soular-demo-audit",
        "demo_audit",
        TestPattern::Every,
        Suite::Production,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("data_files::"),
        Suite::Schemas,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::Named("messages::random_packet_data_never_panics"),
        Suite::Logic,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("entities::stats::"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::Named(
            "entities::death_positions_match_within_the_recorded_tick_and_coordinate_bounds",
        ),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::Named("entities::kills_deaths_assists_heroes_and_denies_equal_the_summary"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::Named(
            "string_tables::players_match_the_post_match_summary_and_every_event_slot",
        ),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::Named("messages::hero_kills_reconcile_with_the_post_match_summary"),
        Suite::Stats,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("entities::"),
        Suite::Production,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("entity_options::"),
        Suite::Production,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("info::"),
        Suite::Production,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("integer_signs::"),
        Suite::Production,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("messages::"),
        Suite::Production,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("robustness::"),
        Suite::Production,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("seeking::"),
        Suite::Production,
    ),
    Rule::in_binary(
        "soular-demo",
        "demo",
        TestPattern::StartingWith("string_tables::"),
        Suite::Production,
    ),
    Rule::of(
        "soular-definitions",
        TestPattern::StartingWith("store::"),
        Suite::Integrity,
    ),
    Rule::of("soular-definitions", TestPattern::Every, Suite::Schemas),
    Rule::of("soular-codegen", TestPattern::Every, Suite::Schemas),
    Rule::of("soular-schemas-codegen", TestPattern::Every, Suite::Schemas),
    Rule::of(
        "soular-protos",
        TestPattern::StartingWith("values::corpus::"),
        Suite::Production,
    ),
    Rule::of("soular-protos", TestPattern::Every, Suite::Schemas),
    Rule::of("soular-types", TestPattern::Every, Suite::Schemas),
    Rule::of("soular-schemas", TestPattern::Every, Suite::Schemas),
    Rule::in_binary(
        "soular-schema-builder",
        "schema_builder",
        TestPattern::Every,
        Suite::Production,
    ),
    Rule::of("soular-schema-builder", TestPattern::Every, Suite::Schemas),
    Rule::of("soular-steam-stub", TestPattern::Every, Suite::Schemas),
    Rule::of("soular-corpus", TestPattern::Every, Suite::Integrity),
    Rule::of("soular-store", TestPattern::Every, Suite::Integrity),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("catalog_qualification::"),
        Suite::Schemas,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("qualification_inventory::"),
        Suite::Schemas,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::Named(
            "schema_builder::tests::extraction_selection_keeps_each_explicit_version_and_rejects_unknown_versions",
        ),
        Suite::Schemas,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::Named(
            "game_data::import_replay_command::tests::every_stored_proto_set_is_what_the_game_libraries_of_its_versions_carry",
        ),
        Suite::Production,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("schema_import::"),
        Suite::Production,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("schema_builder::"),
        Suite::Production,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::export_gameplay_command::"),
        Suite::Production,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("field_path_qualification::"),
        Suite::Production,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("native_message_qualification::"),
        Suite::Production,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("native_layout_qualification::"),
        Suite::Production,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("native_oracle_qualification::"),
        Suite::Production,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::import_replay_command::"),
        Suite::Schemas,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("library_store::"),
        Suite::Integrity,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::tests::"),
        Suite::Integrity,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::fetch_assets_command::"),
        Suite::Integrity,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::export_artwork_command::"),
        Suite::Integrity,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("test_command::integrity::"),
        Suite::Integrity,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("cli::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("tests::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("conventions_command::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("depot_fetcher::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("depot_manifest::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("docs_command::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("fork::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::fetch_history_command::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::plan_sync_command::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::import_gameplay_command::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("release::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("replay::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-xtask",
        TestPattern::StartingWith("test_command::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("replay::tests::record::"),
        Suite::Stats,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("database::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("library::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("logging::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("performance::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("scroll::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("settings::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("shortcuts::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("storage::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("replay::model::statistics::"),
        Suite::Stats,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("replay::tests::critical_health::"),
        Suite::Stats,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("replay::tests::inventory::"),
        Suite::Stats,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("replay::tests::summary::"),
        Suite::Stats,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("about::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("app::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("artwork::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("diagnostics::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("heroes::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("format::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("replay::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("picker::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("table::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("theme::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("toast::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-app",
        TestPattern::StartingWith("updates::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-inspect",
        TestPattern::StartingWith("cli::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-inspect",
        TestPattern::StartingWith("output::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-inspect",
        TestPattern::StartingWith("snapshots::"),
        Suite::Quality,
    ),
    Rule::of(
        "soular-inspect",
        TestPattern::StartingWith("subcommand::"),
        Suite::Quality,
    ),
];

const FULL_ONLY: &[Marker] = &[
    Marker::of("soular-xtask", TestPattern::Named(SOURCE_REBUILD_TEST)),
    Marker::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::export_artwork_command::qualification::tests::"),
    ),
    Marker::of(
        "soular-xtask",
        TestPattern::Named(
            "game_data::export_gameplay_command::tests::generated_gameplay_matches_every_archived_catalog",
        ),
    ),
    Marker::of(
        "soular-xtask",
        TestPattern::Named(
            "game_data::export_gameplay_command::tests::installed_spectator_client_and_server_have_identical_native_health_defaults",
        ),
    ),
    Marker::of(
        "soular-xtask",
        TestPattern::StartingWith("game_data::import_gameplay_command::tests::archived_"),
    ),
    Marker::of(
        "soular-xtask",
        TestPattern::Named(
            "native_oracle_qualification::the_coherent_native_oracle_checks_factory_identity_and_canonical_wire",
        ),
    ),
];

const QUALITY_GATES: &[Marker] = &[
    Marker::of(
        "soular-xtask",
        TestPattern::Named("docs_command::tests::the_repository_docs_pass_the_check"),
    ),
    Marker::of(
        "soular-xtask",
        TestPattern::Named(
            "conventions_command::tests::the_workspace_follows_the_checked_conventions",
        ),
    ),
];

const INTEGRITY_GATES: &[Marker] = &[Marker::of(
    "soular-definitions",
    TestPattern::Named("store::the_committed_game_data_has_no_problem"),
)];

#[derive(Debug, Clone, Copy)]
pub(super) struct ListedTest<'list> {
    pub(super) package: &'list str,
    pub(super) binary: &'list str,
    pub(super) name: &'list str,
}

#[derive(Debug)]
pub(super) struct Rule {
    package: &'static str,
    binary: Option<&'static str>,
    tests: TestPattern,
    suite: Suite,
}

impl Rule {
    const fn of(package: &'static str, tests: TestPattern, suite: Suite) -> Self {
        Self {
            package,
            binary: None,
            tests,
            suite,
        }
    }

    const fn in_binary(
        package: &'static str,
        binary: &'static str,
        tests: TestPattern,
        suite: Suite,
    ) -> Self {
        Self {
            package,
            binary: Some(binary),
            tests,
            suite,
        }
    }

    fn matches(&self, test: ListedTest<'_>) -> bool {
        self.package == test.package
            && self.binary.is_none_or(|binary| binary == test.binary)
            && self.tests.matches(test.name)
    }
}

#[derive(Debug, Clone, Copy)]
enum TestPattern {
    Every,
    StartingWith(&'static str),
    Named(&'static str),
}

impl TestPattern {
    fn matches(self, name: &str) -> bool {
        match self {
            Self::Every => true,
            Self::StartingWith(start) => name.starts_with(start),
            Self::Named(exact_name) => name == exact_name,
        }
    }

    fn text(self) -> Option<&'static str> {
        match self {
            Self::Every => None,
            Self::StartingWith(text) | Self::Named(text) => Some(text),
        }
    }
}

#[derive(Debug)]
struct Marker {
    package: &'static str,
    tests: TestPattern,
}

impl Marker {
    const fn of(package: &'static str, tests: TestPattern) -> Self {
        Self { package, tests }
    }

    fn matches(&self, package: &str, name: &str) -> bool {
        self.package == package && self.tests.matches(name)
    }
}

pub(super) fn package_is_selected(package: &str, suites: &BTreeSet<Suite>) -> bool {
    RULES
        .iter()
        .any(|rule| rule.package == package && suites.contains(&rule.suite))
}

pub(super) fn package_is_known(package: &str) -> bool {
    RULES.iter().any(|rule| rule.package == package)
}

pub(super) fn is_quality_gate(package: &str, name: &str) -> bool {
    is_marked(QUALITY_GATES, package, name)
}

pub(super) fn is_integrity_gate(package: &str, name: &str) -> bool {
    is_marked(INTEGRITY_GATES, package, name)
}

pub(super) fn is_full_only(package: &str, name: &str) -> bool {
    is_marked(FULL_ONLY, package, name)
}

pub(super) fn suite(test: ListedTest<'_>) -> Result<Suite, XtaskError> {
    RULES
        .iter()
        .find(|rule| rule.matches(test))
        .map(|rule| rule.suite)
        .ok_or_else(|| {
            TestError::UnknownTestSuite {
                package: test.package.to_owned(),
                test_name: test.name.to_owned(),
            }
            .into()
        })
}

pub(super) fn ignore_mismatches(
    package: &str,
    names: &[String],
    ignored_names: &[String],
) -> Vec<String> {
    names
        .iter()
        .filter(|name| is_full_only(package, name) != ignored_names.contains(name))
        .map(|name| format!("{package}: {name}"))
        .collect()
}

pub(super) fn stale_patterns(rules: &[Rule], tests: &[ListedTest<'_>]) -> Vec<String> {
    let reached: BTreeSet<usize> = tests
        .iter()
        .filter_map(|test| rules.iter().position(|rule| rule.matches(*test)))
        .collect();
    let unreached_rules = rules
        .iter()
        .enumerate()
        .filter(|(index, _)| !reached.contains(index))
        .map(|(_, rule)| (rule.package, rule.tests));
    let unmatched_markers = [FULL_ONLY, QUALITY_GATES, INTEGRITY_GATES]
        .into_iter()
        .flatten()
        .filter(|marker| {
            !tests
                .iter()
                .any(|test| marker.matches(test.package, test.name))
        })
        .map(|marker| (marker.package, marker.tests));
    unreached_rules
        .chain(unmatched_markers)
        .filter_map(|(package, pattern)| {
            let text = pattern.text()?;
            let is_built = tests.iter().any(|test| test.package == package);
            is_built.then(|| format!("{package}: {text}"))
        })
        .collect()
}

fn is_marked(markers: &[Marker], package: &str, name: &str) -> bool {
    markers.iter().any(|marker| marker.matches(package, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use soular_test_support::TestResult;

    fn listed<'list>(
        package: &'list str,
        binary: &'list str,
        name: &'list str,
    ) -> ListedTest<'list> {
        ListedTest {
            package,
            binary,
            name,
        }
    }

    #[test]
    fn every_selected_suite_builds_the_packages_of_its_owned_tests() -> TestResult {
        assert_eq!(
            Suite::ALL.as_slice(),
            <Suite as clap::ValueEnum>::value_variants()
        );
        for (package, binary, name, expected) in [
            (
                "soular-demo",
                "demo",
                "messages::hero_kills_reconcile_with_the_post_match_summary",
                Suite::Stats,
            ),
            (
                "soular-demo",
                "demo",
                "entities::stats::levels_match",
                Suite::Stats,
            ),
            (
                "soular-demo",
                "demo",
                "seeking::restores_tables",
                Suite::Production,
            ),
            (
                "soular-demo",
                "demo",
                "messages::random_packet_data_never_panics",
                Suite::Logic,
            ),
            (
                "soular-demo",
                "soular_demo",
                "schema::tests::invalid",
                Suite::Logic,
            ),
            (
                "soular-match-summary",
                "match_summary",
                "the_post_match_summary_reader_decodes_every_field_the_oracles_use",
                Suite::Stats,
            ),
            (
                "soular-match-summary",
                "soular_match_summary",
                "summary::tests::an_account_key_prints_no_digit_of_the_account",
                Suite::Logic,
            ),
            (
                "soular-definitions",
                "soular_definitions",
                "store::tests::rejects_corruption",
                Suite::Integrity,
            ),
            (
                "soular-xtask",
                "soular-xtask",
                "schema_import::tests::equals_replay",
                Suite::Production,
            ),
            (
                "soular-schemas",
                "schemas",
                "typed_reads::values_match",
                Suite::Schemas,
            ),
            (
                "soular-inspect",
                "inspect",
                "cli::arguments_fail",
                Suite::Quality,
            ),
            (
                "soular-app",
                "soular-app",
                "replay::model::statistics::tests::totals_match",
                Suite::Stats,
            ),
            (
                "soular-app",
                "soular-app",
                "replay::charts::tests::axis_labels",
                Suite::Quality,
            ),
            (
                "soular-app",
                "soular-app",
                "settings::tests::loads",
                Suite::Quality,
            ),
        ] {
            assert_eq!(suite(listed(package, binary, name))?, expected);
            assert!(package_is_selected(package, &BTreeSet::from([expected])));
        }
        Ok(())
    }

    #[test]
    fn a_test_of_an_unknown_package_or_an_unclassified_module_is_refused() {
        assert!(suite(listed("soular-future", "future", "tests::unknown")).is_err());
        assert!(suite(listed("soular-demo", "demo", "new_module::reads_something")).is_err());
        assert!(
            suite(listed(
                "soular-xtask",
                "soular-xtask",
                "new_command::tests::runs"
            ))
            .is_err()
        );
        assert!(suite(listed("soular-app", "soular-app", "future::tests::loads")).is_err());
        assert!(!package_is_known("soular-future"));
    }

    #[test]
    fn similar_words_do_not_move_logic_or_production_tests_between_suites() -> TestResult {
        assert_eq!(
            suite(listed(
                "soular-entities",
                "soular_entities",
                "decoder::tests::integer_type_schema_error"
            ))?,
            Suite::Logic
        );
        assert_eq!(
            suite(listed(
                "soular-demo",
                "demo",
                "messages::stats_are_not_selected"
            ))?,
            Suite::Production
        );
        assert_eq!(
            suite(listed(
                "soular-demo",
                "demo",
                "seeking::valves_final_net_worths_counterexample"
            ))?,
            Suite::Production
        );
        assert!(!package_is_selected(
            "soular-demo",
            &BTreeSet::from([Suite::Integrity])
        ));
        assert!(!is_quality_gate(
            "soular-xtask",
            "docs_command::tests::links_paths_and_placeholders_are_told_apart"
        ));
        assert!(is_full_only("soular-xtask", SOURCE_REBUILD_TEST));
        assert!(!is_full_only(
            "soular-xtask",
            "schema_builder::tests::every_stored_server_library_from_the_codegen_database_on_has_every_anchor_once"
        ));
        assert!(is_integrity_gate(
            "soular-definitions",
            "store::the_committed_game_data_has_no_problem"
        ));
        assert!(!is_integrity_gate(
            "soular-definitions",
            "store::every_file_a_version_uses_is_listed_once_with_bundles_before_their_parts"
        ));
        Ok(())
    }

    #[test]
    fn ignored_and_full_only_are_the_same_tests() {
        let ignored = [
            "game_data::import_gameplay_command::tests::archived_ability_definitions_keep_each_property"
                .to_owned(),
            "docs_command::tests::a_new_ignored_test".to_owned(),
        ];
        let names = [
            ignored[0].clone(),
            ignored[1].clone(),
            SOURCE_REBUILD_TEST.to_owned(),
            "docs_command::tests::a_test_every_run_has".to_owned(),
        ];
        assert_eq!(
            ignore_mismatches("soular-xtask", &names, &ignored),
            [
                "soular-xtask: docs_command::tests::a_new_ignored_test".to_owned(),
                format!("soular-xtask: {SOURCE_REBUILD_TEST}"),
            ]
        );
    }

    #[test]
    fn a_pattern_that_matches_no_test_of_a_built_package_is_stale() {
        let tests = [
            listed(
                "soular-container",
                "container",
                "frames::every_frame_is_read",
            ),
            listed(
                "soular-container",
                "soular_container",
                "reader::tests::reads",
            ),
            listed("soular-protos", "protos", "versions::every_set_decodes"),
        ];
        assert_eq!(
            stale_patterns(RULES, &tests),
            ["soular-protos: values::corpus::"]
        );
    }

    #[test]
    fn a_rule_that_an_earlier_rule_shadows_is_stale() {
        let rules = [
            Rule::in_binary(
                "soular-example",
                "example",
                TestPattern::StartingWith("entities::"),
                Suite::Production,
            ),
            Rule::in_binary(
                "soular-example",
                "example",
                TestPattern::StartingWith("entities::stats::"),
                Suite::Stats,
            ),
        ];
        let tests = [listed("soular-example", "example", "entities::stats::a")];
        assert_eq!(
            stale_patterns(&rules, &tests),
            ["soular-example: entities::stats::"]
        );
    }

    #[test]
    fn a_package_that_was_not_built_has_no_stale_pattern() {
        assert_eq!(stale_patterns(RULES, &[]), Vec::<String>::new());
    }
}
