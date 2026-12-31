use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    sidebar::{SidebarItem as _, SidebarMenuItem},
};
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, StyleRefinement,
    Styled as _, Window, div,
};

use super::{Page, SidebarPreference, Workspace};
use crate::theme::size::{COLLAPSED_SIDEBAR_WIDTH, NAV_ICON, NAV_ROW_HEIGHT, WIDE_SIDEBAR_WIDTH};
use crate::theme::text::{TextRole, TextStyled as _};

impl Workspace {
    pub(super) fn sidebar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let collapsed = SidebarPreference::is_collapsed(cx);
        let width = if collapsed {
            COLLAPSED_SIDEBAR_WIDTH
        } else {
            WIDE_SIDEBAR_WIDTH
        };
        let (label, chevron) = if collapsed {
            ("Expand sidebar", IconName::ChevronRight)
        } else {
            ("Collapse sidebar", IconName::ChevronLeft)
        };
        let toggle = crate::theme::icon_button(
            "sidebar-toggle",
            chevron,
            crate::theme::ButtonRole::Ordinary,
            cx,
        )
        .debug_selector(|| "sidebar-toggle".into())
        .accessibility_label(label)
        .tooltip(label)
        .on_click(cx.listener(move |_, _, _, cx| {
            crate::storage::update(
                cx,
                &crate::configuration::Change::SidebarCollapsed(!collapsed),
            );
            cx.set_global(if collapsed {
                SidebarPreference::Expanded
            } else {
                SidebarPreference::Collapsed
            });
            cx.notify();
        }));
        let mut render_item = |page: Page| {
            let label = page.label();
            div()
                .debug_selector(move || format!("sidebar-{label}"))
                .flex_none()
                .w_full()
                .child(
                    self.navigation_item(page, cx)
                        .collapsed(collapsed)
                        .render(label, window, cx),
                )
        };
        let pages = Page::PRIMARY.map(&mut render_item);
        let about = render_item(Page::About);
        let theme = cx.theme();
        div()
            .id("workspace-navigation")
            .w(width)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(crate::theme::space::SECTION_GAP)
            .p(crate::theme::space::SECTION_GAP)
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                div()
                    .flex()
                    .h(NAV_ROW_HEIGHT)
                    .flex_none()
                    .items_center()
                    .child(toggle),
            )
            .children(pages)
            .child(
                div()
                    .mt_auto()
                    .w_full()
                    .debug_selector(|| "about".into())
                    .child(about),
            )
    }

    fn navigation_item(&self, page: Page, cx: &Context<Self>) -> SidebarMenuItem {
        SidebarMenuItem::new(page.label())
            .h(NAV_ROW_HEIGHT)
            .min_h(NAV_ROW_HEIGHT)
            .max_h(NAV_ROW_HEIGHT)
            .p(crate::theme::space::ITEM_GAP)
            .label_style(
                StyleRefinement::default()
                    .text_role(TextRole::Body)
                    .font_weight(FontWeight::NORMAL),
            )
            .cursor_pointer()
            .icon(
                Icon::new(page.icon())
                    .with_size(NAV_ICON)
                    .text_color(cx.theme().foreground),
            )
            .active(self.page == page)
            .on_click(
                cx.listener(move |workspace, _, window, cx| workspace.navigate(page, window, cx)),
            )
    }
}
