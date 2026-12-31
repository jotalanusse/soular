/// How many of our values may differ from Valve's, and by how much each may fall short of or
/// exceed it.
#[derive(Debug, Clone, Copy)]
pub struct Allowance {
    pub differing_count: usize,
    pub max_shortfall: u64,
    pub max_excess: u64,
}

impl Allowance {
    /// The failure, listing every difference, when more than `differing_count` values differ
    /// from Valve's or one lies outside the allowed shortfall and excess; `None` otherwise.
    /// Each comparison is a case, our value and Valve's.
    pub fn differences_beyond(
        self,
        check: &str,
        comparisons: impl IntoIterator<Item = (String, Option<u64>, u64)>,
    ) -> Option<String> {
        let mut differences = Vec::new();
        let mut outside = Vec::new();
        for (case, ours, valve) in comparisons {
            let Some(ours) = ours else {
                outside.push(format!("{case}: no value, Valve {valve}"));
                continue;
            };
            if ours == valve {
                continue;
            }
            let line = format!("{case}: ours {ours}, Valve {valve}");
            if valve.saturating_sub(ours) > self.max_shortfall
                || ours.saturating_sub(valve) > self.max_excess
            {
                outside.push(line.clone());
            }
            differences.push(line);
        }
        (!outside.is_empty() || differences.len() > self.differing_count).then(|| {
            format!(
                "{check}: {} differences, {} allowed; outside the measured range: {outside:#?}; all: {differences:#?}",
                differences.len(),
                self.differing_count,
            )
        })
    }
}
