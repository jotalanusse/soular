mod bytes;
mod kv3;
mod localization;
mod package;
mod resource;

pub use localization::{english_hero_names, english_localization};
pub use package::{PackageDirectory, PackageMember};
pub use resource::{decode_resource_data, decode_vdata, external_references, panorama_style};

pub const ABILITIES_RESOURCE_PATH: &str = "scripts/abilities.vdata_c";
pub const HEROES_RESOURCE_PATH: &str = "scripts/heroes.vdata_c";
/// The `EHeroDevelopmentState` of a hero the game offers to players.
pub const RELEASED_HERO_STATE: &str = "EHeroDevState_Release";

pub const GAMEPLAY_RESOURCE_PATHS: &[&str] = &[
    ABILITIES_RESOURCE_PATH,
    "scripts/accolades.vdata_c",
    "scripts/generic_data.vdata_c",
    HEROES_RESOURCE_PATH,
    "scripts/misc.vdata_c",
    "scripts/modifiers.vdata_c",
    "scripts/npc_units.vdata_c",
    "scripts/ranked_seasons.vdata_c",
    "scripts/scale_functions.vdata_c",
    "stats/tracked_stats_match.vdata_c",
    "stats/tracked_stats_player.vdata_c",
    "stats/tracked_stats_team.vdata_c",
];

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("expected binary KV3 version 5 and generic format")]
    UnsupportedKv3Format,
    #[error("package member {0} is missing")]
    MissingMember(String),
    #[error("package member {0} occurs more than once")]
    DuplicateMember(String),
    #[error("package member has CRC-32 {actual:08x}, expected {expected:08x}")]
    Checksum { expected: u32, actual: u32 },
    #[error("cannot read package member")]
    Read(#[from] std::io::Error),
}
