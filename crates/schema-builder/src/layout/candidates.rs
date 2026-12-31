use std::collections::BTreeMap;
use std::fmt::Debug;

use soular_ids::Sha256;

use crate::error::{Layout, LayoutCandidateEvidence, SchemaBuilderError};

pub(crate) fn equivalent<Candidate, Interpretation: PartialEq + Debug>(
    candidates: Vec<(Candidate, Interpretation)>,
    layout: Layout,
    offsets: impl Fn(&Candidate) -> BTreeMap<&'static str, usize>,
    element_count: impl Fn(&Interpretation) -> usize,
) -> Result<Candidate, SchemaBuilderError> {
    let Some((_, first)) = candidates.first() else {
        return Err(SchemaBuilderError::LayoutNotFound {
            layout,
            candidate_count: 0,
        });
    };
    if candidates
        .iter()
        .any(|(_, interpretation)| interpretation != first)
    {
        return Err(SchemaBuilderError::ConflictingLayouts {
            layout,
            candidates: candidates
                .iter()
                .map(|(candidate, interpretation)| LayoutCandidateEvidence {
                    offsets_bytes: offsets(candidate),
                    observed_element_count: element_count(interpretation),
                    interpretation_sha256: Sha256::from_content(
                        format!("{interpretation:?}").as_bytes(),
                    ),
                })
                .collect(),
        });
    }
    candidates
        .into_iter()
        .next()
        .map(|(candidate, _)| candidate)
        .ok_or(SchemaBuilderError::LayoutNotFound {
            layout,
            candidate_count: 0,
        })
}
