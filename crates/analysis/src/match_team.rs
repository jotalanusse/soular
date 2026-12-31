use crate::Team;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatchTeam {
    Amber,
    Sapphire,
}

impl MatchTeam {
    pub const ALL: [Self; 2] = [Self::Amber, Self::Sapphire];

    pub const fn team(self) -> Team {
        match self {
            Self::Amber => Team(2),
            Self::Sapphire => Team(3),
        }
    }

    pub fn from_team(team: Team) -> Option<Self> {
        Self::ALL.into_iter().find(|side| side.team() == team)
    }

    /// The position of the team in [`Self::ALL`].
    pub const fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub const fn opponent(self) -> Self {
        match self {
            Self::Amber => Self::Sapphire,
            Self::Sapphire => Self::Amber,
        }
    }
}
