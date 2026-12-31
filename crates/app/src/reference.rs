use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollHandle, Styled as _, Window, div,
};

use crate::replay::MetricDictionary;
use crate::theme::{self, space};

pub(crate) struct ReferencePage {
    tab: ReferenceTab,
    metrics: Entity<MetricDictionary>,
    shortcuts_scroll: ScrollHandle,
}

impl ReferencePage {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            tab: ReferenceTab::Metrics,
            metrics: cx.new(|cx| MetricDictionary::new(window, cx)),
            shortcuts_scroll: ScrollHandle::new(),
        }
    }
}

impl Render for ReferencePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = [
            (ReferenceTab::Metrics, "Metrics"),
            (ReferenceTab::Shortcuts, "Shortcuts"),
        ];
        let navigation = theme::page_tabs("reference-tabs", cx)
            .debug_selector(|| "reference-tabs".into())
            .w_full()
            .flex_none()
            .children(tabs.into_iter().enumerate().map(|(index, (tab, label))| {
                theme::page_tab(index, label, tab, self.tab, cx)
                    .set_position(index + 1, tabs.len())
                    .debug_selector(move || format!("reference-tab-{label}"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.tab = tab;
                        cx.notify();
                    }))
            }));
        let content = match self.tab {
            ReferenceTab::Metrics => self.metrics.clone().into_any_element(),
            ReferenceTab::Shortcuts => crate::scroll::page(
                "reference-shortcuts",
                &self.shortcuts_scroll,
                cx,
                |_, _, _, cx| crate::shortcuts::reference(cx),
            )
            .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(space::PAGE_INSET)
            .gap(space::SECTION_GAP)
            .child(navigation)
            .child(div().flex_1().min_h_0().child(content))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReferenceTab {
    Metrics,
    Shortcuts,
}
