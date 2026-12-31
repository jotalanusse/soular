use super::*;
use crate::library::records::{PlayerPage, PlayerSort};
use crate::replay::model::events::TranscriptEvent;
use crate::replay::objective_markers::EventIcon;
use crate::replay::transcript::EventType;

#[test]
fn the_file_chooser_loads_metadata_and_team_charts_from_a_corpus_replay() -> TestResult {
    let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let root = tempfile::tempdir()?;
    crate::storage::tests::install_temporary(&mut cx, root.path())?;
    let (_window, view) = open_test_window(&mut cx)?;

    select_path(&mut cx, &view, Some(replay.path.clone()));

    crate::storage::tests::flush(&mut cx)?;
    let summary = cx.read(|app| {
        crate::storage::request(app, "test", |db, profile| {
            let usage = crate::database::history::usage(&mut db.connection, profile)?;
            let players = crate::database::history::players(
                &mut db.connection,
                profile,
                "",
                0,
                PlayerSort::default(),
            )?;
            Ok((usage, players))
        })
    });
    let (usage, players) = gpui::block_on(summary)?;
    assert_eq!((usage.match_count, usage.view_count), (1, 1));
    check_saved_players(&players);
    let saved = saved_recording(&mut cx, 1)?;
    assert_eq!(Path::new(&saved.path), replay.path.canonicalize()?);
    assert!(saved.is_present());

    cx.read(|app| -> TestResult {
        let view = view.read(app);
        let Some(loaded) = &view.opened else {
            panic!("the selected corpus replay did not load");
        };
        assert!(loaded.record.is_none());
        let prepared = &loaded.replay;
        assert_eq!(prepared.winner, Some(MatchTeam::Amber));
        assert_eq!(
            prepared.elapsed_seconds(prepared.time.victory),
            64 * 60 + 13
        );
        let victory = prepared.time.victory;
        let final_score = prepared.snapshot(victory);
        let start = prepared.snapshot(prepared.time.start);
        assert_eq!(
            final_score.teams.map(|team| team.assists),
            [Some(186), Some(133)]
        );
        assert_eq!(start.teams.map(|team| team.assists), [Some(0), Some(0)]);
        assert_eq!(
            prepared
                .difference(&Selection::default(), Statistic::NetWorth, MatchTeam::Amber)
                .value_at(victory),
            Some(66_334)
        );
        for (index, team) in MatchTeam::ALL.into_iter().enumerate() {
            let scope = Scope::Team(team);
            assert!(
                prepared
                    .statistics
                    .series(scope, Statistic::NetWorth)
                    .value_at(victory)
                    .is_some_and(|souls| souls > 0)
            );
            assert_eq!(
                prepared
                    .statistics
                    .series(scope, Statistic::Kills)
                    .value_at(victory),
                [Some(72), Some(64)][index]
            );
            assert_eq!(final_score.teams[index].deaths, [Some(64), Some(72)][index]);
        }
        check_recorded_objectives(prepared);
        assert_eq!(prepared.roster.len(), 12);
        assert!(
            prepared
                .roster
                .iter()
                .all(|row| !row.name.starts_with("Slot "))
        );
        let first = prepared.roster.first().ok_or("missing first player")?;
        let scope = Scope::Player(first.player.lobby_player_slot);
        assert!(
            prepared
                .statistics
                .series(scope, Statistic::NetWorth)
                .value_at(victory)
                .is_some()
        );
        assert_eq!(prepared.match_id, Some(replay.manifest_entry.match_id));
        assert_eq!(prepared.game_version, replay.manifest_entry.game_version);
        Ok(())
    })?;
    cx.quit();
    Ok(())
}

fn check_saved_players(page: &PlayerPage) {
    assert_eq!(page.total_count, 12);
    let players = &page.players;
    assert_eq!(players.rows.len(), 12);
    assert_eq!(players.page_count, 1);
    for player in &players.rows {
        assert!(player.hero_id.is_some());
        assert_eq!(player.match_count, 1);
        assert_eq!(player.wins + player.losses, 1);
    }
    assert_eq!(
        players.rows.iter().map(|player| player.wins).sum::<u64>(),
        6
    );
    assert_eq!(
        players.rows.iter().map(|player| player.losses).sum::<u64>(),
        6
    );
    assert_eq!(
        players.rows.iter().filter_map(|p| p.kills).sum::<u64>(),
        136
    );
}

fn check_recorded_objectives(prepared: &PreparedReplay) {
    assert!(prepared.events.iter().any(|event| {
        event.tick == GameTick(22_349)
            && event.role == EventRole::Guardian
            && event.owner == Some(MatchTeam::Sapphire)
    }));
    assert_eq!(
        prepared
            .events
            .iter()
            .filter(|event| event.role == EventRole::MidBoss)
            .map(|event| event.tick)
            .collect::<Vec<_>>(),
        [3, 136_137, 178_256, 218_852, 241_260].map(GameTick)
    );
    assert_eq!(
        prepared
            .events
            .iter()
            .filter(|event| event.tick == GameTick(109_256)
                && event.role == EventRole::Rejuvenator
                && event.owner.is_none())
            .count(),
        1
    );
    let rejuvenators: Vec<_> = prepared
        .transcript
        .iter()
        .copied()
        .filter(|event| EventType::from(*event) == EventType::Rejuvenator)
        .map(TranscriptEvent::tick)
        .filter(|tick| (109_256..=109_786).contains(&tick.0))
        .collect();
    assert_eq!(
        rejuvenators,
        [109_256, 109_768, 109_781, 109_786].map(GameTick)
    );
    for (role, glyph) in [
        (EventRole::MidBoss, crate::artwork::ReplayGlyph::MidBoss),
        (
            EventRole::Rejuvenator,
            crate::artwork::ReplayGlyph::RejuvenatorCrystal,
        ),
    ] {
        assert_eq!(role.icon(None), Some(EventIcon::Glyph(glyph)));
    }
    assert!(prepared.events.iter().any(|event| {
        event.tick == GameTick(163_251)
            && event.role == EventRole::Shrine
            && event.owner == Some(MatchTeam::Amber)
    }));
}

fn saved_recording(
    cx: &mut TestAppContext,
    views: u64,
) -> TestResult<crate::database::replays::Recording> {
    use crate::database::{history, replays};
    crate::storage::tests::flush(cx)?;
    let result = cx.read(|app| {
        crate::storage::request(app, "test", |db, profile| {
            let usage = history::usage(&mut db.connection, profile)?;
            let games = history::matches(&mut db.connection, profile, None, 0)?;
            let files = replays::for_matches(&mut db.connection, profile, &games.rows)?;
            Ok((usage, files))
        })
    });
    let (usage, mut files) = gpui::block_on(result)?;
    assert_eq!((usage.match_count, usage.view_count), (1, views));
    assert_eq!(files.len(), 1);
    Ok(files.pop().ok_or("missing replay location")?)
}

fn check_drop_zone(visual: &mut VisualTestContext) -> TestResult<gpui::Point<Pixels>> {
    let zone = visual
        .debug_bounds("replay-drop-zone")
        .ok_or("missing drop target")?;
    assert!(zone.size.height >= crate::theme::size::DROP_TARGET_HEIGHT);
    let open = visual
        .debug_bounds("choose-replay")
        .ok_or("missing open button")?;
    assert_eq!(open.size.height, px(36.), "a primary button");
    let inset = crate::test_support::card_content_inset(visual);
    assert!(
        open.left() - zone.left() >= inset
            && zone.right() - open.right() >= inset
            && zone.bottom() - open.bottom() >= inset,
        "the drop zone keeps the card inset: {zone:?}, {open:?}"
    );
    visual.update(|window, app| {
        use gpui_kit::component::ActiveTheme as _;
        let scale = window.scale_factor();
        let painted = window.pixel_snap_bounds(zone).scale(scale);
        let radius = app.theme().radius_lg.scale(scale);
        assert!(
            window.painted_quads().iter().any(|quad| {
                quad.bounds == painted
                    && quad.corner_radii == gpui::Corners::all(radius)
                    && quad.border_widths
                        == gpui::Edges::all(crate::theme::border::HAIRLINE.scale(scale))
            }),
            "the drop zone is drawn with the card's radius and hairline"
        );
    });
    Ok(zone.center())
}

#[test]
fn the_drop_zone_opens_one_replay_and_leaves_other_drops_recoverable() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let root = tempfile::tempdir()?;
    crate::storage::tests::install_temporary(&mut cx, root.path())?;
    let name = recording
        .path
        .file_name()
        .ok_or("missing replay filename")?;
    let first = root.path().join(name);
    if fs::hard_link(&recording.path, &first).is_err() {
        fs::copy(&recording.path, &first)?;
    }
    let (window, view) = open_test_window(&mut cx)?;
    cx.simulate_window_resize(window, size(px(960.0), px(700.0)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let position = check_drop_zone(&mut visual)?;
    let drop_files = |cx: &mut TestAppContext, paths: ExternalPaths| -> TestResult {
        cx.update_window(window, |_, window, app| {
            for event in [
                FileDropEvent::Entered { position, paths },
                FileDropEvent::Submit { position },
                FileDropEvent::Ended,
            ] {
                let _ = window.dispatch_event(PlatformInput::FileDrop(event), app);
            }
        })?;
        cx.run_until_parked();
        cx.refresh()?;
        Ok(())
    };

    drop_files(
        &mut cx,
        ExternalPaths(
            [recording.path.clone(), recording.path.clone()]
                .into_iter()
                .collect(),
        ),
    )?;
    assert!(cx.read(|app| {
        let view = view.read(app);
        matches!(view.selection_error, Some(SelectionError::FileCount)) && view.opened.is_none()
    }));

    drop_files(
        &mut cx,
        ExternalPaths([first.clone()].into_iter().collect()),
    )?;
    let original = saved_recording(&mut cx, 1)?;
    assert!(original.is_present());
    let destination = root.path().join("moved");
    fs::create_dir(&destination)?;
    let relocated = destination.join(name);
    fs::rename(&first, &relocated)?;
    assert!(!original.is_present());
    assert!(!saved_recording(&mut cx, 1)?.is_present());
    view.update(&mut cx, ReplayView::switch_between_library_and_replay);
    cx.refresh()?;
    drop_files(
        &mut cx,
        ExternalPaths([relocated.clone()].into_iter().collect()),
    )?;
    let updated = saved_recording(&mut cx, 2)?;
    assert!(updated.is_present());
    assert_eq!(original.match_id, updated.match_id);
    assert_eq!(original.sha256, updated.sha256);
    assert_eq!(Path::new(&updated.path), relocated.canonicalize()?);
    cx.read(|app| -> TestResult {
        let view = view.read(app);
        assert!(view.selection_error.is_none());
        let opened = view.opened.as_ref().ok_or("drop did not open the replay")?;
        let prepared = &opened.replay;
        assert_eq!(prepared.match_id, Some(recording.manifest_entry.match_id));
        Ok(())
    })
}

#[test]
fn canceling_the_file_chooser_preserves_the_open_replay() -> TestResult {
    let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let (_, view) = open_test_window(&mut cx)?;
    select_path(&mut cx, &view, Some(replay.path.clone()));
    select_path(&mut cx, &view, None);
    let directory = TemporaryDirectory::new("app-header-only")?;
    let path = directory.path().join("header-only.dem");
    write_replay_header(&path, supported_game_version()?)?;
    select_path(&mut cx, &view, Some(path));
    cx.read(|app| {
        let view = view.read(app);
        assert!(view.picker_task.is_none());
        assert_eq!(
            view.opened.as_ref().map(|opened| opened.path.as_path()),
            Some(replay.path.as_path())
        );
        assert!(matches!(
            view.failure.as_ref().map(|failed| &failed.reason),
            Some(FailureReason::Analysis(_))
        ));
    });
    Ok(())
}

#[test]
fn unreadable_invalid_and_unsupported_replays_leave_the_window_usable() -> TestResult {
    let directory = TemporaryDirectory::new("app-replay-errors")?;
    let invalid = directory.path().join("invalid.dem");
    let unsupported = directory.path().join("unsupported.dem");
    let valid = directory.path().join("valid.dem");
    fs::write(&invalid, [0; 16])?;
    write_replay_header(&unsupported, GameVersion(0))?;
    write_replay_header(&valid, supported_game_version()?)?;
    let mut cx = crate::test_support::test_context();
    crate::storage::tests::install_temporary(&mut cx, directory.path())?;
    let (_, view) = open_test_window(&mut cx)?;

    select_path(&mut cx, &view, Some(directory.path().join("missing.dem")));
    assert!(cx.read(|app| matches!(
        view.read(app).failure.as_ref().map(|failure| &failure.reason),
        Some(FailureReason::Open(DemoError::DemoUnreadable { .. }))
    )));
    select_path(&mut cx, &view, Some(invalid));
    assert!(cx.read(|app| matches!(
        view.read(app).failure.as_ref().map(|failure| &failure.reason),
        Some(FailureReason::Open(DemoError::Container(ContainerError::InvalidMagic { .. })))
    )));
    select_path(&mut cx, &view, Some(unsupported));
    cx.read(|app| {
        let Some(FailureReason::Open(error @ DemoError::UnknownGameVersion { game_version })) =
            view.read(app)
                .failure
                .as_ref()
                .map(|failure| &failure.reason)
        else {
            panic!("the selected replay should have an unknown game version");
        };
        assert_eq!(*game_version, GameVersion(0));
        assert!(error_message(error).contains("Game version 0 is unsupported"));
    });
    select_path(&mut cx, &view, Some(valid));
    assert!(cx.read(|app| matches!(
        view.read(app).failure.as_ref().map(|failed| &failed.reason),
        Some(FailureReason::Analysis(_))
    )));
    assert_no_saved_openings(&mut cx)?;
    cx.quit();
    Ok(())
}

#[test]
fn a_panic_while_a_replay_loads_is_shown_as_a_failure_and_leaves_the_window_usable() -> TestResult {
    const PANIC: &str = "the reader met input it cannot handle";
    let directory = TemporaryDirectory::new("app-replay-panic")?;
    let path = directory.path().join("panics.dem");
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;

    view.update(&mut cx, |view, cx| {
        view.pending = Some(PendingLoad::start_with(
            path.clone(),
            cx,
            |_, _, _, _, _| panic!("{PANIC}"),
        ));
    });
    cx.run_until_parked();
    cx.refresh()?;
    let message = "replay-error-Could not read the replay: soular hit an internal error. Choose \
                   another replay or try again.";
    assert!(
        VisualTestContext::from_window(window, &cx)
            .debug_bounds(message)
            .is_some()
    );
    cx.read(|app| {
        let view = view.read(app);
        assert!(view.pending.is_none() && view.opened.is_none());
        assert!(view.failure.as_ref().is_some_and(|failed| {
            failed.path == path
                && matches!(&failed.reason, FailureReason::Panic(message) if message == PANIC)
        }));
    });

    select_path(&mut cx, &view, Some(directory.path().join("missing.dem")));
    assert!(cx.read(|app| matches!(
        view.read(app).failure.as_ref().map(|failure| &failure.reason),
        Some(FailureReason::Open(DemoError::DemoUnreadable { .. }))
    )));
    Ok(())
}

#[test]
fn a_failed_replay_shows_its_message_and_retry_loads_the_same_path() -> TestResult {
    let directory = TemporaryDirectory::new("app-replay-retry")?;
    let path = directory.path().join("header-only.dem");
    write_replay_header(&path, supported_game_version()?)?;
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    select_path(&mut cx, &view, Some(path.clone()));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(
        visual
            .debug_bounds(
                "replay-error-Could not analyze the match. Choose a complete Deadlock replay."
            )
            .is_some()
    );
    fs::remove_file(&path)?;
    let retry = visual.debug_bounds("retry-load").ok_or("no Retry button")?;
    visual.simulate_click(retry.center(), Modifiers::default());
    cx.read(|app| {
        let failed = view
            .read(app)
            .failure
            .as_ref()
            .ok_or("the retry did not fail")?;
        assert_eq!(failed.path, path);
        assert!(matches!(
            failed.reason,
            FailureReason::Open(DemoError::DemoUnreadable { .. })
        ));
        Ok(())
    })
}

#[test]
fn a_failed_load_is_a_warning_under_the_drop_zone_whose_button_still_opens_a_file() -> TestResult {
    let directory = TemporaryDirectory::new("app-replay-locate")?;
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for path in [
        directory.path().join("missing.dem"),
        directory.path().to_path_buf(),
    ] {
        select_path(&mut cx, &view, Some(path.clone()));
        cx.refresh()?;
        let message = "replay-error-Could not read the file. Check that it is accessible and try \
                       again.";
        let warning = visual.debug_bounds(message).ok_or("no warning")?;
        let drop_zone = bounds(&mut visual, "replay-drop-zone")?;
        assert!(warning.top() >= drop_zone.bottom(), "{path:?}");
        assert_eq!(
            (warning.left(), warning.right()),
            (drop_zone.left(), drop_zone.right()),
            "{path:?}"
        );
        let retry = bounds(&mut visual, "retry-load")?;
        assert!(retry.top() >= warning.bottom() && retry.right() == warning.right());
        let choose = bounds(&mut visual, "choose-replay")?;
        visual.simulate_click(choose.center(), Modifiers::default());
        assert!(cx.did_prompt_for_paths(), "{path:?}");
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();
    }
    Ok(())
}

#[test]
fn the_loading_view_shows_its_stage_and_file_name() -> TestResult {
    let directory = TemporaryDirectory::new("app-replay-loading")?;
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    view.update(&mut cx, |view, cx| {
        view.load_path(directory.path().join("pending.dem"), cx);
    });
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for selector in ["loading-stage-Scanning match", "loading-file-pending.dem"] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector}");
    }
    let card = visual
        .debug_bounds("loading-file-pending.dem")
        .ok_or("missing loading card")?;
    let cancel = visual.debug_bounds("cancel-load").ok_or("missing cancel")?;
    assert_eq!(
        card.bottom() - cancel.bottom(),
        crate::test_support::card_content_inset(&mut visual)
    );
    cx.read(|app| {
        let stage = view.read(app).pending.as_ref().map(|load| load.stage);
        assert_eq!(stage.and_then(LoadStage::progress), Some(0.));
    });
    Ok(())
}

#[test]
fn archived_replays_decompress_before_analysis_and_reject_truncated_frames() -> TestResult {
    let directory = TemporaryDirectory::new("app-replay-archive")?;
    let raw = directory.path().join("header.dem");
    let archive = directory.path().join("compressed.dem.zst");
    write_replay_header(&raw, supported_game_version()?)?;
    let input = fs::File::open(&raw)?;
    let size = input.metadata()?.len();
    soular_replay_file::compress(fs::File::create(&archive)?, input, size)?;

    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    view.update(&mut cx, |view, cx| view.load_path(archive.clone(), cx));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for selector in [
        "loading-stage-Decompressing replay",
        "loading-file-compressed.dem.zst",
    ] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector}");
    }
    cx.run_until_parked();
    assert!(cx.read(|app| matches!(
        view.read(app).failure.as_ref().map(|failed| &failed.reason),
        Some(FailureReason::Analysis(_))
    )));

    let archive_bytes = fs::metadata(&archive)?.len();
    fs::OpenOptions::new()
        .write(true)
        .open(&archive)?
        .set_len(archive_bytes - 1)?;
    select_path(&mut cx, &view, Some(archive));
    cx.read(|app| {
        let Some(FailureReason::Open(error)) =
            view.read(app).failure.as_ref().map(|failed| &failed.reason)
        else {
            panic!("a truncated archive reached analysis");
        };
        assert!(error_message(error).contains("Could not decompress"));
    });
    Ok(())
}

#[test]
fn canceling_a_load_keeps_the_open_replay_and_shows_it_again() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let directory = TemporaryDirectory::new("app-replay-cancel")?;
    let mut cx = crate::test_support::test_context();
    crate::storage::tests::install_temporary(&mut cx, directory.path())?;
    let (window, view) = open_test_window(&mut cx)?;
    show_replay(&mut cx, &view, shared_replay(&recording)?)?;
    view.update(&mut cx, |view, cx| {
        let pending =
            PendingLoad::start_with(directory.path().join("pending.dem"), cx, |_, _, _, _, _| {
                Err(FailureReason::Panic(
                    "a canceled load reached its end".into(),
                ))
            });
        view.begin_load(pending, cx);
    });
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let position = bounds(&mut visual, "cancel-load")?.center();
    cx.update_window(window, |_, window, app| {
        for input in [
            PlatformInput::MouseDown(gpui::MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            PlatformInput::MouseUp(gpui::MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
        ] {
            window.dispatch_event(input, app);
        }
    })?;
    cx.run_until_parked();
    cx.refresh()?;
    cx.read(|app| {
        let view = view.read(app);
        assert!(view.pending.is_none(), "the load is still pending");
        assert!(view.failure.is_none(), "the canceled load finished");
        assert_eq!(
            view.opened.as_ref().map(|opened| opened.path.as_path()),
            Some(recording.path.as_path())
        );
    });
    assert!(visual.debug_bounds("cancel-load").is_none());
    bounds(&mut visual, "replay-play-pause")?;
    assert_no_saved_openings(&mut cx)?;
    cx.quit();
    Ok(())
}

#[test]
fn a_replay_that_finishes_loading_after_a_library_request_is_shown() -> TestResult {
    let Some(replay) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let (_, view) = open_test_window(&mut cx)?;
    view.update(&mut cx, |view, cx| {
        view.load_path(replay.path.clone(), cx);
        view.switch_between_library_and_replay(cx);
    });
    cx.run_until_parked();
    cx.refresh()?;
    cx.read(|app| {
        let view = view.read(app);
        assert!(view.opened.is_some() && !view.is_library_open);
        assert!(
            view.dashboard.is_some(),
            "the finished load draws its replay"
        );
    });
    Ok(())
}

#[test]
fn choosing_replays_again_switches_between_the_library_and_the_open_replay() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    show_replay(&mut cx, &view, shared_replay(&recording)?)?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for is_library_drawn in [true, false, true] {
        view.update(&mut cx, ReplayView::switch_between_library_and_replay);
        cx.refresh()?;
        assert_eq!(
            visual.debug_bounds("replay-drop-zone").is_some(),
            is_library_drawn
        );
        assert_eq!(
            visual.debug_bounds("replay-play-pause").is_some(),
            !is_library_drawn
        );
    }
    Ok(())
}

#[test]
fn a_newer_selection_supersedes_earlier_replay_loads() -> TestResult {
    let directory = TemporaryDirectory::new("app-replay-replace")?;
    let latest = directory.path().join("latest.dem");
    write_replay_header(&latest, supported_game_version()?)?;
    let mut cx = crate::test_support::test_context();
    crate::storage::tests::install_temporary(&mut cx, directory.path())?;
    let (_, view) = open_test_window(&mut cx)?;

    view.update(&mut cx, |view, cx| {
        view.load_path(directory.path().join("active.dem"), cx);
        view.load_path(directory.path().join("obsolete.dem"), cx);
        view.load_path(latest.clone(), cx);
        assert!(
            view.pending
                .as_ref()
                .is_some_and(|load| { load.path == latest && load.stage.progress() == Some(0.) })
        );
        assert!(view.opened.is_none());
    });
    cx.run_until_parked();

    cx.read(|app| {
        let view = view.read(app);
        assert!(view.pending.is_none());
        assert!(
            view.opened.is_none()
                && view
                    .failure
                    .as_ref()
                    .is_some_and(|failed| failed.path == latest
                        && matches!(failed.reason, FailureReason::Analysis(_)))
        );
    });
    assert_no_saved_openings(&mut cx)?;
    cx.quit();
    Ok(())
}

#[test]
fn closing_the_window_releases_a_view_with_pending_work() -> TestResult {
    let directory = TemporaryDirectory::new("app-replay-close")?;
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    let weak_view = view.downgrade();
    view.update(&mut cx, |view, cx| {
        view.load_path(directory.path().join("pending.dem"), cx);
        view.choose_replay(cx);
    });
    drop(view);
    cx.update_window(window, |_, window, _| window.remove_window())?;
    cx.simulate_path_prompt_response(|_| Some(vec![directory.path().join("closed.dem")]));
    cx.run_until_parked();

    assert!(weak_view.upgrade().is_none());
    Ok(())
}

#[test]
fn a_second_replay_replaces_the_dashboard_of_the_first() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let Some(first) = corpus.regression_demo()? else {
        return Ok(());
    };
    let Some(second) = corpus
        .present_demos(DemoSelection::Tracked)?
        .into_iter()
        .min_by_key(|demo| demo.manifest_entry.size_bytes)
        .filter(|demo| demo.path != first.path)
    else {
        return Ok(());
    };
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    cx.simulate_window_resize(window, size(px(1480.0), px(2000.0)));
    select_path(&mut cx, &view, Some(first.path.clone()));
    select_path(&mut cx, &view, Some(second.path.clone()));
    cx.refresh()?;
    let (dashboard, victory) = cx.read(|app| -> TestResult<_> {
        let view = view.read(app);
        let opened = view.opened.as_ref().ok_or("no replay")?;
        assert_eq!(opened.path, second.path);
        assert_eq!(opened.replay.match_id, Some(second.manifest_entry.match_id));
        Ok((
            view.dashboard.clone().ok_or("no dashboard")?,
            opened.replay.time.victory,
        ))
    })?;
    assert_eq!(cx.read(|app| dashboard.read(app).displayed_tick()), victory);
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(visual.debug_bounds("replay-tabs").is_some());
    assert!(visual.debug_bounds("replay-playback-card").is_some());
    Ok(())
}

fn assert_no_saved_openings(cx: &mut TestAppContext) -> TestResult {
    crate::storage::tests::flush(cx)?;
    let observations = cx.read(|app| {
        crate::storage::request(app, "test", |db, profile| {
            let usage = crate::database::history::usage(&mut db.connection, profile)?;
            Ok((usage.view_count, usage.match_count))
        })
    });
    assert_eq!(gpui::block_on(observations)?, (0, 0));
    Ok(())
}
