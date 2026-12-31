use std::cmp::Ordering;

use gpui_kit::{Hsla, black, rgb, white};
use soular_analysis::MatchTeam;

use super::opacity;

const GOLD: u32 = 0x00ea_c466;
const GREEN: u32 = 0x0080_c184;
const VIOLET: u32 = 0x00c8_a6ed;

#[derive(Clone, Copy)]
pub(crate) struct TeamColors {
    pub(crate) accent: Hsla,
    pub(crate) fill: Hsla,
}

pub(crate) fn team(team: MatchTeam) -> TeamColors {
    let (accent, fill) = match team {
        MatchTeam::Amber => (0x00f1_b561, 0x004a_3521),
        MatchTeam::Sapphire => (0x0078_aef7, 0x0020_3852),
    };
    TeamColors {
        accent: rgb(accent).into(),
        fill: rgb(fill).into(),
    }
}

pub(crate) fn gun_category() -> Hsla {
    rgb(GOLD).into()
}

pub(crate) fn spirit_category() -> Hsla {
    rgb(VIOLET).into()
}

pub(crate) fn vitality_category() -> Hsla {
    rgb(GREEN).into()
}

pub(crate) fn win_rate(wins: u64, losses: u64) -> Hsla {
    match wins.cmp(&losses) {
        Ordering::Greater => healthy(),
        Ordering::Less => critical(),
        Ordering::Equal => white(),
    }
}

pub(crate) fn healthy() -> Hsla {
    rgb(GREEN).into()
}

pub(crate) fn low_health() -> Hsla {
    rgb(GOLD).into()
}

pub(crate) fn critical() -> Hsla {
    rgb(0x00ef_8383).into()
}

pub(crate) fn unknown_health() -> Hsla {
    rgb(0x007a_7a7a).into()
}

pub(crate) fn unclaimed() -> Hsla {
    rgb(0x007a_7a7a).into()
}

pub(crate) fn health_track() -> Hsla {
    rgb(0x0041_4141).into()
}

pub(crate) fn camp() -> Hsla {
    rgb(0x008f_b3a4).into()
}

pub(crate) fn shop() -> Hsla {
    rgb(0x00ad_ffbb).into()
}

pub(crate) fn mid_boss() -> Hsla {
    rgb(0x00c7_b967).into()
}

pub(crate) fn rejuvenator() -> Hsla {
    rgb(0x008c_c98e).into()
}

pub(crate) fn rift() -> Hsla {
    rgb(VIOLET).into()
}

pub(crate) fn quiet_text() -> Hsla {
    rgb(0x00a0_a0a0).into()
}

pub(crate) const fn on_artwork() -> Hsla {
    white()
}

pub(crate) fn artwork_band() -> Hsla {
    black().opacity(opacity::ARTWORK_BAND)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_rate_color_uses_the_exact_record_before_display_rounding() {
        assert_eq!(win_rate(0, 0), white());
        assert_eq!(win_rate(1, 1), white());
        assert_eq!(win_rate(1_001, 1_000), healthy());
        assert_eq!(win_rate(1_000, 1_001), critical());
    }

    fn luminance(color: Hsla) -> f32 {
        let linear = |channel: f32| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        let rgb = color.to_rgb();
        0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
    }

    #[test]
    fn map_colours_keep_the_original_team_and_objective_swatches() {
        for (colour, expected) in [
            (team(MatchTeam::Amber).accent, 0x00f1_b561),
            (team(MatchTeam::Sapphire).accent, 0x0078_aef7),
            (camp(), 0x008f_b3a4),
            (shop(), 0x00ad_ffbb),
            (mid_boss(), 0x00c7_b967),
            (rejuvenator(), 0x008c_c98e),
            (rift(), 0x00c8_a6ed),
        ] {
            assert_eq!(colour, Hsla::from(rgb(expected)));
        }
    }

    #[test]
    fn health_and_team_marks_contrast_with_their_backing_colours() {
        for colour in [healthy(), low_health(), critical()] {
            let contrast = (luminance(colour) + 0.05) / (luminance(health_track()) + 0.05);
            assert!(contrast >= 3., "health bar contrast: {contrast}");
        }
        for colors in MatchTeam::ALL.map(team) {
            let contrast = (luminance(colors.accent) + 0.05) / (luminance(colors.fill) + 0.05);
            assert!(contrast >= 5., "team chart line contrast: {contrast}");
        }
    }

    #[test]
    fn health_and_event_colors_keep_their_meanings() {
        let red = critical().to_rgb();
        let green = healthy().to_rgb();
        let yellow = low_health().to_rgb();
        let violet = rift().to_rgb();
        assert!(red.r > red.g && red.r > red.b);
        assert!(green.g > green.r && green.g > green.b);
        assert!(yellow.r > yellow.b && yellow.g > yellow.b);
        assert!(violet.b > violet.r && violet.r > violet.g);
        assert_eq!(gun_category(), low_health());
        assert_eq!(vitality_category(), healthy());
        assert_eq!(spirit_category(), rift());
    }
}
