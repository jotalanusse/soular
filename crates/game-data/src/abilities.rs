#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbilityKind<'source>(pub(crate) &'source str);

impl<'source> AbilityKind<'source> {
    pub fn source_name(self) -> &'source str {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemTier<'source>(pub(crate) &'source str);

impl<'source> ItemTier<'source> {
    pub fn level(self) -> Option<u8> {
        self.0.strip_prefix("EModTier_")?.parse().ok()
    }

    pub fn source_name(self) -> &'source str {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SingleStatScaling<'source> {
    pub stat: Option<&'source str>,
    pub coefficients: ScaleCoefficients,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScaleCoefficients {
    pub normal: Option<f64>,
    pub street_brawl: Option<f64>,
}
