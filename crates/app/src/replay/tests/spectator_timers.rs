use gpui::{VisualTestContext, px, size};
use soular_analysis::{GameTick, MatchId};
use soular_corpus::Corpus;
use soular_test_support::TestResult;

use super::{open_test_window, shared_replay, show_replay};

#[test]
fn lineup_seeks_show_the_published_timer_across_deadline_changes_pauses_and_returns() -> TestResult
{
    let corpus = Corpus::open_workspace()?;
    let cases = [
        (
            109_177_814,
            [
                (144_303, 3, 14),
                (144_302, 3, 34),
                (141_345, 3, 80),
                (81_345, 10, 36),
                (82_781, 10, 36),
            ]
            .as_slice(),
        ),
        (139_906_674, &[(181_806, 1, 90), (187_562, 1, 0)]),
    ];
    for (id, samples) in cases {
        let Some(replay) = corpus.selected_demo(MatchId(id))? else {
            continue;
        };
        let mut cx = crate::test_support::test_context();
        let (window, view) = open_test_window(&mut cx)?;
        cx.simulate_window_resize(window, size(px(1480.), px(2000.)));
        show_replay(&mut cx, &view, shared_replay(&replay)?)?;
        let dashboard = cx
            .read(|app| view.read(app).dashboard.clone())
            .ok_or("no dashboard")?;
        let mut visual = VisualTestContext::from_window(window, &cx);
        for &(tick, slot, seconds) in samples {
            dashboard.update(&mut cx, |view, cx| view.pin_tick(GameTick(tick), cx));
            cx.refresh()?;
            super::lineup::check_dead_lineup_player(&mut visual, slot, seconds)
                .map_err(|error| format!("match {id}, tick {tick}: {error}"))?;
        }
    }
    Ok(())
}
