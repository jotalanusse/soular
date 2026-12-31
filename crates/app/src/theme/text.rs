use std::sync::LazyLock;

use gpui_kit::{FontFeatures, FontWeight, Rems, Styled};

use super::rem;

const DEFAULT_LINE_HEIGHT: f32 = std::f32::consts::GOLDEN_RATIO;

pub(crate) static TABULAR_FIGURES: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(std::sync::Arc::new(vec![("tnum".to_owned(), 1)])));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextRole {
    Screen,
    Panel,
    Group,
    Body,
    Figure,
    Note,
    Clock,
}

impl TextRole {
    pub(crate) const fn size(self) -> Rems {
        match self {
            Self::Screen => rem(26.),
            Self::Panel => rem(18.),
            Self::Group => rem(16.),
            Self::Body => rem(15.),
            Self::Figure | Self::Clock => rem(14.),
            Self::Note => rem(13.),
        }
    }

    pub(crate) const fn line_height(self) -> Rems {
        match self.own_line_height() {
            Some(height) => height,
            None => Rems(self.size().0 * DEFAULT_LINE_HEIGHT),
        }
    }

    const fn own_line_height(self) -> Option<Rems> {
        match self {
            Self::Group => Some(rem(22.)),
            Self::Screen | Self::Panel | Self::Body | Self::Figure | Self::Note | Self::Clock => {
                None
            }
        }
    }

    pub(crate) const fn weight(self) -> Option<FontWeight> {
        match self {
            Self::Screen | Self::Panel | Self::Group => Some(FontWeight::SEMIBOLD),
            Self::Body | Self::Figure | Self::Note | Self::Clock => None,
        }
    }
}

pub(crate) trait TextStyled: Styled + Sized {
    fn text_role(self, role: TextRole) -> Self {
        let mut styled = self.text_size(role.size());
        if let Some(weight) = role.weight() {
            styled = styled.font_weight(weight);
        }
        match role.own_line_height() {
            Some(height) => styled.line_height(height),
            None => styled,
        }
    }
}

impl<T: Styled> TextStyled for T {}
