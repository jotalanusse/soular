use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{Context, ElementId, Styled as _};

use crate::theme::border;

pub(crate) enum RowAction<V: 'static, K> {
    Navigate(fn(&mut V, K, &mut Context<V>)),
    Select {
        selected: Option<K>,
        on_select: fn(&mut V, K, &mut Context<V>),
    },
}

impl<V: 'static, K: Clone + Eq + 'static> RowAction<V, K> {
    pub(crate) fn button(&self, id: impl Into<ElementId>, key: K, cx: &Context<V>) -> Button {
        let button = Button::new(id)
            .ghost()
            .cursor_pointer()
            .rounded(border::SELECTABLE_ROW)
            .w_full()
            .p_0()
            .h_auto();
        let (button, activate) = match self {
            Self::Navigate(open) => (button, *open),
            Self::Select {
                selected,
                on_select,
            } => (button.selected(selected.as_ref() == Some(&key)), *on_select),
        };
        button.on_click(cx.listener(move |view, _, _, cx| activate(view, key.clone(), cx)))
    }
}
