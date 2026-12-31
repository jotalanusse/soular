use gpui_kit::base::Tabs;
use gpui_kit::{Context, InteractiveElement as _, ParentElement as _};

use super::{Dashboard, DashboardPage};
use crate::theme;

impl Dashboard {
    pub(super) fn tabs(&self, cx: &Context<Self>) -> Tabs {
        theme::page_tabs("replay-workspace-tab", cx)
            .debug_selector(|| "replay-tabs".into())
            .children(
                DashboardPage::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, page)| {
                        let label = page.label();
                        theme::page_tab(index, label, page, self.page, cx)
                            .debug_selector(move || format!("replay-tab-{label}"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.select_page(page, cx);
                            }))
                    }),
            )
    }
}
