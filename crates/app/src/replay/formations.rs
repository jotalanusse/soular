mod controls;
mod geometry;

use gpui_kit::base::Toggle;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    Axis, Context, Div, Hsla, InteractiveElement as _, ParentElement as _, PathBuilder, Pixels,
    Point, Stateful, Styled as _, Window, canvas, div,
};
use soular_analysis::{GameTick, MatchTeam};

use self::controls::Controls;
use self::geometry::{Hexagon, LabelSide, VERTICES, Vertex};
use super::dashboard::Dashboard;
use super::layout::{name_label, note_text, panel, team_divider};
use super::model::proximity::{Formation, Radius};
use super::model::{NamedPlayer, PreparedReplay};
use super::selection::{Emphasis, Selection};
use super::team_label::TeamToggle;
use crate::theme::{border, color, size, space};

pub(super) struct Formations {
    controls: Controls,
}

impl Formations {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Dashboard>) -> Self {
        Self {
            controls: Controls::new(window, cx),
        }
    }

    pub(super) fn render(
        &self,
        replay: &PreparedReplay,
        tick: GameTick,
        selection: &Selection,
        width: Pixels,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let Some(teams) = &replay.formations else {
            return panel("formations", "Formations", None, cx)
                .child(note_text("Player positions unavailable", cx));
        };
        let rem = cx.theme().font_size;
        let inner = width - (space::CARD_INSET.to_pixels(rem) + border::HAIRLINE) * 2.;
        let half = (inner - border::HAIRLINE) / 2. - space::SECTION_GAP.to_pixels(rem);
        let stacked = half < size::MIN_FORMATION_WIDTH.to_pixels(rem);
        let diagram = Diagram {
            layout: Hexagon::new(if stacked { inner } else { half }, rem),
            now: replay.clock().game_time_at(tick),
            window_seconds: self.controls.seconds(cx),
            radius: self.controls.radius(cx),
            selection,
            roster: &replay.roster,
        };
        let mut row = div().flex().gap(space::SECTION_GAP);
        let divider = if stacked {
            row = row.flex_col();
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
        let [amber, sapphire] =
            MatchTeam::ALL.map(|team| diagram.team(team, &teams[team.index()], cx));
        panel(
            "formations",
            "Formations",
            Some(self.controls.render(cx)),
            cx,
        )
        .child(
            row.child(amber)
                .child(team_divider(divider, cx))
                .child(sapphire),
        )
    }
}

struct Diagram<'a> {
    layout: Hexagon,
    now: f32,
    window_seconds: f32,
    radius: Radius,
    selection: &'a Selection,
    roster: &'a [NamedPlayer],
}

impl Diagram<'_> {
    fn team(
        &self,
        team: MatchTeam,
        formation: &Formation,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let column = div()
            .id(("formation-team", team.index()))
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .items_center()
            .gap(space::ITEM_GAP)
            .child(TeamToggle::new(
                "formations",
                team,
                self.selection,
                cx.weak_entity(),
            ));
        if formation.members.len() != VERTICES {
            return column.child(note_text("Six players required", cx));
        }
        let players: [_; VERTICES] =
            std::array::from_fn(|index| &self.roster[formation.members[index]]);
        let links = self.links(formation, &players, team);
        let layer = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                for link in links {
                    link.paint(bounds.origin, window);
                }
            },
        )
        .absolute()
        .inset_0();
        let plot = div()
            .relative()
            .debug_selector(move || format!("formation-plot-{}", team.index()))
            .w(self.layout.width)
            .h(self.layout.height)
            .child(layer)
            .children(
                players
                    .iter()
                    .zip(&self.layout.vertices)
                    .map(|(player, vertex)| self.player(player, vertex, cx)),
            );
        column.child(plot)
    }

    fn links(
        &self,
        formation: &Formation,
        players: &[&NamedPlayer],
        team: MatchTeam,
    ) -> Vec<Connection> {
        let accent = color::team(team).accent;
        let mut links = Vec::with_capacity(formation.links.len());
        for link in &formation.links {
            let seconds = link.seconds(self.radius, self.now, self.window_seconds);
            if seconds <= 0. {
                continue;
            }
            let active = [link.first, link.second].into_iter().any(|index| {
                self.selection
                    .includes(players[index].player.lobby_player_slot)
            });
            let emphasis = if active {
                Emphasis::Full
            } else {
                Emphasis::Muted
            };
            let fraction = (seconds / self.window_seconds).min(1.);
            links.push(Connection {
                from: self.layout.vertices[link.first].center,
                to: self.layout.vertices[link.second].center,
                width: border::HAIRLINE
                    + (border::FORMATION_LINK_MAX - border::HAIRLINE) * fraction,
                color: emphasis.color(accent).opacity(emphasis.opacity()),
            });
        }
        links.sort_unstable_by(|a, b| a.color.a.total_cmp(&b.color.a));
        links
    }

    fn player(&self, player: &NamedPlayer, vertex: &Vertex, cx: &Context<Dashboard>) -> Div {
        let slot = player.player.lobby_player_slot;
        let emphasis = self.selection.emphasis(slot);
        let accent = emphasis.color(color::team(player.player.team).accent);
        let opacity = emphasis.opacity();
        let icon = player.portraits.icon("formation", &player.name, emphasis);
        let dashboard = cx.weak_entity();
        let badge = Toggle::new(("formation-player", slot.0))
            .debug_selector(move || format!("formation-icon-{}", slot.0))
            .pressed(self.selection.picked(slot))
            .cursor_pointer()
            .tab_stop(false)
            .on_change(move |_, _, _, app| {
                let _ = dashboard.update(app, |view, cx| view.toggle_hero(slot, cx));
            })
            .flex_none()
            .size(self.layout.icon_size)
            .rounded_full()
            .bg(cx.theme().group_box)
            .border_1()
            .border_color(accent.opacity(opacity))
            .child(icon.opacity(opacity));
        let name = name_label(player.name.clone())
            .debug_selector(move || format!("formation-name-{}", slot.0))
            .max_w_full()
            .text_color(cx.theme().foreground.opacity(opacity));
        let content = div()
            .debug_selector(move || format!("formation-player-{}", slot.0))
            .absolute()
            .left(vertex.bounds.left())
            .top(vertex.bounds.top())
            .flex()
            .w(vertex.bounds.size.width)
            .h(vertex.bounds.size.height)
            .items_center()
            .gap(space::ITEM_GAP);
        let content = match vertex.label {
            LabelSide::Above => content.flex_col_reverse(),
            LabelSide::Below => content.flex_col(),
            LabelSide::Left => content.flex_row_reverse(),
            LabelSide::Right => content,
        };
        content.child(badge).child(name)
    }
}

struct Connection {
    from: Point<Pixels>,
    to: Point<Pixels>,
    color: Hsla,
    width: Pixels,
}

impl Connection {
    fn paint(self, origin: Point<Pixels>, window: &mut Window) {
        let mut stroke = PathBuilder::stroke(self.width);
        stroke.move_to(origin + self.from);
        stroke.line_to(origin + self.to);
        if let Ok(path) = stroke.build() {
            window.paint_path(path, self.color);
        }
    }
}
