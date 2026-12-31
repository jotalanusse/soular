use soular_analysis::AnalysisError;
use soular_demo::ids::Tick;
use soular_demo::protos::DecodeError;

use super::*;
use crate::logging::capture::events;

#[test]
fn a_replay_load_reports_once_per_stage_and_keeps_the_same_id() -> TestResult {
    let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let (_, view) = open_test_window(&mut cx)?;
    let records = events(|| select_path(&mut cx, &view, Some(replay.path.clone())));
    let loads: Vec<_> = records
        .iter()
        .filter(|row| row["load_id"].is_number() && row["event"] != "replay.map_unavailable")
        .collect();
    let names: Vec<_> = loads
        .iter()
        .map(|row| row["event"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "replay.started",
            "replay.scan_started",
            "replay.scanned",
            "replay.prepared",
            "replay.loaded"
        ]
    );
    assert!(
        loads
            .iter()
            .all(|row| row["load_id"] == loads[0]["load_id"])
    );
    assert_eq!(loads[1]["file_bytes"], replay.manifest_entry.size_bytes);
    assert!(loads[2..].iter().all(|row| row["elapsed_ms"].is_u64()));
    let loaded = loads.last().unwrap();
    assert_eq!(loaded["level"], "INFO");
    assert_eq!(loaded["message"], "replay loaded");
    let text = serde_json::to_string(&records)?;
    assert!(!text.contains(&replay.manifest_entry.match_id.to_string()));
    cx.read(|app| {
        let view = view.read(app);
        let replay = &view.opened.as_ref().unwrap().replay;
        assert_eq!(loaded["player_count"], replay.roster.len());
        assert_eq!(loaded["game_version"], replay.game_version.0);
        assert_eq!(loaded["map_available"], replay.map.is_some());
        assert_eq!(loaded["transcript_count"], replay.transcript.len());
    });
    Ok(())
}

#[test]
fn decode_failures_distinguish_the_demo_frame_from_the_analysis_message() {
    let source = DecodeError::LengthPastEnd {
        size_bytes: 2,
        remaining_bytes: 1,
    };
    let frame = FailureReason::Analysis(AnalysisError::Demo(DemoError::Decode {
        kind: CommandKind::Packet,
        tick: Tick::Signon,
        source: source.clone(),
    }));
    let message = FailureReason::Analysis(AnalysisError::Decode {
        message: "private-content",
        tick: Tick::Signon,
        source,
    });
    assert_eq!(frame.variant(), "Analysis::Demo::Decode");
    assert_eq!(message.variant(), "Analysis::Decode");
}

#[test]
fn rejected_files_and_worker_panics_keep_private_input_out_of_logs() -> TestResult {
    let directory = TemporaryDirectory::new("app-logging")?;
    let path = directory.path().join("private-example.dem");
    let mut cx = crate::test_support::test_context();
    let (_, view) = open_test_window(&mut cx)?;
    let records = events(|| select_path(&mut cx, &view, Some(path.clone())));
    let failure = records
        .iter()
        .find(|r| r["event"] == "replay.failed")
        .unwrap();
    assert_eq!(failure["reason"], "Open::DemoUnreadable");
    assert_eq!(failure["level"], "WARN");
    assert_eq!(
        failure["os_error"],
        serde_json::json!(fs::File::open(&path).unwrap_err().raw_os_error())
    );
    assert!(!serde_json::to_string(&records)?.contains("private-example"));
    let records = events(|| {
        view.update(&mut cx, |view, cx| {
            let load = PendingLoad::start_with(path, cx, |_, _, _, _, _| panic!("private-payload"));
            view.begin_load(load, cx);
        });
        cx.run_until_parked();
    });
    let panic = records
        .iter()
        .find(|r| r["event"] == "replay.worker_panicked")
        .unwrap();
    assert_eq!(panic["level"], "ERROR");
    assert!(!serde_json::to_string(&records)?.contains("private-"));
    Ok(())
}

#[test]
fn canceled_and_replaced_loads_have_distinct_outcomes_without_warnings() -> TestResult {
    let mut cx = crate::test_support::test_context();
    let (_, view) = open_test_window(&mut cx)?;
    let records = events(|| {
        select_path(&mut cx, &view, None);
        view.update(&mut cx, |view, cx| {
            view.load_path("first.dem".into(), cx);
            view.load_path("second.dem".into(), cx);
            view.pending.take().unwrap().cancel();
        });
        cx.run_until_parked();
    });
    assert!(records.iter().any(|r| r["event"] == "picker.canceled"));
    assert!(
        records
            .iter()
            .all(|r| r["level"] != "WARN" && r["level"] != "ERROR")
    );
    let ids: Vec<_> = records
        .iter()
        .filter(|r| r["event"] == "replay.started")
        .map(|r| &r["load_id"])
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    let canceled: Vec<_> = records
        .iter()
        .filter(|r| r["event"] == "replay.canceled")
        .collect();
    assert_eq!(canceled.len(), 2);
    for (index, reason) in ["replaced", "user"].into_iter().enumerate() {
        assert_eq!(&canceled[index]["load_id"], ids[index]);
        assert_eq!(canceled[index]["reason"], reason);
    }
    Ok(())
}

#[test]
fn cursor_changes_are_quiet_while_explicit_playback_changes_are_recorded() -> TestResult {
    let Some(mut page) = ReplayPage::open(size(px(1440.), px(960.)))? else {
        return Ok(());
    };
    let start = page.prepared.time.start;
    let events = events(|| {
        page.dashboard.update(&mut page.cx, |view, cx| {
            for offset in 0..100 {
                view.pin_tick(GameTick(start.0 + offset), cx);
            }
            view.toggle_playback(cx);
            view.pause(cx);
            view.select_page(DashboardPage::Comparison, cx);
            view.select_page(DashboardPage::Comparison, cx);
        });
    });
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["event"], "playback.state_changed");
    assert_eq!(events[0]["playing"], true);
    assert_eq!(events[0]["tick"], start.0 + 99);
    assert_eq!(events[1]["event"], "playback.state_changed");
    assert_eq!(events[1]["playing"], false);
    assert_eq!(events[2]["event"], "ui.replay_tab_changed");
    Ok(())
}
