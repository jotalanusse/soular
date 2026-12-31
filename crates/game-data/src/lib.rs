mod abilities;
#[cfg(feature = "extract")]
mod ability_definitions;
#[cfg(feature = "extract")]
mod archive;
mod artwork;
#[cfg(feature = "extract")]
mod catalog;
#[cfg(feature = "generated")]
mod gameplay;
mod low_health;
#[cfg(feature = "extract")]
mod presentation;
#[cfg(feature = "extract")]
mod source;
#[cfg(feature = "extract")]
mod value;

pub use abilities::{AbilityKind, ItemTier, ScaleCoefficients, SingleStatScaling};
#[cfg(feature = "extract")]
pub use ability_definitions::{
    AbilityDefinition, AbilityDefinitions, AbilityProperty, PropertyValue, Scaling,
};
#[cfg(feature = "extract")]
pub use archive::{
    AssetsManifest, CONTENT_DEPOT_ID, LOCALE_DEPOT_ID, StoredAsset, manifest_path,
    source_directory, source_path,
};
pub use artwork::release::{
    ARTWORK_RELEASE_PATH, ArtworkConverter, ArtworkInputs, ArtworkRelease, DESKTOP_ARTWORK_PATH,
    ReplayArtworkCatalog, replay_catalog_path,
};
pub use artwork::{
    ArtworkFile, ArtworkFormat, ArtworkManifest, DefinitionIcon, DesktopIcon, HeroAbilityArtwork,
    HeroArt, METERS_PER_WORLD_UNIT, NeutralCampSite, ObjectiveIcon, PatronPit, PatronPits,
    ReplayMapArtwork, ShopItemArtwork, SignatureAbilityArtwork, artwork_key_component,
    hero_artwork_key,
};
#[cfg(feature = "extract")]
pub use catalog::{
    Catalog, CatalogError, CatalogManifest, HeroDefinition, ResourceSource, WeaponDefinition,
    catalog_path,
};
#[cfg(feature = "generated")]
pub use gameplay::{
    AuthoredScaling, AuthoredValue, Definition, DefinitionName, Gameplay, GameplaySource, Hero,
    Property, PropertyName, StartingStat, Weapon,
};
pub use low_health::LowHealthRule;
#[cfg(feature = "extract")]
pub use presentation::{
    MapPlacement, MapPlacementData, PresentationBinding, PresentationBindings, PresentationCatalog,
    PresentationKind, PresentationLocaleManifest, PresentationManifest, PresentationMap,
    PresentationMember, PresentationPackage, PresentationSource, PresentationTarget, bindings_path,
    package_path, payload_directory, payload_path,
};
#[cfg(feature = "extract")]
pub use source::{
    ABILITIES_RESOURCE_PATH, GAMEPLAY_RESOURCE_PATHS, HEROES_RESOURCE_PATH, PackageDirectory,
    PackageMember, RELEASED_HERO_STATE, SourceError, decode_resource_data, decode_vdata,
    english_hero_names, english_localization, external_references, panorama_style,
};
#[cfg(feature = "extract")]
pub use value::Value;
