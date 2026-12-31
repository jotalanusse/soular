use std::collections::BTreeSet;

use gpui_kit::{Hsla, rgb};

use soular_analysis::MatchTeam;
use soular_game_data::ReplayMapArtwork;

use super::model::{NamedPlayer, PreparedReplay};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lane {
    York,
    Broadway,
    Greenwich,
    Unassigned,
}

impl Lane {
    pub(super) const fn index(self) -> usize {
        self as usize
    }

    pub(super) const ALL: [Self; 4] = [
        Self::York,
        Self::Broadway,
        Self::Greenwich,
        Self::Unassigned,
    ];

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::York => "York",
            Self::Broadway => "Broadway",
            Self::Greenwich => "Greenwich",
            Self::Unassigned => "Unassigned",
        }
    }

    fn at_position(index: usize) -> Option<Self> {
        Self::ALL
            .get(index)
            .copied()
            .filter(|lane| *lane != Self::Unassigned)
    }

    pub(super) fn color(self, artwork: Option<&ReplayMapArtwork>) -> Option<Hsla> {
        if self == Self::Unassigned {
            return None;
        }
        let color = artwork?.lane_colors.values().nth(self.index())?;
        Some(map_color(*color))
    }

    pub(super) fn from_id(
        id: Option<soular_analysis::Lane>,
        map_lanes: &BTreeSet<soular_analysis::Lane>,
    ) -> Self {
        id.and_then(|id| map_lanes.iter().position(|&key| key == id))
            .and_then(Self::at_position)
            .unwrap_or(Self::Unassigned)
    }

    pub(super) fn of_map(
        id: soular_analysis::Lane,
        artwork: Option<&ReplayMapArtwork>,
    ) -> Option<Self> {
        let index = artwork?.lane_colors.keys().position(|&key| key == id)?;
        Self::at_position(index)
    }
}

pub(super) fn map_color([red, green, blue]: [u8; 3]) -> Hsla {
    rgb(u32::from_be_bytes([0, red, green, blue])).into()
}

pub(super) fn map_lanes(
    artwork: Option<&ReplayMapArtwork>,
    roster_lanes: impl IntoIterator<Item = Option<soular_analysis::Lane>>,
) -> BTreeSet<soular_analysis::Lane> {
    match artwork {
        Some(artwork) => artwork.lane_colors.keys().copied().collect(),
        None => roster_lanes.into_iter().flatten().collect(),
    }
}

pub(super) fn roster_by_lane(prepared: &PreparedReplay, team: MatchTeam) -> [Vec<usize>; 4] {
    group_by_lane(&prepared.roster, prepared.artwork, team)
}

pub(super) fn group_by_lane(
    roster: &[NamedPlayer],
    artwork: Option<&ReplayMapArtwork>,
    team: MatchTeam,
) -> [Vec<usize>; 4] {
    let mut lanes = Lane::ALL.map(|_| Vec::new());
    let map_lanes = map_lanes(artwork, roster.iter().map(|player| player.original_lane));
    for (index, player) in roster.iter().enumerate() {
        if player.player.team == team {
            lanes[Lane::from_id(player.original_lane, &map_lanes).index()].push(index);
        }
    }
    lanes
}

#[cfg(test)]
mod tests {
    use gpui_kit::rgb;
    use soular_analysis::Lane as LaneId;
    use soular_demo::ids::GameVersion;
    use soular_test_support::TestResult;

    use super::{Lane, map_lanes};

    #[test]
    fn lane_accents_use_the_recorded_map_and_leave_unassigned_players_neutral() -> TestResult {
        let artwork = crate::artwork::replay_map_artwork(GameVersion(6819), "start")
            .ok_or("missing Midtown artwork")?;
        assert_eq!(
            Lane::ALL.map(|lane| lane.color(Some(artwork))),
            [
                Some(rgb(0x00be_a94e).into()),
                Some(rgb(0x0055_9bbe).into()),
                Some(rgb(0x0066_995c).into()),
                None,
            ]
        );
        assert_eq!(Lane::ALL.map(|lane| lane.color(None)), [None; 4]);
        Ok(())
    }

    #[test]
    fn the_map_lanes_follow_the_ids_the_artwork_colours_whatever_their_numbers() {
        let lanes = map_lanes(None, [7, 2, 5].map(|id| Some(LaneId(id))));
        let assigned = [2, 5, 7, 4, 0].map(|id| Lane::from_id(Some(LaneId(id)), &lanes));
        assert_eq!(
            assigned,
            [
                Lane::York,
                Lane::Broadway,
                Lane::Greenwich,
                Lane::Unassigned,
                Lane::Unassigned
            ]
        );
        assert_eq!(Lane::from_id(None, &lanes), Lane::Unassigned);
    }

    #[test]
    fn without_artwork_the_map_lanes_are_the_lanes_the_players_took() {
        let roster = [Some(4), None, Some(1), Some(6), Some(1)].map(|id| id.map(LaneId));
        assert_eq!(
            map_lanes(None, roster).into_iter().collect::<Vec<_>>(),
            [1, 4, 6].map(LaneId)
        );
    }
}
