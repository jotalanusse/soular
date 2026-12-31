use gpui_kit::base::Toggle;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::{
    App, Bounds, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder,
    Pixels, RenderOnce, Styled as _, ViewElement, WeakEntity, Window, canvas, div, fill, point,
};
use soular_analysis::MatchTeam;

use super::dashboard::Dashboard;
use super::model::team_name;
use super::selection::Selection;
use crate::theme::text::{TextRole, TextStyled as _};

pub(super) struct TeamToggle {
    scope: &'static str,
    team: MatchTeam,
    is_pressed: bool,
    is_disabled: bool,
    dashboard: WeakEntity<Dashboard>,
}

impl TeamToggle {
    pub(super) fn new(
        scope: &'static str,
        team: MatchTeam,
        selection: &Selection,
        dashboard: WeakEntity<Dashboard>,
    ) -> Self {
        Self {
            scope,
            team,
            is_pressed: selection.is_focused(team),
            is_disabled: false,
            dashboard,
        }
    }

    pub(super) const fn disabled(mut self) -> Self {
        self.is_disabled = true;
        self
    }
}

impl IntoElement for TeamToggle {
    type Element = ViewElement<Self>;

    fn into_element(self) -> Self::Element {
        ViewElement::new(self)
    }
}

impl RenderOnce for TeamToggle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            scope,
            team,
            is_pressed,
            is_disabled,
            dashboard,
        } = self;
        Toggle::new((scope, team.index()))
            .debug_selector(move || format!("{scope}-team-{}", team.index()))
            .pressed(is_pressed)
            .disabled(is_disabled)
            .relative()
            .rounded(crate::theme::border::SMALL_RADIUS)
            .min_h(crate::theme::size::CONTROL)
            .line_height(TextRole::Body.line_height())
            .cursor_pointer()
            .tab_stop(false)
            .child(team_label(scope, team, cx))
            .children(is_pressed.then(|| {
                div()
                    .debug_selector(move || format!("{scope}-team-selection-{}", team.index()))
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(crate::theme::border::TEAM_SELECTION)
                    .rounded_full()
                    .bg(crate::theme::color::team(team).accent)
            }))
            .on_change(move |_, _, _, app| {
                let _ = dashboard.update(app, |view, cx| view.focus_team(team, cx));
            })
    }
}

pub(super) fn paint_team_marker(
    team: MatchTeam,
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    match team {
        MatchTeam::Amber => {
            window.paint_quad(fill(bounds, color).corner_radii(bounds.size.width / 2.));
        }
        MatchTeam::Sapphire => {
            let center = bounds.center();
            let mut path = PathBuilder::fill();
            path.move_to(point(center.x, bounds.top()));
            path.line_to(point(bounds.right(), center.y));
            path.line_to(point(center.x, bounds.bottom()));
            path.line_to(point(bounds.left(), center.y));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
    }
}

pub(crate) fn team_marker(team: MatchTeam, color: Hsla) -> Div {
    div()
        .size(crate::theme::size::TEAM_MARKER)
        .flex_none()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| paint_team_marker(team, bounds, color, window),
            )
            .size_full(),
        )
}

pub(super) fn team_label(scope: &'static str, team: MatchTeam, cx: &App) -> Div {
    div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(crate::theme::space::ITEM_GAP)
        .text_role(TextRole::Body)
        .font_semibold()
        .text_color(cx.theme().foreground)
        .child(
            team_marker(team, crate::theme::color::team(team).accent)
                .debug_selector(move || format!("{scope}-team-marker-{}", team.index())),
        )
        .child(div().min_w_0().truncate().child(team_name(team)))
}
