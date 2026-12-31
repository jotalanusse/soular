mod list;

use std::fmt::Display;

use gpui_kit::component::{ActiveTheme as _, label::Label, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div,
};
use soular_analysis::MatchTeam;

use super::model::{ReplayMap, server_region};
use super::records::SavedMatch;
use super::{Library, copy_identifier, line, panel};
use crate::database::replays::Recording;
use crate::format::{Clock, Count, MISSING, OrMissing, memory_size};
use crate::replay::{team_marker, team_name};
use crate::theme::{
    self, size, space,
    text::{TextRole, TextStyled as _},
};

impl Library {
    pub(super) fn match_information(
        &self,
        game: &SavedMatch,
        files: &[Recording],
        cx: &Context<Self>,
    ) -> Div {
        let header = line()
            .debug_selector(|| "match-summary-heading".into())
            .min_h(size::CONTROL)
            .flex_wrap()
            .justify_between()
            .child(
                copy_identifier::match_title("summary-id", game.match_id.0, cx)
                    .debug_selector(|| "summary-id".into())
                    .text_role(TextRole::Panel),
            )
            .child(self.watch_match(files, cx).text_role(TextRole::Note));
        let match_details = group([
            field("Winner", winner(game.winner, "summary"), cx),
            field("Map", map_label(&game.map).to_owned(), cx),
            field("Played", Label::new(self.dates.ago(game.started_at)), cx),
            field("Duration", Clock(game.duration_seconds()).to_string(), cx),
        ]);
        let server = game.server_name.as_deref();
        let server_name = div()
            .id("summary-server")
            .truncate()
            .child(server.unwrap_or(MISSING).to_owned())
            .when_some(server, |label, name| {
                let name = name.to_owned();
                label.tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
            });
        let environment = group([
            field(
                "Region",
                OrMissing(server.and_then(server_region)).to_string(),
                cx,
            ),
            field("Server", server_name, cx),
            field("Version", game.game_version.0.to_string(), cx),
            field("Build", OrMissing(game.build_number).to_string(), cx),
        ]);
        let interval = game.sample_interval_seconds;
        let ticks = div()
            .id("summary-ticks")
            .child(Count(game.tick_count).to_string())
            .tooltip(move |window, cx| {
                Tooltip::new(format!("Saved readings every {interval} s and at victory"))
                    .build(window, cx)
            });
        let file_size = self.recording(files, game).map_or_else(
            || MISSING.to_owned(),
            |file| memory_size(file.size_bytes.unsigned_abs()).to_string(),
        );
        let recording = group([
            field("Ticks", ticks, cx),
            field("Replay size", file_size, cx),
            field("Last opened", self.dates.ago(game.last_opened_at), cx),
            field(
                "Views",
                div()
                    .debug_selector(|| "summary-views".into())
                    .child(Label::new(Count(game.view_count).to_string())),
                cx,
            ),
        ]);
        panel(cx)
            .debug_selector(|| "match-summary".into())
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_grow(1.)
                    .gap(space::WIDE_GAP)
                    .children([match_details, environment, recording]),
            )
    }
}

fn group(fields: impl IntoIterator<Item = Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .flex_grow(1.)
        .flex_basis(size::MATCH_INFO_LABEL_WIDTH + space::SECTION_GAP + size::MATCH_WINNER_WIDTH)
        .children(fields)
}

fn field(label: &'static str, value: impl IntoElement, cx: &App) -> Div {
    line()
        .min_h(size::CONTROL)
        .flex_grow(1.)
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex_none()
                .w(size::MATCH_INFO_LABEL_WIDTH)
                .text_role(TextRole::Note)
                .text_color(cx.theme().muted_foreground)
                .child(Label::new(label)),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_role(TextRole::Figure)
                .child(value),
        )
}

fn winner(team: Option<MatchTeam>, scope: impl Display + 'static) -> Div {
    let Some(team) = team else {
        return div().child(MISSING);
    };
    line()
        .gap(space::ITEM_GAP)
        .child(
            team_marker(team, theme::color::team(team).accent)
                .debug_selector(move || format!("match-winner-{scope}-{}", team.index())),
        )
        .child(Label::new(team_name(team)).truncate())
}

fn map_label(map: &ReplayMap) -> &str {
    match map {
        ReplayMap::Start | ReplayMap::Midtown => "Midtown",
        ReplayMap::Unknown(name) => name,
        ReplayMap::Missing => MISSING,
    }
}
