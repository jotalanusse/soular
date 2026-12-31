use gpui_kit::{Pixels, px};

use crate::theme::border::HAIRLINE;
use crate::theme::size::{MAX_LINEUP_TILE, MIN_LINEUP_TILE};
use crate::theme::space::{CARD_INSET, ITEM_GAP, SECTION_GAP};

pub(super) const COLUMNS: u16 = 4;
pub(super) const LANE_PARTNERS: u16 = 2;
pub(super) const INVENTORY_ROWS: u16 = 3;

#[derive(Clone, Copy)]
pub(super) struct LineupLayout {
    pub(super) is_side_by_side: bool,
    pub(super) tile: Pixels,
    pub(super) columns: u16,
    lane_width: Pixels,
    section_gap: Pixels,
}

impl LineupLayout {
    pub(super) fn new(width: Pixels, lanes: [u16; 2], rem: Pixels) -> Self {
        let section_gap = SECTION_GAP.to_pixels(rem);
        let content = (width - (CARD_INSET.to_pixels(rem) + HAIRLINE) * 2.).max(px(0.));
        let item_gap = ITEM_GAP.to_pixels(rem);
        let card_trim = (item_gap + HAIRLINE) * 2. + span(COLUMNS, px(0.), item_gap);
        let lane_trim = span(LANE_PARTNERS, card_trim, section_gap);
        let tiles_across_lane = f32::from(LANE_PARTNERS * COLUMNS);
        let minimum = lane_trim + MIN_LINEUP_TILE * tiles_across_lane;
        let all_lanes = lanes[0] + lanes[1];
        let team_divider = section_gap + HAIRLINE;
        let is_side_by_side = span(all_lanes, minimum, section_gap) + team_divider <= content;
        let columns = if is_side_by_side {
            all_lanes
        } else {
            (1..=lanes[0].max(lanes[1]))
                .rfind(|&n| span(n, minimum, section_gap) <= content)
                .unwrap_or(1)
        };
        let lane_space = if is_side_by_side {
            content - team_divider
        } else {
            content
        };
        let available = (lane_space - span(columns, px(0.), section_gap)) / f32::from(columns);
        let tile = ((available - lane_trim) / tiles_across_lane)
            .floor()
            .clamp(MIN_LINEUP_TILE, MAX_LINEUP_TILE);
        let lane_width = available.min(lane_trim + MAX_LINEUP_TILE * tiles_across_lane);
        Self {
            is_side_by_side,
            tile,
            columns,
            lane_width,
            section_gap,
        }
    }

    pub(super) fn team_width(self, columns: u16) -> Pixels {
        span(columns, self.lane_width, self.section_gap)
    }
}

pub(super) fn span(tracks: u16, size: Pixels, gap: Pixels) -> Pixels {
    size * f32::from(tracks) + gap * f32::from(tracks.saturating_sub(1))
}
