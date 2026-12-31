use std::rc::Rc;

use soular_analysis::{GameTick, LobbyPlayerSlot, MatchTeam};

use super::Dashboard;
use crate::replay::charts::Plot;
use crate::replay::transport::PlaybackSpeed;

impl Dashboard {
    pub(in crate::replay) fn plots(&self) -> [Rc<Plot>; 2] {
        [Rc::clone(&self.trend), Rc::clone(&self.difference)]
    }

    pub(in crate::replay) fn displayed_tick(&self) -> GameTick {
        self.snapshot.tick
    }

    pub(in crate::replay) fn is_playing(&self) -> bool {
        self.transport.is_playing()
    }

    pub(in crate::replay) fn displayed_map_tick(&self) -> Option<GameTick> {
        self.map_frames.tick()
    }

    pub(in crate::replay) fn selected_playback_speed(
        &self,
        app: &gpui::App,
    ) -> Option<PlaybackSpeed> {
        self.speed.read(app).selected_value().copied()
    }

    pub(in crate::replay) fn trend_value(&self, team: MatchTeam) -> Option<i64> {
        self.trend.trend_value_at(team, self.snapshot.tick)
    }

    pub(in crate::replay) fn difference_value(&self) -> Option<i64> {
        self.difference.difference_value_at(self.snapshot.tick)
    }

    pub(in crate::replay) fn lane_comparison_value(
        &self,
        slot: LobbyPlayerSlot,
        app: &gpui::App,
    ) -> Option<i64> {
        self.lane_comparison
            .value(&self.prepared, slot, self.snapshot.tick, app)
    }

    pub(in crate::replay) fn is_hero_selected(&self, slot: LobbyPlayerSlot) -> bool {
        self.selection.picked(slot)
    }
}
