use std::fmt::{self, Display, Formatter};

use chrono::{DateTime, Datelike as _, Months, TimeDelta, Utc};

const MONTHS_PER_YEAR: u32 = 12;

#[derive(Debug)]
pub(crate) struct RelativeTime {
    quantity: i64,
    unit: &'static str,
    pub(crate) changes_at: Option<DateTime<Utc>>,
}

impl RelativeTime {
    pub(crate) fn at(millis: i64, now: DateTime<Utc>) -> Option<Self> {
        let start = DateTime::from_timestamp_millis(millis)?;
        let elapsed = now - start;
        let (quantity, unit, changes_at) = if elapsed < TimeDelta::hours(1) {
            let minutes = elapsed.num_minutes().max(0);
            (
                minutes,
                "minute",
                start.checked_add_signed(TimeDelta::minutes(minutes + 1)),
            )
        } else if elapsed < TimeDelta::days(1) {
            let hours = elapsed.num_hours();
            (
                hours,
                "hour",
                start.checked_add_signed(TimeDelta::hours(hours + 1)),
            )
        } else {
            let months = whole_months(start, now)?;
            if months >= MONTHS_PER_YEAR {
                let years = months / MONTHS_PER_YEAR;
                let next = Months::new((years + 1) * MONTHS_PER_YEAR);
                (i64::from(years), "year", start.checked_add_months(next))
            } else if months > 0 {
                let next = Months::new(months + 1);
                (i64::from(months), "month", start.checked_add_months(next))
            } else {
                let days = elapsed.num_days();
                (
                    days,
                    "day",
                    start.checked_add_signed(TimeDelta::days(days + 1)),
                )
            }
        };
        Some(Self {
            quantity,
            unit,
            changes_at,
        })
    }
}

impl Display for RelativeTime {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.quantity {
            0 => f.write_str("just now"),
            1 => write!(f, "1 {} ago", self.unit),
            quantity => write!(f, "{quantity} {}s ago", self.unit),
        }
    }
}

fn whole_months(start: DateTime<Utc>, now: DateTime<Utc>) -> Option<u32> {
    let years = u32::try_from(now.year() - start.year()).ok()?;
    let months = years * MONTHS_PER_YEAR + now.month0() - start.month0();
    let anniversary = start.checked_add_months(Months::new(months))?;
    Some(months - u32::from(anniversary > now))
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeDelta, Utc};

    use super::RelativeTime;

    fn utc(value: &str) -> DateTime<Utc> {
        value.parse().unwrap()
    }

    #[test]
    fn ages_change_at_the_exact_elapsed_minute_hour_and_day() {
        let start = utc("2026-12-31T23:59:45.125Z");
        for (seconds, expected, next) in [
            (-5, "just now", 60),
            (0, "just now", 60),
            (60, "1 minute ago", 120),
            (120, "2 minutes ago", 180),
            (3_540, "59 minutes ago", 3_600),
            (3_600, "1 hour ago", 7_200),
            (82_800, "23 hours ago", 86_400),
            (86_400, "1 day ago", 172_800),
            (172_800, "2 days ago", 259_200),
        ] {
            let boundary = start + TimeDelta::seconds(next);
            for now in [
                start + TimeDelta::seconds(seconds),
                boundary - TimeDelta::milliseconds(1),
            ] {
                let age = RelativeTime::at(start.timestamp_millis(), now).unwrap();
                assert_eq!(age.to_string(), expected, "{now}");
                assert_eq!(age.changes_at, Some(boundary));
            }
        }
    }

    #[test]
    fn month_and_year_boundaries_stay_anchored_to_the_original_day() {
        for (start, boundary, before, after, next) in [
            (
                "2024-01-31T01:00:00Z",
                "2024-02-29T01:00:00Z",
                "28 days ago",
                "1 month ago",
                "2024-03-31T01:00:00Z",
            ),
            (
                "2024-01-31T01:00:00Z",
                "2024-03-31T01:00:00Z",
                "1 month ago",
                "2 months ago",
                "2024-04-30T01:00:00Z",
            ),
            (
                "2024-02-29T01:00:00Z",
                "2025-02-28T01:00:00Z",
                "11 months ago",
                "1 year ago",
                "2026-02-28T01:00:00Z",
            ),
            (
                "2024-02-29T01:00:00Z",
                "2028-02-29T01:00:00Z",
                "3 years ago",
                "4 years ago",
                "2029-02-28T01:00:00Z",
            ),
        ] {
            let start = utc(start).timestamp_millis();
            let boundary = utc(boundary);
            let previous = RelativeTime::at(start, boundary - TimeDelta::milliseconds(1)).unwrap();
            assert_eq!(previous.to_string(), before);
            assert_eq!(previous.changes_at, Some(boundary));
            let current = RelativeTime::at(start, boundary).unwrap();
            assert_eq!(current.to_string(), after);
            assert_eq!(current.changes_at, Some(utc(next)));
        }
    }
}
