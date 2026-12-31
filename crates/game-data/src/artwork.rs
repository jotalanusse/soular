pub(crate) mod release;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use soular_ids::{DepotManifestId, GameVersion, HeroId, Lane, Sha256};

/// The engine's unit convention: one world unit is one inch. The game files give some
/// lengths in metres (`m_flKothRadius`) and positions in world units.
pub const METERS_PER_WORLD_UNIT: f64 = 0.0254;

#[derive(Debug)]
pub struct ArtworkManifest {
    pub game_version: GameVersion,
    pub content_manifest_id: DepotManifestId,
    pub assets: BTreeMap<String, ArtworkFile>,
    pub hero_art: BTreeMap<HeroId, BTreeMap<HeroArt, String>>,
    pub replay_maps: BTreeMap<GameVersion, ReplayMapArtwork>,
    pub shop_items: BTreeMap<GameVersion, BTreeMap<String, ShopItemArtwork>>,
    pub signature_abilities: BTreeMap<GameVersion, HeroAbilityArtwork>,
}

impl ArtworkManifest {
    pub fn validate_builds(&self, builds: &BTreeSet<GameVersion>) -> Result<(), String> {
        if !builds.contains(&self.game_version) {
            return Err(format!(
                "general artwork build {} is outside release coverage",
                self.game_version
            ));
        }
        for (name, present) in [
            (
                "replay map",
                self.replay_maps.keys().copied().collect::<BTreeSet<_>>(),
            ),
            ("shop items", self.shop_items.keys().copied().collect()),
            (
                "signature abilities",
                self.signature_abilities.keys().copied().collect(),
            ),
        ] {
            if let Some(missing) = builds.difference(&present).next() {
                return Err(format!(
                    "build coverage: missing {name} for build {missing}"
                ));
            }
            if let Some(extra) = present.difference(builds).next() {
                return Err(format!(
                    "build coverage: unexpected {name} for build {extra}"
                ));
            }
        }
        Ok(())
    }

    pub fn validate_links(&self) -> Result<(), String> {
        for (hero, roles) in &self.hero_art {
            for (role, key) in roles {
                if !self.assets.contains_key(key) {
                    return Err(format!("hero {hero} {role:?} has no bundled asset {key}"));
                }
            }
        }
        for (build, map) in &self.replay_maps {
            for key in map.asset_keys() {
                if !self.assets.contains_key(key) {
                    return Err(format!("replay map {build} has no bundled asset {key}"));
                }
            }
        }
        for (build, items) in &self.shop_items {
            for (name, item) in items {
                let key = &item.icon;
                if !self.assets.contains_key(key) {
                    return Err(format!(
                        "item {name} in build {build} has no bundled asset {key}"
                    ));
                }
            }
        }
        for (build, heroes) in &self.signature_abilities {
            for ability in heroes.values().flatten().flatten() {
                if let Some(key) = &ability.icon
                    && !self.assets.contains_key(key)
                {
                    return Err(format!(
                        "ability {} in build {build} has no bundled asset {key}",
                        ability.definition
                    ));
                }
            }
        }
        Ok(())
    }
}
pub type HeroAbilityArtwork = BTreeMap<HeroId, [Option<SignatureAbilityArtwork>; 4]>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureAbilityArtwork {
    pub definition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_english: Option<String>,
    pub icon: Option<String>,
    pub has_cooldown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShopItemArtwork {
    pub icon: String,
    pub name_english: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtworkFormat {
    Png,
    Svg,
    Jpg,
    Gif,
    Webp,
}

impl ArtworkFormat {
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension {
            "png" => Some(Self::Png),
            "svg" => Some(Self::Svg),
            "jpg" => Some(Self::Jpg),
            "gif" => Some(Self::Gif),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }

    pub fn matches_bytes(self, bytes: &[u8]) -> bool {
        match self {
            Self::Png => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            Self::Svg => std::str::from_utf8(bytes).is_ok_and(|text| text.contains("<svg")),
            Self::Jpg => bytes.starts_with(b"\xff\xd8\xff"),
            Self::Gif => bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a"),
            Self::Webp => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Jpg => "jpg",
            Self::Gif => "gif",
            Self::Webp => "webp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtworkFile {
    pub format: ArtworkFormat,
    pub sha256: Sha256,
    pub source_path: String,
    pub source_sha256: Sha256,
}

impl ArtworkFile {
    pub fn extension(&self) -> &'static str {
        self.format.extension()
    }

    pub fn path(&self, workspace: &std::path::Path) -> std::path::PathBuf {
        let directory = soular_store::Stores::in_workspace(workspace).desktop_artwork();
        directory
            .join("images")
            .join(format!("image.{}", self.extension()))
            .join(self.sha256.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReplayMapArtwork {
    pub map_name: String,
    pub surface: String,
    pub shop_tunnels: String,
    pub rat_tunnels: String,
    pub bounds_units: [[f64; 2]; 2],
    pub shrine_positions_units: Vec<[f64; 3]>,
    pub lane_colors: BTreeMap<Lane, [u8; 3]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lane_names: BTreeMap<Lane, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shrine_lanes: Vec<Lane>,
    pub hero_portraits: BTreeMap<HeroId, String>,
    pub amber_patron: String,
    pub sapphire_patron: String,
    pub mid_boss: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub objective_icons: BTreeMap<ObjectiveIcon, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bridge_buff_colors: BTreeMap<ObjectiveIcon, [u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rift_radius_units: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patron_pits: Option<PatronPits>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub neutral_camps: Vec<NeutralCampSite>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shop_positions_units: Vec<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridge_buff_positions_units: Vec<[f64; 3]>,
}

impl ReplayMapArtwork {
    pub fn matches_map(&self, name: &str) -> bool {
        name == self.map_name || (name == "start" && self.map_name == "dl_midtown")
    }

    pub fn asset_keys(&self) -> impl Iterator<Item = &str> {
        [
            self.surface.as_str(),
            self.shop_tunnels.as_str(),
            self.rat_tunnels.as_str(),
            self.amber_patron.as_str(),
            self.sapphire_patron.as_str(),
            self.mid_boss.as_str(),
        ]
        .into_iter()
        .chain(self.hero_portraits.values().map(String::as_str))
        .chain(self.objective_icons.values().map(String::as_str))
    }

    pub fn objective_icon(&self, icon: ObjectiveIcon) -> Option<&str> {
        self.objective_icons.get(&icon).map(String::as_str)
    }

    pub fn lane_name(&self, lane: Lane) -> Option<&str> {
        self.lane_names.get(&lane).map(String::as_str)
    }

    pub fn shrine_site_index(&self, position_units: [f64; 2]) -> Option<usize> {
        let [x, y] = position_units.map(f64::to_bits);
        self.shrine_positions_units
            .iter()
            .position(|site| [site[0].to_bits(), site[1].to_bits()] == [x, y])
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PatronPits {
    pub amber: PatronPit,
    pub sapphire: PatronPit,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PatronPit {
    pub position_units: [f64; 3],
    pub radius_units: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NeutralCampSite {
    pub icon: ObjectiveIcon,
    pub position_units: [f64; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopIcon {
    GameLogo,
    Gun,
    Spirit,
    Vitality,
}

impl DesktopIcon {
    pub const ALL: [Self; 4] = [Self::GameLogo, Self::Gun, Self::Spirit, Self::Vitality];

    pub const fn key(self) -> &'static str {
        match self {
            Self::GameLogo => "game/logo",
            Self::Gun => "stats/gun",
            Self::Spirit => "stats/spirit",
            Self::Vitality => "stats/vitality",
        }
    }

    pub const fn member(self) -> &'static str {
        match self {
            Self::GameLogo => "panorama/images/icons/deadlock_logo.vsvg_c",
            Self::Gun => "panorama/images/builds/citadel_build_tag_weapon.vsvg_c",
            Self::Spirit => "panorama/images/builds/citadel_build_tag_spirit.vsvg_c",
            Self::Vitality => "panorama/images/builds/citadel_build_tag_vitality.vsvg_c",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeroArt {
    SmallPortrait,
    Minimap,
    Card,
    CriticalCard,
    GloatCard,
    TopBar,
    Logo,
    LocalizedLogo,
    VoteSticker,
    PortraitScene,
    PostgameScene,
    ShopScene,
    TeamRevealScene,
}

impl HeroArt {
    pub const FIELDS: &[(HeroArt, &str)] = &[
        (HeroArt::SmallPortrait, "m_strIconImageSmall"),
        (HeroArt::Minimap, "m_strMinimapImage"),
        (HeroArt::Card, "m_strIconHeroCard"),
        (HeroArt::CriticalCard, "m_strIconHeroCardCritical"),
        (HeroArt::GloatCard, "m_strIconHeroCardGloat"),
        (HeroArt::TopBar, "m_strTopBarVertical"),
        (HeroArt::Logo, "m_strLogoImageEnglish"),
        (HeroArt::LocalizedLogo, "m_strLogoImageLocalized"),
        (HeroArt::VoteSticker, "m_strVoteSticker"),
        (HeroArt::PortraitScene, "m_strUIPortraitMap"),
        (HeroArt::PostgameScene, "m_strUIPostgamePortraitMap"),
        (HeroArt::ShopScene, "m_strUIShoppingMap"),
        (HeroArt::TeamRevealScene, "m_strUITeamRevealMap"),
    ];

    pub const fn needs_portrait_layout(self) -> bool {
        matches!(
            self,
            Self::Card | Self::CriticalCard | Self::GloatCard | Self::SmallPortrait | Self::Minimap
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefinitionIcon {
    Ability,
    Shop,
    Unit,
    Ping,
}

impl DefinitionIcon {
    pub fn artwork_key(self, name: &str) -> String {
        let group = match self {
            Self::Shop => "items",
            Self::Ability => "abilities",
            Self::Unit => "units",
            Self::Ping => "pings",
        };
        format!("{group}/{}/icon", artwork_key_component(name))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveIcon {
    WeakCamp,
    MediumCamp,
    StrongCamp,
    SinnersSacrifice,
    CastingBuff,
    GunBuff,
    MovementBuff,
    SurvivalBuff,
    Rift,
    Shop,
    Rejuvenator,
}

impl ObjectiveIcon {
    pub const ALL: [Self; 11] = [
        Self::WeakCamp,
        Self::MediumCamp,
        Self::StrongCamp,
        Self::SinnersSacrifice,
        Self::CastingBuff,
        Self::GunBuff,
        Self::MovementBuff,
        Self::SurvivalBuff,
        Self::Rift,
        Self::Shop,
        Self::Rejuvenator,
    ];

    pub const BRIDGE_BUFFS: [Self; 4] = [
        Self::CastingBuff,
        Self::GunBuff,
        Self::MovementBuff,
        Self::SurvivalBuff,
    ];

    pub const fn minimap_selector(self) -> &'static str {
        match self {
            Self::WeakCamp => ".map_button.neutral_weak",
            Self::MediumCamp => ".map_button.neutral_medium",
            Self::StrongCamp => ".map_button.neutral_large",
            Self::SinnersSacrifice => ".map_button.neutral_vault",
            Self::CastingBuff => ".map_button.powerup_casting",
            Self::GunBuff => ".map_button.powerup_gun",
            Self::MovementBuff => ".map_button.powerup_movement",
            Self::SurvivalBuff => ".map_button.powerup_survival",
            Self::Rift => ".map_button.capture_point",
            Self::Shop => ".map_button.tier1_shop",
            Self::Rejuvenator => ".map_button.rejuv_crystal",
        }
    }
}

pub fn artwork_key_component(component: &str) -> String {
    let stem = component.split('.').next().unwrap_or_default();
    let reserved = matches!(stem, "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|suffix| matches!(suffix.as_bytes(), [b'1'..=b'9']))
        });
    let mut escaped = String::new();
    for (index, byte) in component.bytes().enumerate() {
        if (byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
            && !(reserved && index == 0)
            || byte == b'.' && index + 1 < component.len() && index != 0
        {
            escaped.push(char::from(byte));
        } else {
            let _ = write!(escaped, "%{byte:02x}");
        }
    }
    if escaped.is_empty() {
        escaped.push('%');
    }
    escaped
}

pub fn hero_artwork_key(name: &str, artwork: HeroArt) -> Option<String> {
    let role = match artwork {
        HeroArt::SmallPortrait => "small-portrait",
        HeroArt::Minimap => "minimap",
        HeroArt::Card => "card",
        HeroArt::CriticalCard => "critical-card",
        HeroArt::GloatCard => "gloat-card",
        HeroArt::TopBar => "top-bar",
        HeroArt::Logo => "logo",
        HeroArt::LocalizedLogo => "localized-logo",
        HeroArt::VoteSticker => "vote-sticker",
        HeroArt::PortraitScene
        | HeroArt::PostgameScene
        | HeroArt::ShopScene
        | HeroArt::TeamRevealScene => return None,
    };
    Some(format!("heroes/{}/{role}", artwork_key_component(name)))
}
