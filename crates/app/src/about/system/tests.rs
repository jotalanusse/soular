use std::collections::BTreeMap;

use super::installed_memory;
use crate::diagnostics::{GIBIBYTE, MemoryModule};

#[test]
fn installed_memory_counts_copies_and_names_a_missing_model() {
    let dimm = MemoryModule {
        bytes: Some(16 * GIBIBYTE),
        model: Some("Vendor DDR5-6000".into()),
    };
    let unnamed = MemoryModule {
        bytes: Some(8 * GIBIBYTE + GIBIBYTE / 2),
        model: None,
    };
    let unsized_module = MemoryModule {
        bytes: None,
        model: Some("Acme DIMM-42".into()),
    };
    let groups = BTreeMap::from([(&unnamed, 1), (&dimm, 2), (&unsized_module, 1)]);
    assert_eq!(
        installed_memory(&groups),
        "8.5 GiB Model unavailable\nAcme DIMM-42\n2 × 16.0 GiB Vendor DDR5-6000"
    );
    assert_eq!(installed_memory(&BTreeMap::new()), crate::format::MISSING);
}

#[test]
fn collecting_diagnostics_preserves_system_rows_and_report_position()
-> soular_test_support::TestResult {
    use crate::about::AboutPage;
    use crate::diagnostics::{SystemInfo, performance::PerformanceSampler};
    use crate::replay::ReplayView;
    use crate::test_support::{bounds, open_window, test_context};
    use gpui::{AppContext as _, VisualTestContext, px, size};
    use gpui_kit::base::test_support::texts;

    let mut cx = test_context();
    let (window, about) = open_window(&mut cx, |window, app| {
        let replay = app.new(|_| ReplayView::default());
        let sampler = app.new(|cx| PerformanceSampler::new(replay.downgrade(), cx));
        app.new(|cx| AboutPage::new(replay, sampler, window, cx))
    })?;
    cx.simulate_window_resize(window, size(px(1920.), px(1100.)));
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let before = bounds(&mut visual, "create-report")?;
    let last = bounds(&mut visual, "about-row-Installed memory modules")?;
    let placeholders = |visual: &mut VisualTestContext| {
        visual.update(|window, _| {
            texts(window)
                .iter()
                .filter(|text| text.text() == "…")
                .count()
        })
    };
    assert_eq!(placeholders(&mut visual), super::rows(None).len());
    about.update(&mut cx, |page, cx| {
        page.show_system(SystemInfo::sample());
        cx.notify();
    });
    cx.refresh()?;
    assert_eq!(placeholders(&mut visual), 0);
    assert_eq!(
        bounds(&mut visual, "about-row-Installed memory modules")?,
        last
    );
    assert_eq!(bounds(&mut visual, "create-report")?, before);
    cx.quit();
    Ok(())
}
