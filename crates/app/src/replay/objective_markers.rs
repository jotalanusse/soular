use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, Hsla, IntoElement as _, Pixels, Rgba, Styled as _, canvas, rgb, svg,
};

use soular_analysis::{BridgeBuffKind, MatchTeam};
use soular_game_data::{ObjectiveIcon, ReplayMapArtwork};

use super::marker_geometry::{MarkerSurface, StructureShape, marker_fill};
use super::model::events::EventRole;
use super::selection::Emphasis;
use crate::artwork::{ReplayGlyph, map_image};

pub(super) const PATRON_GLYPH_RATIO: f32 = 0.65;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum EventIcon {
    Shape(StructureShape),
    Glyph(ReplayGlyph),
}

impl EventRole {
    pub(super) fn icon(self, owner: Option<MatchTeam>) -> Option<EventIcon> {
        Some(match self {
            Self::Guardian => EventIcon::Shape(StructureShape::Triangle),
            Self::Walker => EventIcon::Shape(StructureShape::Square),
            Self::BaseGuardian => EventIcon::Shape(StructureShape::Circle),
            Self::Shrine => EventIcon::Shape(StructureShape::Pentagon),
            Self::Patron => EventIcon::Glyph(ReplayGlyph::patron(owner?)),
            Self::MidBoss => EventIcon::Glyph(ReplayGlyph::MidBoss),
            Self::Rejuvenator => EventIcon::Glyph(ReplayGlyph::RejuvenatorCrystal),
            Self::Rift => EventIcon::Glyph(ReplayGlyph::Rift),
        })
    }
}

impl EventIcon {
    pub(super) fn timeline_size(self) -> Pixels {
        match self {
            Self::Shape(_) => crate::theme::replay_icon::TIMELINE_STRUCTURE,
            Self::Glyph(_) => crate::theme::replay_icon::TIMELINE,
        }
    }

    pub(super) fn transcript_size(self) -> Pixels {
        match self {
            Self::Shape(_) => crate::theme::replay_icon::TRANSCRIPT_STRUCTURE,
            Self::Glyph(_) => crate::theme::size::OBJECTIVE_ARTWORK,
        }
    }

    pub(super) fn render(self, side: Pixels, color: Hsla, surface: MarkerSurface) -> AnyElement {
        match self {
            Self::Shape(shape) => canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    let fill = marker_fill(color, cx.theme().group_box);
                    shape.paint(window, bounds.center(), side, (color, fill), surface);
                },
            )
            .size(side)
            .into_any_element(),
            Self::Glyph(glyph) => svg()
                .path(glyph.path())
                .size(side)
                .text_color(color)
                .into_any_element(),
        }
    }
}

impl ReplayGlyph {
    pub(super) fn color(self, cx: &App) -> Hsla {
        match self {
            Self::WeakCamp | Self::MediumCamp | Self::StrongCamp | Self::SinnersSacrifice => {
                crate::theme::color::camp()
            }
            Self::Shop => crate::theme::color::shop(),
            Self::RejuvenatorCrystal => crate::theme::color::rejuvenator(),
            Self::MidBoss => crate::theme::color::mid_boss(),
            Self::Rift => crate::theme::color::rift(),
            Self::Guardian
            | Self::Walker
            | Self::BaseGuardian
            | Self::Shrine
            | Self::HiddenKing
            | Self::Archmother
            | Self::Souls
            | Self::SoulUrn => cx.theme().muted_foreground,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ObjectiveArtwork {
    Glyph(ReplayGlyph),
    Image(&'static str),
    TintedSvg { path: &'static str, color: Rgba },
}

impl ObjectiveArtwork {
    pub(super) fn new(artwork: &ReplayMapArtwork, icon: ObjectiveIcon) -> Option<Self> {
        let glyph = match icon {
            ObjectiveIcon::WeakCamp => ReplayGlyph::WeakCamp,
            ObjectiveIcon::MediumCamp => ReplayGlyph::MediumCamp,
            ObjectiveIcon::StrongCamp => ReplayGlyph::StrongCamp,
            ObjectiveIcon::SinnersSacrifice => ReplayGlyph::SinnersSacrifice,
            ObjectiveIcon::Shop => ReplayGlyph::Shop,
            ObjectiveIcon::Rift => ReplayGlyph::Rift,
            ObjectiveIcon::Rejuvenator => return None,
            ObjectiveIcon::CastingBuff
            | ObjectiveIcon::GunBuff
            | ObjectiveIcon::MovementBuff
            | ObjectiveIcon::SurvivalBuff => return Self::bridge_buff(artwork, icon),
        };
        Some(Self::Glyph(glyph))
    }

    fn bridge_buff(artwork: &ReplayMapArtwork, icon: ObjectiveIcon) -> Option<Self> {
        let key = artwork.objective_icon(icon)?;
        if let Some(&[red, green, blue]) = artwork.bridge_buff_colors.get(&icon)
            && let Some(path) = crate::artwork::vector_image(key)
        {
            Some(Self::TintedSvg {
                path,
                color: rgb(u32::from_be_bytes([0, red, green, blue])),
            })
        } else {
            map_image(key).map(Self::Image)
        }
    }

    pub(super) fn render(self, side: Pixels, emphasis: Emphasis, cx: &App) -> AnyElement {
        match self {
            Self::Glyph(glyph) => svg()
                .path(glyph.path())
                .size_full()
                .text_color(emphasis.color(glyph.color(cx)))
                .into_any_element(),
            Self::Image(path) => {
                crate::artwork::icon(path, side, emphasis.tone()).into_any_element()
            }
            Self::TintedSvg { path, color } => svg()
                .path(path)
                .size_full()
                .text_color(emphasis.color(color.into()))
                .into_any_element(),
        }
    }
}

pub(super) fn bridge_buff_icon(kind: BridgeBuffKind) -> ObjectiveIcon {
    match kind {
        BridgeBuffKind::Casting => ObjectiveIcon::CastingBuff,
        BridgeBuffKind::Gun => ObjectiveIcon::GunBuff,
        BridgeBuffKind::Movement => ObjectiveIcon::MovementBuff,
        BridgeBuffKind::Survival => ObjectiveIcon::SurvivalBuff,
    }
}

pub(super) const fn buff_name(buff: BridgeBuffKind) -> &'static str {
    match buff {
        BridgeBuffKind::Casting => "Casting buff",
        BridgeBuffKind::Gun => "Gun buff",
        BridgeBuffKind::Movement => "Movement buff",
        BridgeBuffKind::Survival => "Survival buff",
    }
}
