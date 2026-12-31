use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, Pixels, px};
use soular_analysis::MatchTeam;

use super::super::layout::HealthColors;
use crate::theme::color;

#[derive(Clone, Copy)]
pub(super) struct MapStyle {
    pub(super) surface: Hsla,
    pub(super) unclaimed: Hsla,
    pub(super) track: Hsla,
    pub(super) rift_contestable: Hsla,
    pub(super) amber: Hsla,
    pub(super) sapphire: Hsla,
    pub(super) health: HealthColors,
    pub(super) patron_fallback_radius: Pixels,
    pub(super) mid_boss_radius: Pixels,
    pub(super) trooper_radius: Pixels,
    pub(super) bridge_buff_radius: Pixels,
    pub(super) rift_icon_radius: Pixels,
    pub(super) front_bar_length: Pixels,
    pub(super) front_bar_width: Pixels,
    pub(super) unclaimed_dashes: [Pixels; 2],
}

impl MapStyle {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            surface: cx.theme().group_box,
            unclaimed: color::unclaimed(),
            track: color::health_track(),
            rift_contestable: color::rift(),
            amber: color::team(MatchTeam::Amber).accent,
            sapphire: color::team(MatchTeam::Sapphire).accent,
            health: HealthColors::new(),
            patron_fallback_radius: px(15.0),
            mid_boss_radius: px(16.0),
            trooper_radius: px(2.25),
            bridge_buff_radius: px(12.0),
            rift_icon_radius: px(11.0),
            front_bar_length: px(9.0),
            front_bar_width: px(3.0),
            unclaimed_dashes: [px(3.), px(3.)],
        }
    }

    pub(super) fn team(self, team: MatchTeam) -> Hsla {
        match team {
            MatchTeam::Amber => self.amber,
            MatchTeam::Sapphire => self.sapphire,
        }
    }
}
