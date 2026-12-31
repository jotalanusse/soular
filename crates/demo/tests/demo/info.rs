use std::collections::BTreeMap;

use soular_corpus::DemoSelection;
use soular_demo::Demo;
use soular_demo::ids::GameVersion;

use crate::support::{TICKS_PER_SECOND, TestResult, demos, try_in_parallel};

const SURVEYED_ENGINE_BUILD_NUMBER: i32 = 10932;
const LAST_SURVEYED_GAME_VERSION: GameVersion = GameVersion(6821);

#[test]
fn header_and_file_info_match_the_manifest() -> TestResult {
    let build_numbers = try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult<_> {
        let name = demo.file_name();
        let opened = Demo::open(&demo.path)?;
        let info = opened.info();
        assert_eq!(
            info.game_version, demo.manifest_entry.game_version,
            "{name}: game version"
        );
        assert!(
            info.proto_set
                .game_versions()
                .contains(&demo.manifest_entry.game_version),
            "{name}: the proto set is the one imported for the game version"
        );
        let build_number = info
            .build_number
            .unwrap_or_else(|| panic!("{name}: no build number"));
        if info.game_version <= LAST_SURVEYED_GAME_VERSION {
            assert_eq!(
                build_number, SURVEYED_ENGINE_BUILD_NUMBER,
                "{name}: the surveyed engine build"
            );
        }
        let playback = info
            .playback
            .unwrap_or_else(|| panic!("{name}: no file info"));
        let ticks_per_second = playback
            .estimated_ticks_per_second()
            .unwrap_or_else(|| panic!("{name}: no playback duration"));
        assert!(
            (ticks_per_second - TICKS_PER_SECOND).abs() < 1e-6,
            "{name}: {ticks_per_second} ticks per second"
        );
        assert_eq!(
            playback.frame_count, playback.tick_count,
            "{name}: one frame per tick"
        );
        Ok((info.game_version, build_number))
    })?;
    let mut build_numbers_by_version = BTreeMap::new();
    for (game_version, build_number) in build_numbers {
        let first = *build_numbers_by_version
            .entry(game_version)
            .or_insert(build_number);
        assert_eq!(
            build_number, first,
            "{game_version}: every demo of a game version has one engine build"
        );
    }
    Ok(())
}
