use std::cell::Cell;

use chrono::{DateTime, Utc};
use gpui_kit::{App, Context, Task};

use super::Library;
use crate::format::{MISSING, RelativeTime};

#[derive(Default)]
pub(super) struct RelativeDates {
    now: DateTime<Utc>,
    next: Cell<Option<DateTime<Utc>>>,
    wake: Option<(DateTime<Utc>, Task<()>)>,
}

impl RelativeDates {
    pub(super) fn begin(&mut self, cx: &App) {
        self.now = cx
            .background_executor()
            .scheduler_executor()
            .scheduler()
            .clock()
            .utc_now();
        self.next.set(None);
    }

    pub(super) fn ago(&self, millis: Option<i64>) -> String {
        let Some(age) = millis.and_then(|time| RelativeTime::at(time, self.now)) else {
            return MISSING.to_owned();
        };
        if let Some(change) = age.changes_at
            && self.next.get().is_none_or(|next| change < next)
        {
            self.next.set(Some(change));
        }
        age.to_string()
    }

    pub(super) fn schedule(&mut self, cx: &Context<Library>) {
        let next = self.next.get();
        if self.wake.as_ref().map(|(deadline, _)| *deadline) == next {
            return;
        }
        self.wake = next.map(|deadline| {
            let delay = (deadline - self.now).to_std().unwrap_or_default();
            let timer = cx.background_executor().timer(delay);
            let task = cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |view, cx| {
                    view.dates.wake = None;
                    cx.notify();
                });
            });
            (deadline, task)
        });
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeDelta};

    use super::{MISSING, RelativeDates};

    #[test]
    fn missing_or_invalid_dates_have_no_refresh_deadline() {
        let dates = RelativeDates::default();
        for millis in [None, Some(i64::MAX), Some(i64::MIN)] {
            assert_eq!(dates.ago(millis), MISSING);
        }
        assert_eq!(dates.next.get(), None);
    }

    #[test]
    fn only_the_earliest_change_on_the_current_page_needs_a_timer() {
        let cx = crate::test_support::test_context();
        let now = DateTime::from_timestamp_millis(1_800_000_000_000).unwrap();
        cx.executor()
            .scheduler_executor()
            .scheduler()
            .as_test()
            .unwrap()
            .clock()
            .set_utc_now(now);
        let mut dates = RelativeDates::default();
        cx.read(|app| dates.begin(app));
        let age = |seconds| Some((now - TimeDelta::seconds(seconds)).timestamp_millis());
        assert_eq!(dates.ago(age(120)), "2 minutes ago");
        assert_eq!(dates.ago(age(59)), "just now");
        assert_eq!(dates.ago(age(3_600)), "1 hour ago");
        assert_eq!(dates.next.get(), Some(now + TimeDelta::seconds(1)));
        cx.read(|app| dates.begin(app));
        assert_eq!(dates.ago(age(3_600)), "1 hour ago");
        assert_eq!(dates.next.get(), Some(now + TimeDelta::hours(1)));
        dates.clear();
        assert_eq!(dates.next.get(), None);
        cx.quit();
    }
}
