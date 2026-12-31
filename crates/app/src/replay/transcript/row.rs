use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled, WeakEntity, div,
};
use soular_analysis::{BridgeBuffKind, MatchEventKind, MatchTeam, Player};

use super::EventType;
use crate::artwork::ReplayGlyph;
use crate::format::{Clock, Count};
use crate::replay::dashboard::Dashboard;
use crate::replay::layout::{name_label, player_row_insets};
use crate::replay::marker_geometry::MarkerSurface;
use crate::replay::model::events::{EventRole, TranscriptEvent};
use crate::replay::model::{PreparedReplay, team_name};
use crate::replay::objective_markers::{ObjectiveArtwork, bridge_buff_icon, buff_name};
use crate::replay::selection::{Emphasis, Selection};
use crate::replay::team_label::team_marker;
use crate::theme::size::{EVENT_ROW_HEIGHT, INLINE_ICON, OBJECTIVE_ARTWORK, PORTRAIT, TEAM_SYMBOL};
use crate::theme::text::{TextRole, TextStyled as _};

pub(super) struct EventRow {
    pub(super) event: TranscriptEvent,
    pub(super) index: usize,
    pub(super) is_future: bool,
    pub(super) may_wrap: bool,
}

impl EventRow {
    pub(super) fn interactive(
        self,
        prepared: &PreparedReplay,
        selection: &Selection,
        dashboard: WeakEntity<Dashboard>,
        app: &App,
    ) -> Div {
        let event = self.event;
        div().w_full().child(
            self.render(prepared, selection, app)
                .on_click(move |_, _, app| {
                    let _ = dashboard.update(app, |view, cx| view.pin_tick(event.tick(), cx));
                }),
        )
    }

    fn render(self, prepared: &PreparedReplay, selection: &Selection, cx: &App) -> Button {
        let index = self.index;
        let tick = self.event.tick();
        let prefix = match EventType::from(self.event) {
            EventType::Rift => Some("rift"),
            EventType::Rejuvenator => Some("rejuvenator"),
            EventType::Structures => Some("structure"),
            EventType::Victory => Some("victory"),
            EventType::Kill | EventType::BridgeBuff | EventType::SoulBag => None,
        };
        let key =
            move || prefix.map_or_else(|| index.to_string(), |kind| format!("{kind}-{}", tick.0));
        let details = EventDetails::from(self.event);
        let actor = details.actor.emphasis(selection).unwrap_or(Emphasis::Full);
        let target = details
            .target
            .as_ref()
            .and_then(|subject| subject.emphasis(selection));
        let event = if target == Some(Emphasis::Full) {
            Emphasis::Full
        } else {
            actor
        };
        let clock = Clock(prepared.elapsed_seconds(tick)).to_string();
        let event_cells = div()
            .flex_1()
            .min_w_0()
            .flex()
            .when(self.may_wrap, Styled::flex_wrap)
            .items_center()
            .gap_x(crate::theme::space::SECTION_GAP)
            .gap_y(crate::theme::space::ITEM_GAP)
            .child(details.actor.render("actor", key, prepared, actor, cx))
            .child(
                details
                    .action(cx)
                    .opacity(event.opacity())
                    .debug_selector(move || format!("transcript-action-{}", key())),
            )
            .children(details.target.as_ref().map(|subject| {
                subject.render("target", key, prepared, target.unwrap_or(event), cx)
            }));
        Button::new(("transcript-event", index))
            .cursor_pointer()
            .debug_selector(move || {
                if prefix.is_some() {
                    format!("transcript-{}", key())
                } else {
                    format!("transcript-event-{index}")
                }
            })
            .ghost()
            .rounded(crate::theme::border::SELECTABLE_ROW)
            .map(player_row_insets)
            .w_full()
            .h_auto()
            .min_h(EVENT_ROW_HEIGHT)
            .child(
                div()
                    .debug_selector(move || format!("transcript-content-{index}"))
                    .flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(crate::theme::space::SECTION_GAP)
                    .text_color(if self.is_future {
                        crate::theme::color::quiet_text()
                    } else {
                        cx.theme().foreground
                    })
                    .child(
                        div()
                            .debug_selector(move || format!("transcript-clock-{index}"))
                            .w(crate::theme::size::CLOCK_WIDTH)
                            .flex_none()
                            .opacity(event.opacity())
                            .text_role(TextRole::Clock)
                            .child(clock),
                    )
                    .child(event_cells),
            )
    }
}

struct EventDetails {
    actor: EventSubject,
    verb: &'static str,
    target: Option<EventSubject>,
}

impl EventDetails {
    fn action(&self, cx: &App) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::theme::space::ITEM_GAP)
            .px(crate::theme::space::SECTION_GAP)
            .py(crate::theme::space::ITEM_GAP)
            .rounded(crate::theme::border::SMALL_RADIUS)
            .bg(cx.theme().muted)
            .text_role(TextRole::Body)
            .text_color(cx.theme().muted_foreground)
            .child(self.verb)
            .children(self.target.is_some().then(|| {
                Icon::new(IconName::ArrowRight)
                    .size(INLINE_ICON)
                    .text_color(cx.theme().foreground)
            }))
    }

    #[cfg(test)]
    fn description(&self, prepared: &PreparedReplay) -> String {
        let actor = self.actor.label(prepared);
        let verb = self.verb;
        self.target.as_ref().map_or_else(
            || format!("{actor} {verb}"),
            |target| format!("{actor} {verb} {}", target.label(prepared)),
        )
    }
}

impl From<TranscriptEvent> for EventDetails {
    fn from(event: TranscriptEvent) -> Self {
        match event {
            TranscriptEvent::Action(event) => Self::from(event.kind),
            TranscriptEvent::Victory { winner, .. } => Self {
                actor: EventSubject::Team(winner),
                verb: "won the match",
                target: None,
            },
            TranscriptEvent::RejuvenatorDescending(_) => Self {
                actor: EventSubject::Glyph {
                    icon: ReplayGlyph::RejuvenatorCrystal,
                    label: "Rejuvenator".into(),
                },
                verb: "dropped",
                target: None,
            },
            TranscriptEvent::StructureDestroyed(target) => {
                let role = target.role;
                let label = target.lane.map_or_else(
                    || role.label().into(),
                    |lane| format!("{lane} {}", role.label()).into(),
                );
                Self {
                    actor: EventSubject::Team(target.owner.opponent()),
                    verb: "destroyed",
                    target: Some(EventSubject::Structure {
                        role,
                        owner: target.owner,
                        label,
                    }),
                }
            }
        }
    }
}

impl From<MatchEventKind> for EventDetails {
    fn from(kind: MatchEventKind) -> Self {
        use EventSubject::{BridgeBuff, Glyph, Hero, Team, Text};

        let player =
            |player: Option<Player>| player.map_or_else(|| Text("Unknown player".into()), Hero);
        let (actor, verb, target) = match kind {
            MatchEventKind::HeroKilled {
                victim,
                killer: Some(killer),
            } => (Hero(killer), "killed", Some(Hero(victim))),
            MatchEventKind::HeroKilled {
                victim,
                killer: None,
            } => (Hero(victim), "died", None),
            MatchEventKind::BridgeBuffPickedUp { player, buff } => {
                (Hero(player), "picked up", Some(BridgeBuff(buff)))
            }
            MatchEventKind::SoulBagPickedUp {
                player: subject,
                souls,
            } => (
                player(subject),
                "picked up",
                Some(Glyph {
                    icon: ReplayGlyph::Souls,
                    label: souls.map_or_else(
                        || "Soul bag".into(),
                        |souls| format!("Soul bag, {} souls", Count(souls.into())).into(),
                    ),
                }),
            ),
            MatchEventKind::RejuvenatorClaimed { player: subject } => (
                player(subject),
                "broke",
                Some(Glyph {
                    icon: ReplayGlyph::RejuvenatorCrystal,
                    label: "Rejuvenator crystal".into(),
                }),
            ),
            MatchEventKind::RiftWon { team } => (
                Team(team),
                "won",
                Some(Glyph {
                    icon: ReplayGlyph::Rift,
                    label: "Rift".into(),
                }),
            ),
        };
        Self {
            actor,
            verb,
            target,
        }
    }
}

enum EventSubject {
    Hero(Player),
    Team(MatchTeam),
    BridgeBuff(BridgeBuffKind),
    Glyph {
        icon: ReplayGlyph,
        label: SharedString,
    },
    Structure {
        role: EventRole,
        owner: MatchTeam,
        label: SharedString,
    },
    Text(SharedString),
}

impl EventSubject {
    fn emphasis(&self, selection: &Selection) -> Option<Emphasis> {
        match self {
            Self::Hero(player) => Some(selection.emphasis(player.lobby_player_slot)),
            Self::Team(team) if selection.is_focused(team.opponent()) => Some(Emphasis::Muted),
            Self::Team(_)
            | Self::BridgeBuff(_)
            | Self::Glyph { .. }
            | Self::Structure { .. }
            | Self::Text(_) => None,
        }
    }

    fn label<'subject>(
        &'subject self,
        prepared: &'subject PreparedReplay,
    ) -> std::borrow::Cow<'subject, str> {
        match self {
            Self::Hero(player) => prepared.player_name(player.lobby_player_slot),
            Self::Team(team) => team_name(*team).into(),
            Self::BridgeBuff(buff) => buff_name(*buff).into(),
            Self::Glyph { label, .. } | Self::Structure { label, .. } | Self::Text(label) => {
                label.as_str().into()
            }
        }
    }

    fn render(
        &self,
        role: &'static str,
        key: impl Fn() -> String + Copy + 'static,
        prepared: &PreparedReplay,
        emphasis: Emphasis,
        cx: &App,
    ) -> Div {
        let icon = match self {
            Self::Hero(player) => prepared
                .named_player(player.lobby_player_slot)
                .map(|entry| {
                    entry
                        .portraits
                        .icon("transcript", &entry.name, emphasis)
                        .debug_selector(move || format!("transcript-{role}-portrait-{}", key()))
                }),
            Self::Team(team) => {
                let team = *team;
                Some(
                    team_marker(team, emphasis.color(crate::theme::color::team(team).accent))
                        .size(TEAM_SYMBOL)
                        .debug_selector(move || format!("transcript-team-marker-{}", key())),
                )
            }
            Self::BridgeBuff(buff) => prepared.artwork.and_then(|artwork| {
                let icon = bridge_buff_icon(*buff);
                Some(
                    div()
                        .debug_selector(move || format!("transcript-objective-{icon:?}"))
                        .size(OBJECTIVE_ARTWORK)
                        .flex_none()
                        .child(ObjectiveArtwork::new(artwork, icon)?.render(
                            OBJECTIVE_ARTWORK,
                            emphasis,
                            cx,
                        )),
                )
            }),
            Self::Glyph { icon, .. } => {
                let icon = *icon;
                let side = if icon == ReplayGlyph::RejuvenatorCrystal {
                    PORTRAIT
                } else {
                    OBJECTIVE_ARTWORK
                };
                Some(
                    div()
                        .debug_selector(move || format!("transcript-objective-{icon:?}"))
                        .size(side)
                        .flex_none()
                        .child(ObjectiveArtwork::Glyph(icon).render(side, emphasis, cx)),
                )
            }
            Self::Structure { role, owner, .. } => role.icon(Some(*owner)).map(|icon| {
                let side = icon.transcript_size();
                div()
                    .debug_selector(move || format!("transcript-target-symbol-{}", key()))
                    .size(side)
                    .flex_none()
                    .child(icon.render(
                        side,
                        emphasis.color(crate::theme::color::team(*owner).accent),
                        MarkerSurface::Transcript,
                    ))
            }),
            Self::Text(_) => None,
        };
        div()
            .debug_selector(move || format!("transcript-{role}-{}", key()))
            .flex()
            .opacity(emphasis.opacity())
            .min_w_0()
            .max_w_full()
            .items_center()
            .gap(crate::theme::space::SECTION_GAP)
            .children((!matches!(self, Self::Text(_))).then(|| {
                div()
                    .flex_none()
                    .size(PORTRAIT)
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(icon)
            }))
            .child(
                name_label(self.label(prepared).into_owned())
                    .debug_selector(move || format!("transcript-{role}-name-{}", key())),
            )
    }
}

#[cfg(test)]
pub(in crate::replay) fn named_heroes(
    event: TranscriptEvent,
) -> [Option<soular_analysis::LobbyPlayerSlot>; 2] {
    let details = EventDetails::from(event);
    [Some(&details.actor), details.target.as_ref()].map(|subject| match subject {
        Some(EventSubject::Hero(player)) => Some(player.lobby_player_slot),
        Some(
            EventSubject::Team(_)
            | EventSubject::BridgeBuff(_)
            | EventSubject::Glyph { .. }
            | EventSubject::Structure { .. }
            | EventSubject::Text(_),
        )
        | None => None,
    })
}

#[cfg(test)]
mod tests {
    use soular_corpus::Corpus;
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn the_win_names_the_recorded_winner() -> TestResult {
        let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
            return Ok(());
        };
        let prepared = crate::replay::tests::shared_replay(&recording)?.replay;
        let event = *prepared.transcript.last().ok_or("missing match win")?;
        assert_eq!(
            EventDetails::from(event).description(&prepared),
            "Amber Hand won the match"
        );
        Ok(())
    }

    #[test]
    fn structure_rows_credit_the_attacking_team_and_name_the_destroyed_objective() -> TestResult {
        let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
            return Ok(());
        };
        let prepared = crate::replay::tests::shared_replay(&recording)?.replay;
        let description = |tick| -> TestResult<String> {
            let row = prepared
                .transcript
                .iter()
                .copied()
                .find(|event| {
                    event.tick().0 == tick && EventType::from(*event) == EventType::Structures
                })
                .ok_or("missing structure loss")?;
            Ok(EventDetails::from(row).description(&prepared))
        };
        assert_eq!(
            description(205_760)?,
            "Sapphire Flame destroyed Patron phase one"
        );
        assert_eq!(
            description(231_434)?,
            "Amber Hand destroyed Patron phase one"
        );
        for (tick, owner, glyph) in [
            (205_760, MatchTeam::Amber, ReplayGlyph::HiddenKing),
            (231_434, MatchTeam::Sapphire, ReplayGlyph::Archmother),
        ] {
            let expected = Some(crate::replay::objective_markers::EventIcon::Glyph(glyph));
            let marker = prepared
                .events
                .iter()
                .find(|event| event.tick.0 == tick && event.role == EventRole::Patron)
                .ok_or("missing Patron marker")?;
            assert_eq!(marker.owner, Some(owner));
            assert_eq!(marker.role.icon(marker.owner), expected);
            let target = prepared
                .transcript
                .iter()
                .copied()
                .find_map(|event| match event {
                    TranscriptEvent::StructureDestroyed(target) if target.tick.0 == tick => {
                        Some(target)
                    }
                    TranscriptEvent::Action(_)
                    | TranscriptEvent::RejuvenatorDescending(_)
                    | TranscriptEvent::Victory { .. }
                    | TranscriptEvent::StructureDestroyed(_) => None,
                })
                .ok_or("missing destroyed Patron")?;
            assert_eq!(target.role.icon(Some(target.owner)), expected);
        }
        if prepared.artwork.is_some() {
            assert_eq!(description(22_349)?, "Amber Hand destroyed York Guardian");
            assert_eq!(description(53_069)?, "Amber Hand destroyed York Walker");
            assert_eq!(
                description(117_362)?,
                "Sapphire Flame destroyed York Base Guardian"
            );
            assert!(description(163_251)?.ends_with("Shrine"));
        } else {
            assert_eq!(description(53_069)?, "Amber Hand destroyed Walker");
        }
        Ok(())
    }
}
