use std::collections::BTreeSet;

use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_match_summary::{FIRST_ENTITY_TEAM, MatchSummary};
use soular_test_support::TestResult;

const PLAYERS_PER_TEAM: usize = 6;
const LOBBY_TEAMS: [i32; 2] = [0, 1];
const STARTING_LANES: [u32; 3] = [1, 4, 6];
const GOLDEN_STATUE_BUFF: &str = "_permanent_pickup";

fn check(demo: &CorpusDemo) -> TestResult {
    let name = demo.file_name();
    let summary = MatchSummary::read(&demo.path)?;
    assert_eq!(
        summary.match_id, demo.manifest_entry.match_id,
        "{name}: match id"
    );
    assert!(
        summary.victory.tick < summary.post_match_tick,
        "{name}: the summary follows the victory"
    );
    assert_eq!(
        summary.winning_team + FIRST_ENTITY_TEAM,
        summary.victory.winning_team,
        "{name}: the summary and the victory name one winner"
    );
    assert_eq!(
        summary.players.len(),
        LOBBY_TEAMS.len() * PLAYERS_PER_TEAM,
        "{name}: player count"
    );
    let slots: BTreeSet<_> = summary
        .players
        .iter()
        .map(|player| player.player_slot)
        .collect();
    assert_eq!(
        slots.len(),
        summary.players.len(),
        "{name}: one row per slot"
    );
    for team in LOBBY_TEAMS {
        let members = summary.players.iter().filter(|player| player.team == team);
        assert_eq!(members.count(), PLAYERS_PER_TEAM, "{name}: team {team}");
        for lane in STARTING_LANES {
            let lane_members = summary
                .players
                .iter()
                .filter(|player| player.team == team && player.assigned_lane == lane);
            assert_eq!(lane_members.count(), 2, "{name}: team {team}, lane {lane}");
        }
    }
    for pause in summary.match_pauses.chunks(2) {
        let [start, end] = pause else {
            panic!("{name}: a pause has one entry");
        };
        assert_eq!(
            (start.pause_duration_s, start.game_time_s),
            (0, end.game_time_s),
            "{name}: a pause starts with an entry of zero seconds"
        );
        assert!(end.pause_duration_s > 0, "{name}: a pause has a duration");
    }
    for player in &summary.players {
        let slot = player.player_slot;
        assert_eq!(
            player.stats.last().map(|stats| stats.time_stamp_s),
            Some(summary.duration_s),
            "{name}: slot {slot}: the last periodic sample is stamped at the duration"
        );
        assert!(
            player
                .stats
                .windows(2)
                .all(|pair| pair[0].time_stamp_s < pair[1].time_stamp_s),
            "{name}: slot {slot}: periodic samples in order"
        );
        assert_eq!(
            player.death_details.len(),
            usize::try_from(player.deaths)?,
            "{name}: slot {slot}: one entry per death"
        );
        assert!(
            player
                .death_details
                .windows(2)
                .all(|pair| pair[0].game_time_s <= pair[1].game_time_s),
            "{name}: slot {slot}: deaths in order"
        );
        for buff in &player.power_up_buffs {
            if buff.r#type.contains(GOLDEN_STATUE_BUFF) {
                assert!(buff.is_permanent, "{name}: slot {slot}: {}", buff.r#type);
                assert_eq!(
                    buff.pickup_times_s.len(),
                    usize::try_from(buff.value)?,
                    "{name}: slot {slot}: one time per {} pickup",
                    buff.r#type
                );
            }
        }
    }
    Ok(())
}

#[test]
fn the_post_match_summary_reader_decodes_every_field_the_oracles_use() -> TestResult {
    let demos = Corpus::open_workspace()?.present_demos(DemoSelection::All)?;
    try_in_parallel(&demos, check)?;
    Ok(())
}
