use gpui_kit::AppContext as _;

use super::*;

#[test]
fn samples_and_events_expire_after_ten_minutes_but_the_session_peak_survives() {
    let start = Instant::now();
    let mut history = History::default();
    let sample = |at, ram| Sample {
        at,
        ram: Some(ram),
        cpu: None,
        frames: None,
        gpu: None,
        is_segment_start: false,
    };
    history.events.push_back(start);
    history.record(sample(start, 900));
    history.record(sample(start + SAMPLE_INTERVAL, 300));
    assert!(!history.samples[1].is_segment_start);
    history.record(sample(start + Duration::from_mins(10), 200));
    assert_eq!(history.samples.len(), 3);
    assert_eq!(history.events.front(), Some(&start));
    assert!(history.samples[2].is_segment_start);
    history.record(sample(
        start + Duration::from_mins(10) + SAMPLE_INTERVAL,
        100,
    ));
    assert_eq!(history.samples.len(), 3);
    assert!(history.events.is_empty());
    assert!(history.samples[1].is_segment_start);
    assert_eq!(history.peak_ram, Some(900));
}

#[test]
fn process_samples_have_memory_and_cpu_after_the_first_interval() {
    let mut cx = gpui::TestAppContext::single();
    let replay = cx.new(|_| ReplayView::default());
    let sampler = cx.new(|cx| PerformanceSampler::new(replay.downgrade(), cx));
    cx.run_until_parked();
    let latest = |cx: &gpui::TestAppContext| {
        sampler.read_with(cx, |sampler, _| *sampler.history.samples.back().unwrap())
    };
    assert!(latest(&cx).cpu.is_none());
    cx.executor().advance_clock(SAMPLE_INTERVAL);
    cx.run_until_parked();
    let before = latest(&cx);
    assert!(before.ram.is_some_and(|bytes| bytes > 0));
    assert!(before.cpu.is_some_and(|cpu| (0. ..=100.).contains(&cpu)));
}

#[test]
fn each_range_includes_the_left_edge_and_keeps_older_data_for_wider_ranges() {
    let start = Instant::now();
    let mut history = History::default();
    for second in 0..=600 {
        let at = start + Duration::from_secs(second);
        history.events.push_back(at);
        history.record(Sample {
            at,
            ram: Some(second),
            cpu: None,
            frames: (second == 300).then_some(Frames::default()),
            gpu: None,
            is_segment_start: false,
        });
    }
    for (minutes, first) in [(1, 540), (5, 300), (10, 0)] {
        let duration = Duration::from_mins(minutes);
        let oldest = start + Duration::from_secs(first);
        assert_eq!(history.samples_in(duration).next().unwrap().at, oldest);
        assert_eq!(history.events_in(duration).next(), Some(oldest));
        assert_eq!(
            history.sample_at_age(duration, duration).unwrap().at,
            oldest
        );
        assert!(
            history
                .sample_at_age(duration + SAMPLE_INTERVAL, duration)
                .is_none()
        );
        assert_eq!(
            history.last_playback_sample(duration).is_some(),
            minutes >= 5
        );
    }
}

#[test]
fn inspection_never_snaps_to_a_sample_before_the_visible_range() {
    let end = Instant::now();
    let mut history = History::sample(end).unwrap();
    let duration = Duration::from_mins(1);
    let first = history.first_index(duration);
    history.samples[first].at -= Duration::from_millis(100);
    assert!(history.sample_at_age(duration, duration).is_none());
    assert_eq!(
        history
            .sample_at_age(Duration::from_secs(59), duration)
            .unwrap()
            .at,
        history.samples[first + 1].at
    );
}

#[test]
fn inspecting_the_history_finds_real_samples_and_skips_gaps() {
    let start = Instant::now();
    let mut history = History::default();
    assert!(
        history
            .sample_at_age(Duration::ZERO, HISTORY_RETENTION)
            .is_none()
    );
    for second in [0, 1, 8, 9] {
        history.record(Sample {
            at: start + Duration::from_secs(second),
            ram: Some(second),
            cpu: None,
            frames: None,
            gpu: None,
            is_segment_start: false,
        });
    }
    let ram = |ms| {
        history
            .sample_at_age(Duration::from_millis(ms), HISTORY_RETENTION)
            .and_then(|s| s.ram)
    };
    assert_eq!(ram(0), Some(9));
    assert_eq!(ram(499), Some(9));
    assert_eq!(ram(501), Some(8));
    assert_eq!(ram(4_000), None);
    assert_eq!(ram(8_000), Some(1));
    assert_eq!(ram(9_000), Some(0));
    assert_eq!(ram(10_000), None);
    let boundary = start + HISTORY_RETENTION + SAMPLE_INTERVAL;
    history.prune(boundary);
    assert_eq!(
        history
            .sample_at_age(Duration::from_secs(8), HISTORY_RETENTION)
            .unwrap()
            .ram,
        Some(1)
    );
    history.prune(boundary + Duration::from_nanos(1));
    assert!(
        history
            .sample_at_age(Duration::from_secs(8), HISTORY_RETENTION)
            .is_none()
    );
}
