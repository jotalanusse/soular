use std::collections::BTreeSet;

use serde::Deserialize;
use soular_ids::Sha256;

use super::NativeFieldPathError;

pub(super) use soular_definitions::NativeFieldPathRole as Role;

pub(super) use crate::source_family::fingerprint;

const SOURCE: &str = include_str!("../../data/field-path-source-family.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Family {
    source_sha256: Sha256,
    pub(super) max_depth: usize,
    functions: Vec<Function>,
    pub(super) decoders: Vec<Sha256>,
    pub(super) decoder_callees: Vec<Vec<Role>>,
}

impl Family {
    pub(super) fn read() -> Result<Self, NativeFieldPathError> {
        let family: Self = serde_json::from_str(SOURCE)?;
        family.validate()?;
        Ok(family)
    }

    fn validate(&self) -> Result<(), NativeFieldPathError> {
        let roles: BTreeSet<_> = self
            .functions
            .iter()
            .map(|function| function.role)
            .collect();
        let fingerprints: BTreeSet<_> = self
            .functions
            .iter()
            .map(|function| function.sha256)
            .collect();
        if roles != Role::ALL.into_iter().collect()
            || fingerprints.len() != self.functions.len()
            || self.max_depth == 0
            || self.decoders.len() != super::OPERATION_COUNT
            || self.decoder_callees.len() != super::OPERATION_COUNT
        {
            return Err(NativeFieldPathError::InvalidFamily);
        }
        Ok(())
    }

    pub(super) fn role(&self, sha256: Sha256) -> Option<Role> {
        self.functions
            .iter()
            .find(|function| function.sha256 == sha256)
            .map(|function| function.role)
    }

    pub(super) fn source_sha256(&self) -> Sha256 {
        self.source_sha256
    }

    pub(super) fn sha256() -> Sha256 {
        Sha256::from_content(SOURCE.as_bytes())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Function {
    role: Role,
    sha256: Sha256,
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn a_function_fingerprint_cannot_identify_two_roles() -> TestResult {
        let mut family = Family::read()?;
        let writer = family
            .functions
            .iter()
            .find(|function| function.role == Role::Writer)
            .ok_or("missing writer")?;
        family.functions.push(Function {
            role: Role::Reader,
            sha256: writer.sha256,
        });
        assert!(matches!(
            family.validate(),
            Err(NativeFieldPathError::InvalidFamily)
        ));
        Ok(())
    }

    #[test]
    fn extra_function_shapes_cannot_replace_a_missing_role() -> TestResult {
        let mut family = Family::read()?;
        family
            .functions
            .retain(|function| function.role != Role::Reader);
        assert!(matches!(
            family.validate(),
            Err(NativeFieldPathError::InvalidFamily)
        ));
        Ok(())
    }
}
