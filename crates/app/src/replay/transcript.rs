mod row;
mod viewport;

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, Pixels, SharedString, Styled as _,
    div,
};
use soular_analysis::{GameTick, MatchEventKind};

use super::dashboard::Dashboard;
use super::layout::note_text;
use super::model::PreparedReplay;
use super::model::events::TranscriptEvent;
use super::scroll::ScrollRegion;
use super::selection::Selection;
use row::EventRow;
use viewport::{EventViewport, RowLayout};

#[cfg(test)]
pub(super) use row::named_heroes;

const INLINE_PANEL_WIDTH_EM: f32 = 23.;

pub(super) struct EventRows {
    pub(super) prepared: Arc<PreparedReplay>,
    pub(super) selection: Selection,
}

pub(super) struct TranscriptView {
    indices: Rc<[usize]>,
    viewport: EventViewport,
}

impl TranscriptView {
    pub(super) fn new(events: &[TranscriptEvent], types: &[EventType]) -> Self {
        let indices = Self::matching_indices(events, types);
        Self {
            viewport: EventViewport::new(indices.len()),
            indices,
        }
    }

    pub(super) fn frontier(&self, events: &[TranscriptEvent], tick: GameTick) -> Option<GameTick> {
        active_tick(events, &self.indices, tick)
    }

    pub(super) fn render(
        &self,
        rows: EventRows,
        tick: GameTick,
        panel_width: Pixels,
        region: ScrollRegion,
        cx: &Context<Dashboard>,
    ) -> Div {
        if self.indices.is_empty() {
            return div()
                .debug_selector(|| "transcript-empty".into())
                .child(note_text("No events match the selected types.", cx));
        }
        let active = self
            .frontier(&rows.prepared.transcript, tick)
            .map_or(0, |tick| {
                self.indices
                    .partition_point(|&index| rows.prepared.transcript[index].tick() < tick)
            });
        let font_size = cx.theme().font_size;
        let layout = RowLayout {
            font_size,
            may_wrap: panel_width < font_size * INLINE_PANEL_WIDTH_EM,
        };
        let indices = self.indices.clone();
        let dashboard = cx.weak_entity();
        let viewport = self
            .viewport
            .render(active, layout, region, move |position, app| {
                let index = indices[position];
                let event = rows.prepared.transcript[index];
                EventRow {
                    event,
                    index,
                    is_future: event.tick() > tick,
                    may_wrap: layout.may_wrap,
                }
                .interactive(
                    &rows.prepared,
                    &rows.selection,
                    dashboard.clone(),
                    app,
                )
            });
        div().w_full().min_h_0().flex_1().child(viewport)
    }

    pub(super) fn set_types(&mut self, events: &[TranscriptEvent], types: &[EventType]) {
        self.indices = Self::matching_indices(events, types);
        self.viewport.reset(self.indices.len());
    }

    fn matching_indices(events: &[TranscriptEvent], types: &[EventType]) -> Rc<[usize]> {
        if EventType::ALL.iter().all(|item| types.contains(item)) {
            return (0..events.len()).collect();
        }
        events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| types.contains(&EventType::from(*event)).then_some(index))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EventType {
    Kill,
    Structures,
    BridgeBuff,
    SoulBag,
    Rejuvenator,
    Rift,
    Victory,
}

impl EventType {
    pub(crate) const ALL: [Self; 7] = [
        Self::Kill,
        Self::Structures,
        Self::BridgeBuff,
        Self::SoulBag,
        Self::Rejuvenator,
        Self::Rift,
        Self::Victory,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Kill => "Hero kills",
            Self::Structures => "Structures",
            Self::BridgeBuff => "Bridge buffs",
            Self::SoulBag => "Soul bags",
            Self::Rejuvenator => "Rejuvenators",
            Self::Rift => "Rifts",
            Self::Victory => "Match wins",
        }
    }
}

impl gpui_kit::component::select::SelectItem for EventType {
    type Value = Self;
    fn value(&self) -> &Self {
        self
    }
    fn title(&self) -> SharedString {
        self.label().into()
    }
}

impl From<TranscriptEvent> for EventType {
    fn from(event: TranscriptEvent) -> Self {
        let event = match event {
            TranscriptEvent::Action(event) => event,
            TranscriptEvent::Victory { .. } => return Self::Victory,
            TranscriptEvent::StructureDestroyed(_) => return Self::Structures,
            TranscriptEvent::RejuvenatorDescending(_) => return Self::Rejuvenator,
        };
        match event.kind {
            MatchEventKind::HeroKilled { .. } => Self::Kill,
            MatchEventKind::BridgeBuffPickedUp { .. } => Self::BridgeBuff,
            MatchEventKind::SoulBagPickedUp { .. } => Self::SoulBag,
            MatchEventKind::RejuvenatorClaimed { .. } => Self::Rejuvenator,
            MatchEventKind::RiftWon { .. } => Self::Rift,
        }
    }
}

fn active_tick(events: &[TranscriptEvent], indices: &[usize], tick: GameTick) -> Option<GameTick> {
    let end = indices.partition_point(|&index| events[index].tick() <= tick);
    Some(events[indices[end.checked_sub(1)?]].tick())
}

#[cfg(test)]
mod tests {
    use soular_analysis::{MatchEvent, MatchTeam};

    use super::*;

    #[test]
    fn transcript_filters_keep_exact_tick_ties_and_future_entries() {
        let rift = |tick| MatchEvent {
            tick: GameTick(tick),
            kind: MatchEventKind::RiftWon {
                team: MatchTeam::Amber,
            },
        };
        let events = [
            rift(5),
            MatchEvent {
                tick: GameTick(9),
                kind: MatchEventKind::SoulBagPickedUp {
                    player: None,
                    souls: None,
                },
            },
            rift(9),
            rift(15),
        ];
        let mut events = events.map(TranscriptEvent::Action).to_vec();
        events.push(TranscriptEvent::StructureDestroyed(
            super::super::model::events::DestroyedStructure {
                tick: GameTick(15),
                role: super::super::model::events::EventRole::Walker,
                owner: MatchTeam::Sapphire,
                lane: Some("Blue"),
            },
        ));
        let mut view = TranscriptView::new(&events, &EventType::ALL);
        assert_eq!(active_tick(&events, &view.indices, GameTick(4)), None);
        assert_eq!(
            active_tick(&events, &view.indices, GameTick(9)),
            Some(GameTick(9))
        );
        assert_eq!(&*view.indices, &[0, 1, 2, 3, 4]);
        view.set_types(&events, &[EventType::Structures]);
        assert_eq!(&*view.indices, &[4]);

        view.set_types(
            &events,
            &[EventType::Kill, EventType::SoulBag, EventType::Rejuvenator],
        );
        assert_eq!(&*view.indices, &[1]);
        assert_eq!(active_tick(&events, &view.indices, GameTick(8)), None);
        assert_eq!(
            active_tick(&events, &view.indices, GameTick(10)),
            Some(GameTick(9))
        );
        view.set_types(&events, &[EventType::Kill, EventType::Rejuvenator]);
        assert!(view.indices.is_empty());
    }

    #[test]
    fn every_event_filter_names_its_events_in_the_plural() {
        for event_type in EventType::ALL {
            assert!(event_type.label().ends_with('s'), "{}", event_type.label());
        }
    }
}
