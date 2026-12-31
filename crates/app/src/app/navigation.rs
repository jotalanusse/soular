use std::collections::VecDeque;

use gpui_kit::{App, Context, NavigationDirection, Window};

use super::{Page, Workspace};
use crate::library::Location;

const HISTORY_LIMIT: usize = 100;

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<Destination>,
    forward: Vec<Destination>,
}

impl History {
    fn visit(&mut self, previous: Destination) {
        if self.back.len() == HISTORY_LIMIT {
            self.back.pop_front();
        }
        self.back.push_back(previous);
        self.forward.clear();
    }

    pub(super) fn visit_library(&mut self, previous: Location) {
        self.visit(Destination::library(previous));
    }

    fn travel(
        &mut self,
        direction: NavigationDirection,
        current: Destination,
    ) -> Option<Destination> {
        match direction {
            NavigationDirection::Back => {
                let target = self.back.pop_back()?;
                self.forward.push(current);
                Some(target)
            }
            NavigationDirection::Forward => {
                let target = self.forward.pop()?;
                self.back.push_back(current);
                Some(target)
            }
        }
    }
}

struct Destination {
    page: Page,
    location: Option<Location>,
}

impl Destination {
    fn library(location: Location) -> Self {
        Self {
            page: location.page(),
            location: Some(location),
        }
    }
}

impl Workspace {
    fn destination(&self, cx: &App) -> Destination {
        if matches!(self.page, Page::Matches | Page::Players) {
            Destination::library(self.library.read(cx).location(cx))
        } else {
            Destination {
                page: self.page,
                location: None,
            }
        }
    }

    pub(super) fn remember(&mut self, cx: &App) {
        self.history.visit(self.destination(cx));
    }

    pub(crate) fn navigate(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != page
            || (matches!(page, Page::Matches | Page::Players) && !self.library.read(cx).is_root())
        {
            self.remember(cx);
        }
        self.open_page(page, None, window, cx);
    }

    pub(super) fn travel(
        &mut self,
        direction: NavigationDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.about.read(cx).has_dialog() {
            return;
        }
        if let Some(target) = self.history.travel(direction, self.destination(cx)) {
            self.open_page(target.page, target.location, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Destination, HISTORY_LIMIT, History, NavigationDirection, Page};

    fn page(page: Page) -> Destination {
        Destination {
            page,
            location: None,
        }
    }

    #[test]
    fn history_discards_the_oldest_entry_and_keeps_the_full_forward_path() {
        let mut history = History::default();
        history.visit(page(Page::About));
        for _ in 0..HISTORY_LIMIT {
            history.visit(page(Page::Heroes));
        }
        for _ in 0..HISTORY_LIMIT {
            let previous = history.travel(NavigationDirection::Back, page(Page::Settings));
            assert!(previous.is_some_and(|target| target.page == Page::Heroes));
        }
        assert!(
            history
                .travel(NavigationDirection::Back, page(Page::Settings))
                .is_none()
        );
        for _ in 0..HISTORY_LIMIT {
            let next = history.travel(NavigationDirection::Forward, page(Page::Heroes));
            assert!(next.is_some_and(|target| target.page == Page::Settings));
        }
        assert!(
            history
                .travel(NavigationDirection::Forward, page(Page::Heroes))
                .is_none()
        );
    }
}
