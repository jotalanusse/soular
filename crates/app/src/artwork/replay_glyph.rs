use soular_analysis::MatchTeam;

macro_rules! replay_glyphs {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum ReplayGlyph {
            $($variant),+
        }

        impl ReplayGlyph {
            pub(super) const ALL: &[Self] = &[$(Self::$variant),+];

            pub(crate) const fn path(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("replay-icons/", $name, ".svg")),+
                }
            }

            pub(crate) const fn bytes(self) -> &'static [u8] {
                match self {
                    $(Self::$variant => include_bytes!(concat!("../../assets/replay-icons/", $name, ".svg"))),+
                }
            }
        }
    };
}

replay_glyphs!(
    Guardian => "guardian",
    Walker => "walker",
    BaseGuardian => "base-guardian",
    Shrine => "shrine",
    HiddenKing => "hidden-king",
    Archmother => "archmother",
    Rift => "rift",
    MidBoss => "rejuvenator",
    RejuvenatorCrystal => "rejuvenator-crystal",
    Shop => "shop",
    WeakCamp => "camp-1",
    MediumCamp => "camp-2",
    StrongCamp => "camp-3",
    SinnersSacrifice => "sinners-sacrifice",
    Souls => "souls",
    SoulUrn => "soul-urn",
);

impl ReplayGlyph {
    pub(crate) const fn patron(team: MatchTeam) -> Self {
        match team {
            MatchTeam::Amber => Self::HiddenKing,
            MatchTeam::Sapphire => Self::Archmother,
        }
    }
}
