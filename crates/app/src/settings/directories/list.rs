use std::num::NonZeroUsize;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _,
    Window, div,
};

use super::super::directory::directory_row;
use super::WatchedDirectories;
use crate::storage::watched::{self, Directory, State};
use crate::table::{self, Column, Query, Sort, Table, pagination};
use crate::theme::{self, space};

const DIRECTORIES_PER_PAGE: NonZeroUsize = NonZeroUsize::new(10).unwrap();

pub(super) struct DirectoryList {
    page: usize,
    sort: Sort<Field>,
}

impl Default for DirectoryList {
    fn default() -> Self {
        Self {
            page: 0,
            sort: Sort {
                column: Field::Path,
                is_descending: false,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Path,
}

impl WatchedDirectories {
    pub(super) fn directory_list(
        &mut self,
        state: &State,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if state.directories.is_empty() {
            self.list.page = 0;
            return None;
        }
        let query = Query::new(self.list.page, self.list.sort);
        let (page, entries) = query.in_memory(
            &state.directories,
            DIRECTORIES_PER_PAGE,
            |Field::Path, entry, term| entry.path.to_string_lossy().to_lowercase().contains(term),
            |Field::Path, left, right| {
                query
                    .sort
                    .compare(right.is_automatic, left.is_automatic)
                    .then_with(|| left.path.cmp(&right.path))
            },
        );
        self.list.page = page;
        let table = Table::new("directory", [Column::new(Field::Path, "path", "Directory")]);
        let header = table.sortable(
            query.sort,
            |view, sort, cx| {
                view.list.sort = sort;
                view.list.page = 0;
                cx.notify();
            },
            cx,
        );
        let height = table::row_height(window);
        let rows =
            entries.rows.iter().enumerate().map(|(index, directory)| {
                self.watch_row(index, directory, state, cx).min_h(height)
            });
        let pages = pagination(
            "directory",
            page,
            &entries,
            |view, next, _| view.list.page = next,
            cx,
        );
        Some(
            div()
                .debug_selector(|| "directory-list".into())
                .flex()
                .flex_col()
                .min_w_0()
                .child(header)
                .children(rows)
                .child(pages.pt(space::SECTION_GAP)),
        )
    }

    fn watch_row(
        &self,
        index: usize,
        directory: &Directory,
        state: &State,
        cx: &Context<Self>,
    ) -> Div {
        directory_row(
            SharedString::from(format!("directory-{}", directory.id)),
            directory.path.display().to_string().into(),
            cx,
        )
        .debug_selector(move || format!("directory-path-{index}"))
        .when(!directory.is_automatic, |row| {
            row.child(
                remove_button(index, directory, cx)
                    .when(self.is_locked(state, cx), theme::disabled_button),
            )
        })
    }
}

fn remove_button(index: usize, directory: &Directory, cx: &App) -> Button {
    let id = directory.id.clone();
    theme::icon_button(
        SharedString::from(format!("remove-directory-{id}")),
        IconName::Trash,
        theme::ButtonRole::Ordinary,
        cx,
    )
    .debug_selector(move || format!("remove-directory-{index}"))
    .accessibility_label("Stop watching this directory")
    .tooltip("Stop watching this directory. Replay files and saved matches are kept.")
    .on_click(move |_, _, cx| watched::remove(cx, id.clone()))
}
