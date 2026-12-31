use std::collections::BTreeMap;

use gpui_kit::{Bounds, Pixels, Point, point};

use soular_analysis::{Lane, MatchTeam, WorldPosition, ZiplineNode};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MapPoint {
    pub(super) horizontal: f32,
    pub(super) vertical: f32,
}

impl MapPoint {
    pub(super) fn in_bounds(self, bounds: Bounds<Pixels>) -> Point<Pixels> {
        point(
            bounds.left() + bounds.size.width * self.horizontal,
            bounds.top() + bounds.size.height * self.vertical,
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct MapTransform {
    left_units: f64,
    top_units: f64,
    side_units: f64,
}

impl MapTransform {
    pub(super) fn new([minimum, maximum]: [[f64; 2]; 2]) -> Option<Self> {
        let width = maximum[0] - minimum[0];
        let height = maximum[1] - minimum[1];
        if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
            return None;
        }
        let side_units = width.max(height);
        Some(Self {
            left_units: minimum[0] - (side_units - width) / 2.0,
            top_units: maximum[1] + (side_units - height) / 2.0,
            side_units,
        })
    }

    #[expect(clippy::cast_possible_truncation, reason = "GPUI positions use f32")]
    pub(super) fn project(self, position: WorldPosition) -> MapPoint {
        MapPoint {
            horizontal: ((f64::from(position.x_units) - self.left_units) / self.side_units) as f32,
            vertical: ((self.top_units - f64::from(position.y_units)) / self.side_units) as f32,
        }
    }

    #[expect(clippy::cast_possible_truncation, reason = "GPUI lengths use f32")]
    pub(super) fn distance_fraction(self, units: f64) -> f32 {
        (units / self.side_units) as f32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TrackStroke {
    Lane(Lane),
    Unclaimed,
}

#[derive(Debug)]
pub(super) struct ControlFront {
    pub(super) position: MapPoint,
    pub(super) team: MatchTeam,
    normal: Point<f32>,
}

impl ControlFront {
    fn new(
        position: MapPoint,
        team: MatchTeam,
        mut neighbors: impl Iterator<Item = MapPoint>,
    ) -> Self {
        let normal = neighbors
            .find_map(|neighbor| {
                let horizontal = neighbor.horizontal - position.horizontal;
                let vertical = neighbor.vertical - position.vertical;
                let segment_length = horizontal.hypot(vertical);
                (segment_length > 0.0)
                    .then(|| point(-vertical / segment_length, horizontal / segment_length))
            })
            .unwrap_or_else(|| point(1.0, 0.0));
        Self {
            position,
            team,
            normal,
        }
    }

    pub(super) fn bar(&self, bounds: Bounds<Pixels>, bar_length: Pixels) -> [Point<Pixels>; 2] {
        let center = self.position.in_bounds(bounds);
        let half = bar_length / 2.0;
        let offset = point(half * self.normal.x, half * self.normal.y);
        [center - offset, center + offset]
    }
}

#[derive(Debug)]
pub(super) struct MapRoutes {
    pub(super) tracks: BTreeMap<TrackStroke, Vec<Vec<MapPoint>>>,
    pub(super) fronts: Vec<ControlFront>,
    pub(super) unclaimed_nodes: Vec<MapPoint>,
}

impl MapRoutes {
    pub(super) fn new(nodes: &[ZiplineNode], transform: MapTransform) -> Self {
        let mut ordered = nodes.iter().collect::<Vec<_>>();
        ordered.sort_unstable_by(|first, second| {
            first
                .lane
                .cmp(&second.lane)
                .then_with(|| first.distance_units.total_cmp(&second.distance_units))
        });
        let mut tracks: BTreeMap<_, Vec<Vec<MapPoint>>> = BTreeMap::new();
        let mut fronts = Vec::new();
        let mut unclaimed_nodes = Vec::new();
        for (index, node) in ordered.iter().enumerate() {
            let team = MatchTeam::from_team(node.team);
            let previous = index
                .checked_sub(1)
                .and_then(|index| ordered.get(index))
                .copied()
                .filter(|previous| connected(node, previous));
            let following = ordered
                .get(index + 1)
                .copied()
                .filter(|next| connected(node, next));
            let position = transform.project(node.position);
            if let Some(team) = team {
                let should_mark = match (previous, following) {
                    (None, None) => true,
                    (None, Some(next)) => {
                        team == MatchTeam::Sapphire || MatchTeam::from_team(next.team) != Some(team)
                    }
                    (Some(prior), None) => {
                        team == MatchTeam::Amber || MatchTeam::from_team(prior.team) != Some(team)
                    }
                    (Some(prior), Some(next)) => {
                        MatchTeam::from_team(prior.team) != Some(team)
                            || MatchTeam::from_team(next.team) != Some(team)
                    }
                };
                if should_mark {
                    let neighbors = [previous, following].into_iter().flatten();
                    let owned = neighbors
                        .clone()
                        .filter(|neighbor| neighbor.team == node.team);
                    let other = neighbors.filter(|neighbor| neighbor.team != node.team);
                    let candidates = owned
                        .chain(other)
                        .map(|neighbor| transform.project(neighbor.position));
                    fronts.push(ControlFront::new(position, team, candidates));
                }
            } else if previous.is_none_or(|prior| MatchTeam::from_team(prior.team).is_some())
                && following.is_none_or(|next| MatchTeam::from_team(next.team).is_some())
            {
                unclaimed_nodes.push(position);
            }
            let Some(next) = following.filter(|next| MatchTeam::from_team(next.team) == team)
            else {
                continue;
            };
            let key = team.map_or(TrackStroke::Unclaimed, |_| TrackStroke::Lane(node.lane));
            let runs = tracks.entry(key).or_default();
            let end = transform.project(next.position);
            if let Some(last) = runs.last_mut().filter(|run| run.last() == Some(&position)) {
                last.push(end);
            } else {
                runs.push(vec![position, end]);
            }
        }
        Self {
            tracks,
            fronts,
            unclaimed_nodes,
        }
    }
}

fn connected(node: &ZiplineNode, neighbor: &ZiplineNode) -> bool {
    node.lane == neighbor.lane
        && node
            .connections
            .iter()
            .any(|link| link.refers_to(neighbor.entity.entity_index, neighbor.entity.serial_number))
}
