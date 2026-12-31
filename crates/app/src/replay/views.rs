pub(super) mod failure;
mod library;
mod loading;
use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{App, IntoElement, Pixels, Styled as _, svg};

use soular_analysis::MatchId;

use super::load::file_name;

pub(super) use library::library;
pub(super) use loading::loading;

pub(super) fn replay_title(match_id: Option<MatchId>, path: &Path) -> String {
    match_id.map_or_else(|| file_name(path), |match_id| format!("Match {match_id}"))
}

fn game_logo(size: Pixels, cx: &App) -> impl IntoElement {
    let color = cx.theme().foreground;
    match crate::artwork::desktop_icon(soular_game_data::DesktopIcon::GameLogo) {
        Some(path) => svg()
            .path(path)
            .size(size)
            .text_color(color)
            .into_any_element(),
        None => Icon::new(IconName::FilePlay)
            .with_size(size)
            .text_color(color)
            .into_any_element(),
    }
}
