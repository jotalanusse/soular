use std::collections::BTreeMap;

pub(crate) fn exactly_one<Candidate>(
    candidates: impl IntoIterator<Item = Candidate>,
) -> Result<Candidate, usize> {
    let mut candidates = candidates.into_iter();
    match (candidates.next(), candidates.next()) {
        (Some(candidate), None) => Ok(candidate),
        (None, _) => Err(0),
        (Some(_), Some(_)) => Err(2 + candidates.count()),
    }
}

pub(crate) fn highest_scored<Candidate>(
    scored: impl IntoIterator<Item = (usize, Candidate)>,
) -> Vec<Candidate> {
    let mut by_score: BTreeMap<usize, Vec<Candidate>> = BTreeMap::new();
    for (score, candidate) in scored {
        by_score.entry(score).or_default().push(candidate);
    }
    by_score
        .pop_last()
        .map_or_default(|(_, candidates)| candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_counts_the_candidates_when_there_is_not_one() {
        assert_eq!(exactly_one(Vec::<u32>::new()), Err(0));
        assert_eq!(exactly_one([7]), Ok(7));
        assert_eq!(exactly_one([7, 8]), Err(2));
        assert_eq!(exactly_one([7, 8, 9]), Err(3));
    }

    #[test]
    fn the_highest_score_wins_and_keeps_the_order_given() {
        assert_eq!(
            highest_scored([(1, 'a'), (3, 'b'), (2, 'c'), (3, 'd')]),
            ['b', 'd']
        );
        assert_eq!(
            highest_scored(Vec::<(usize, char)>::new()),
            Vec::<char>::new()
        );
    }
}
