use std::cell::RefCell;
use std::rc::Rc;

use soular_analysis::GameTick;

use super::{EventTrack, Marker, ReplayEvent};
use crate::library::model::SavedHistory;
use crate::library::records::SavedMatch;

impl EventTrack {
    pub(in crate::replay) fn saved(game: &SavedMatch, history: &SavedHistory) -> Rc<Self> {
        let artwork = game
            .map
            .name()
            .and_then(|name| crate::artwork::replay_map_artwork(game.game_version, name));
        let markers = history
            .events
            .iter()
            .filter_map(|event| {
                let at = GameTick(u32::try_from(event.elapsed_ms).ok()?);
                let marker = ReplayEvent::for_chart(at, event.kind, artwork)?;
                Some(Marker::new(&marker, event.elapsed_ms / 1_000))
            })
            .collect();
        Rc::new(Self {
            markers,
            stacks: RefCell::default(),
        })
    }
}
