mod pagination;
mod query;
mod row_action;
mod search;
mod sorting;

use std::num::NonZeroUsize;

use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::{
    App, Context, Div, InteractiveElement as _, ParentElement as _, Pixels, Rems, Styled as _,
    Window, div,
};

use crate::theme::{
    border, size, space,
    text::{TextRole, TextStyled as _},
};

pub(crate) use pagination::pagination;
pub(crate) use query::{Page, Query, Sort};
pub(crate) use row_action::RowAction;
pub(crate) use search::Search;

pub(crate) struct Column<C> {
    initial: Sort<C>,
    key: &'static str,
    title: &'static str,
    label: &'static str,
    width: Width,
    leading_gap: Rems,
    heading_inset: Rems,
    is_sortable: bool,
}

impl<C> Column<C> {
    pub(crate) fn new(column: C, key: &'static str, title: &'static str) -> Self {
        Self {
            initial: Sort {
                column,
                is_descending: false,
            },
            key,
            title,
            label: title,
            width: Width::Flexible,
            leading_gap: Rems::default(),
            heading_inset: Rems::default(),
            is_sortable: true,
        }
    }

    pub(crate) fn width(mut self, width: Rems) -> Self {
        self.width = Width::Fixed(width);
        self
    }

    pub(crate) fn min_width(mut self, width: Rems) -> Self {
        self.width = Width::Minimum(width);
        self
    }

    pub(crate) fn leading_gap(mut self, gap: Rems) -> Self {
        self.leading_gap = gap;
        self
    }

    pub(crate) fn heading_inset(mut self, inset: Rems) -> Self {
        self.heading_inset = inset;
        self
    }

    pub(crate) fn unsortable(mut self) -> Self {
        self.is_sortable = false;
        self
    }

    pub(crate) fn descending(mut self) -> Self {
        self.initial.is_descending = true;
        self
    }

    pub(crate) fn label(mut self, label: &'static str) -> Self {
        self.label = label;
        self
    }

    fn cell(&self) -> Div {
        let cell = div().flex().items_center().min_w_0().ml(self.leading_gap);
        match self.width {
            Width::Fixed(width) => cell.flex_none().w(width),
            Width::Flexible => cell.flex_1(),
            Width::Minimum(width) => cell.flex_grow(1.).flex_shrink_0().flex_basis(width),
        }
    }
}

pub(crate) struct Table<C> {
    id: &'static str,
    columns: Vec<Column<C>>,
    gap: Rems,
}

impl<C: Copy + Eq + 'static> Table<C> {
    pub(crate) fn new(id: &'static str, columns: impl IntoIterator<Item = Column<C>>) -> Self {
        Self {
            id,
            columns: columns.into_iter().collect(),
            gap: space::SECTION_GAP,
        }
    }

    pub(crate) fn column_gap(mut self, gap: Rems) -> Self {
        self.gap = gap;
        self
    }

    pub(crate) fn fits_panel(&self, width: Pixels, rem_size: Pixels) -> bool {
        let inset = space::CARD_INSET + space::ITEM_GAP;
        let fields = self.columns.iter().map(|column| {
            let width = match column.width {
                Width::Fixed(width) | Width::Minimum(width) => width,
                Width::Flexible => Rems::default(),
            };
            width + column.leading_gap + self.gap
        });
        let required = fields.fold(inset * 2., |sum, field| sum + field) - self.gap;
        required.to_pixels(rem_size) + border::HAIRLINE * 2. <= width
    }

    pub(crate) fn headings(&self) -> Div {
        let id = self.id;
        header()
            .gap(self.gap)
            .children(self.columns.iter().map(|column| {
                let key = column.key;
                column
                    .cell()
                    .debug_selector(move || format!("{id}-heading-{key}"))
                    .child(heading(column.title).id(key))
            }))
    }

    pub(crate) fn sortable<V: 'static>(
        &self,
        sort: Sort<C>,
        change: impl Fn(&mut V, Sort<C>, &mut Context<V>) + Copy + 'static,
        cx: &Context<V>,
    ) -> Div {
        header()
            .gap(self.gap)
            .children(self.columns.iter().map(|column| {
                if column.is_sortable {
                    column.sort_button(self.id, sort, change, cx)
                } else {
                    column.cell().child(heading(column.title).id(column.key))
                }
            }))
    }

    pub(crate) fn row(&self, cx: &App, mut render: impl FnMut(C, Div) -> Div) -> Div {
        row(cx).gap(self.gap).children(
            self.columns
                .iter()
                .map(|column| render(column.initial.column, column.cell())),
        )
    }
}

enum Width {
    Flexible,
    Fixed(Rems),
    Minimum(Rems),
}

pub(crate) fn header() -> Div {
    line()
        .min_h(size::COMPACT_CONTROL)
        .text_role(TextRole::Note)
}

#[track_caller]
pub(crate) fn heading(title: &'static str) -> Label {
    Label::new(title)
        .text_role(TextRole::Note)
        .min_w_0()
        .truncate()
}

pub(crate) fn row(cx: &App) -> Div {
    line()
        .min_h(size::PRIMARY_CONTROL)
        .py(space::ITEM_GAP)
        .border_t_1()
        .border_color(cx.theme().border)
        .text_role(TextRole::Figure)
}

pub(crate) fn row_height(window: &Window) -> Pixels {
    let rem_size = window.rem_size();
    let content = size::PORTRAIT.max(size::CONTROL.to_pixels(rem_size));
    (content + space::ITEM_GAP.to_pixels(rem_size) * 2. + border::HAIRLINE).ceil()
}

pub(crate) fn page_size(window: &Window) -> NonZeroUsize {
    let toolbar_height = size::CONTROL + space::SECTION_GAP;
    let row_height = row_height(window);
    let rem_size = window.rem_size();
    let inset = (space::PAGE_INSET + space::CARD_INSET).to_pixels(rem_size) + border::HAIRLINE;
    let header = size::COMPACT_CONTROL;
    let pager = space::SECTION_GAP + size::COMPACT_CONTROL;
    let available = window.viewport_size().height
        - inset * 2.
        - (toolbar_height + header + pager).to_pixels(rem_size);
    NonZeroUsize::new(usize::from(available.max(Pixels::ZERO)) / usize::from(row_height))
        .unwrap_or(NonZeroUsize::MIN)
}

fn line() -> Div {
    div()
        .flex()
        .items_center()
        .w_full()
        .min_w_0()
        .gap(space::SECTION_GAP)
        .px(space::ITEM_GAP)
}
