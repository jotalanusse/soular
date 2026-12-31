use gpui_kit::assets::IconName;
use gpui_kit::base::{
    Align, DeferredPopover, GlobalState, POPUP_PRIORITY, Placement, Positioner, Select,
};
use gpui_kit::base::{
    ElementExt as _,
    actions::{Cancel, Confirm, SelectDown, SelectUp},
};
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _, ThemeStyled as _,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    scroll::{ScrollableElement as _, Scrollbar},
    select::{Caret, SelectItem, SelectState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, Div, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, deferred, div,
};

use crate::theme::size::{
    PICKER_EMPTY_HEIGHT, PICKER_MENU_GAP, PICKER_MENU_MAX_HEIGHT, PICKER_MENU_WIDTH,
    PICKER_QUERY_HEIGHT, PICKER_ROW_HEIGHT, PICKER_WINDOW_MARGIN,
};
use crate::theme::space::{CARD_INSET, ITEM_GAP, SECTION_GAP};
use crate::theme::text::{TextRole, TextStyled as _};

const KEY_CONTEXT: &str = "Picker";

pub(crate) struct Changed;

pub(crate) enum Choices<T> {
    Single(T),
    Multiple(IconName, Vec<T>),
}

pub(crate) struct Picker<T> {
    label: &'static str,
    items: Vec<T>,
    choices: Choices<T>,
    query: Entity<InputState>,
    matches: Vec<usize>,
    group: Option<fn(T) -> &'static str>,
    cursor: usize,
    focus: FocusHandle,
    bounds: Bounds<Pixels>,
    open: Option<DeferredPopover>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl<T: SelectItem<Value = T> + Copy + PartialEq + 'static> Picker<T> {
    pub(crate) fn new(
        label: &'static str,
        hint: &str,
        items: Vec<T>,
        choices: Choices<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(hint.to_owned()));
        let focus = cx.focus_handle();
        let subscriptions = [
            cx.subscribe(&query, |view, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value();
                    view.matches = view
                        .items
                        .iter()
                        .enumerate()
                        .filter_map(|(index, item)| item.matches(&query).then_some(index))
                        .collect();
                    view.cursor = 0;
                    view.scroll.scroll_to_item(0);
                    cx.notify();
                }
            }),
            cx.on_blur(&query.focus_handle(cx), window, |view, _, cx| {
                if view.open.take().is_some() {
                    cx.notify();
                }
            }),
        ];
        Self {
            label,
            matches: (0..items.len()).collect(),
            group: None,
            items,
            choices,
            query,
            cursor: 0,
            focus,
            bounds: Bounds::default(),
            open: None,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn grouped_by(mut self, group: fn(T) -> &'static str) -> Self {
        self.group = Some(group);
        self
    }

    pub(crate) fn selected_value(&self) -> Option<T> {
        self.selected().first().copied()
    }

    pub(crate) fn selected(&self) -> &[T] {
        match &self.choices {
            Choices::Single(item) => std::slice::from_ref(item),
            Choices::Multiple(_, items) => items,
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            self.open = Some(GlobalState::register_deferred_popover(cx));
            self.query
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.matches = (0..self.items.len()).collect();
            self.cursor = self
                .selected()
                .first()
                .and_then(|first| self.items.iter().position(|item| item == first))
                .unwrap_or(0);
            self.scroll.scroll_to_item(self.cursor);
            self.query.focus_handle(cx).focus(window, cx);
        } else {
            self.open = None;
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.items[index];
        match &mut self.choices {
            Choices::Single(current) => {
                let changed = *current != item;
                *current = item;
                self.toggle(window, cx);
                if !changed {
                    return;
                }
            }
            Choices::Multiple(_, selected) => {
                if selected.contains(&item) {
                    selected.retain(|value| *value != item);
                } else {
                    selected.push(item);
                }
            }
        }
        cx.emit(Changed);
        cx.notify();
    }

    fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.cursor = self
            .cursor
            .saturating_add_signed(delta)
            .min(self.matches.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.cursor);
        cx.notify();
    }

    fn results(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        if self.matches.is_empty() {
            return empty_results(cx).into_any_element();
        }
        let query = self.query.read(cx).value();
        let rem = window.rem_size();
        let free_height =
            (window.viewport_size().height - self.bounds.bottom()).max(self.bounds.top());
        let row_height = PICKER_ROW_HEIGHT.to_pixels(rem);
        let max_height = (free_height
            - PICKER_WINDOW_MARGIN
            - PICKER_MENU_GAP
            - PICKER_QUERY_HEIGHT.to_pixels(rem))
        .clamp(row_height, PICKER_MENU_MAX_HEIGHT.to_pixels(rem));
        let scrolls = row_height * crate::theme::layout_count(self.matches.len()) > max_height;
        let rows = div()
            .id("options")
            .flex()
            .flex_col()
            .w_full()
            .when(scrolls, |el| {
                el.debug_selector(|| "picker-scrolling-options".into())
                    .max_h(max_height)
                    .pr(Scrollbar::width())
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
            })
            .children(self.matches.iter().enumerate().map(|(row, &index)| {
                let item = self.items[index];
                crate::theme::picker_option(ListItem::new(("option", index)), cx)
                    .debug_selector(move || format!("picker-option-{index}"))
                    .confirmed(self.selected().contains(&item))
                    .selected(row == self.cursor)
                    .check_icon(Icon::new(IconName::Check))
                    .flex_none()
                    .when(
                        row > 0
                            && self.group.is_some_and(|group| {
                                group(item) != group(self.items[self.matches[row - 1]])
                            }),
                        |option| option.border_t_1().border_color(cx.theme().border),
                    )
                    .child(item.render_highlighted(&query, window, cx))
                    .on_mouse_enter(cx.listener(move |picker, _, window, cx| {
                        if picker.cursor != row && !window.last_input_was_keyboard() {
                            picker.cursor = row;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(
                        cx.listener(move |picker, _, window, cx| picker.choose(index, window, cx)),
                    )
            }));
        div()
            .p(ITEM_GAP)
            .child(
                div()
                    .relative()
                    .child(rows)
                    .when(scrolls, |el| el.vertical_scrollbar(&self.scroll)),
            )
            .into_any_element()
    }

    fn menu(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = PICKER_MENU_WIDTH
            .to_pixels(window.rem_size())
            .max(self.bounds.size.width)
            .min(window.viewport_size().width - PICKER_WINDOW_MARGIN * 2.);
        let results = self.results(window, cx);
        let menu = div()
            .id("menu")
            .debug_selector(|| "picker-menu".into())
            .w(width)
            .popover_style(cx)
            .occlude()
            .key_context(KEY_CONTEXT)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|picker, _: &SelectDown, _, cx| picker.move_cursor(1, cx)))
            .on_action(cx.listener(|picker, _: &SelectUp, _, cx| picker.move_cursor(-1, cx)))
            .on_action(cx.listener(|picker, _: &Confirm, window, cx| {
                if let Some(&index) = picker.matches.get(picker.cursor) {
                    picker.choose(index, window, cx);
                }
            }))
            .on_action(cx.listener(|picker, _: &Cancel, window, cx| picker.toggle(window, cx)))
            .on_mouse_down_out(cx.listener(|picker, ev: &MouseDownEvent, window, cx| {
                if picker.open.is_some() && !picker.bounds.contains(&ev.position) {
                    picker.toggle(window, cx);
                }
            }))
            .child(
                div()
                    .px(CARD_INSET)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Input::new(&self.query)
                            .large()
                            .prefix(
                                Icon::new(IconName::Search)
                                    .size(crate::theme::size::INLINE_ICON)
                                    .text_color(cx.theme().foreground),
                            )
                            .cleanable(true)
                            .appearance(false)
                            .p_0(),
                    ),
            )
            .child(results);
        deferred(
            Positioner::side(self.bounds)
                .placement(Placement::Bottom)
                .align(Align::Start)
                .margin(PICKER_WINDOW_MARGIN)
                .offset(PICKER_MENU_GAP)
                .child(menu),
        )
        .with_priority(POPUP_PRIORITY)
    }
}

impl<T: SelectItem<Value = T> + Copy + 'static> EventEmitter<Changed> for Picker<T> {}

impl<T: SelectItem<Value = T> + PartialEq + Copy + 'static> Render for Picker<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.open.is_some();
        let theme = cx.theme();
        let (title, icon) = match &self.choices {
            Choices::Single(item) => (item.title(), None),
            Choices::Multiple(icon, _) => (SharedString::from(self.label), Some(*icon)),
        };
        let trigger = crate::theme::picker_trigger(div().id("trigger"), cx)
            .flex()
            .items_center()
            .gap(SECTION_GAP)
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.input)
            .text_role(TextRole::Body)
            .text_color(theme.foreground)
            .when_some(icon, |el, icon| {
                el.child(Icon::new(icon).size(crate::theme::size::INLINE_ICON))
            })
            .child(div().min_w_0().flex_1().truncate().child(title))
            .child(Caret::new(crate::theme::size::PICKER).text_color(theme.foreground))
            .on_click(cx.listener(move |picker, _, window, cx| picker.toggle(window, cx)))
            .on_prepaint({
                let entity = cx.entity();
                move |bounds, _, cx| entity.update(cx, |picker, _| picker.bounds = bounds)
            });
        Select::new("picker")
            .size_full()
            .open(open)
            .focus_handle(&self.focus)
            .content_focus_handle(&self.query.focus_handle(cx))
            .on_open_change({
                let entity = cx.entity();
                move |open, window, cx| {
                    entity.update(cx, |picker, cx| {
                        if open != picker.open.is_some() {
                            picker.toggle(window, cx);
                        }
                    });
                }
            })
            .child(trigger)
            .when(open, |root| root.child(self.menu(window, cx)))
    }
}

pub(crate) fn key_bindings() -> [KeyBinding; 4] {
    let context = Some(KEY_CONTEXT);
    [
        KeyBinding::new("up", SelectUp, context),
        KeyBinding::new("down", SelectDown, context),
        KeyBinding::new("enter", Confirm { secondary: false }, context),
        KeyBinding::new("escape", Cancel, context),
    ]
}

pub(crate) fn select_state<T: SelectItem<Value = T> + Copy + PartialEq + 'static>(
    items: &[T],
    initial: T,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SelectState<Vec<T>>> {
    let selected = items
        .iter()
        .position(|item| *item == initial)
        .map(IndexPath::new);
    cx.new(|cx| SelectState::new(items.to_vec(), selected, window, cx))
}

pub(crate) fn field<T: 'static>(
    id: &'static str,
    picker: &Entity<Picker<T>>,
    width: gpui_kit::Rems,
) -> Div
where
    Picker<T>: Render,
{
    div()
        .debug_selector(move || id.to_owned())
        .w(width)
        .max_w_full()
        .h(crate::theme::size::CONTROL)
        .child(picker.clone())
}

fn empty_results(cx: &App) -> impl IntoElement {
    div()
        .debug_selector(|| "picker-empty".into())
        .id("empty")
        .w_full()
        .h(PICKER_EMPTY_HEIGHT)
        .flex()
        .items_center()
        .justify_center()
        .child(crate::theme::empty_search_icon(cx))
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::select::SelectItem;
    use gpui_kit::{AppContext as _, Modifiers, SharedString, VisualTestContext, point, px};
    use soular_test_support::TestResult;

    use super::{Choices, Picker};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Letter {
        A,
        B,
    }

    impl SelectItem for Letter {
        type Value = Self;

        fn title(&self) -> SharedString {
            format!("{self:?}").into()
        }

        fn value(&self) -> &Self::Value {
            self
        }
    }

    #[test]
    fn hovering_a_checked_option_moves_the_highlight_and_click_toggles_only_that_option()
    -> TestResult {
        use crate::test_support::{
            assert_cursor, bounds, click, open_window, pixels, test_context,
        };
        use crate::theme;
        use gpui_kit::assets::IconName;
        use gpui_kit::component::ActiveTheme as _;

        let mut cx = test_context();
        let (window, picker) = open_window(&mut cx, |window, cx| {
            cx.new(|cx| {
                let letters = vec![Letter::A, Letter::B];
                Picker::new(
                    "Letters",
                    "Search",
                    letters.clone(),
                    Choices::Multiple(IconName::Layers, letters),
                    window,
                    cx,
                )
            })
        })?;
        let mut visual = VisualTestContext::from_window(window, &cx);
        visual.simulate_click(point(px(10.), px(10.)), Modifiers::default());
        cx.refresh()?;
        let row = bounds(&mut visual, "picker-option-1")?;
        let height = pixels(&mut visual, theme::size::PICKER_ROW_HEIGHT);
        assert!((row.size.height - height).abs() <= theme::border::HAIRLINE);
        assert_cursor(
            &mut visual,
            &mut cx,
            "picker-option-1",
            gpui::CursorStyle::PointingHand,
        )?;
        visual.update(|window, app| {
            let painted = window.pixel_snap_bounds(row).scale(window.scale_factor());
            assert!(window.painted_quads().iter().any(|quad| {
                quad.bounds == painted
                    && quad.background.as_solid() == Some(app.theme().list_active)
            }));
        });
        click(&mut visual, "picker-option-1")?;
        cx.refresh()?;
        cx.read(|app| assert_eq!(picker.read(app).selected(), &[Letter::A]));
        assert!(visual.debug_bounds("picker-menu").is_some());
        visual.simulate_keystrokes("escape");
        cx.refresh()?;
        assert!(visual.debug_bounds("picker-menu").is_none());
        Ok(())
    }

    #[test]
    fn down_and_enter_choose_in_an_open_picker_with_only_soulars_bindings() -> TestResult {
        let mut cx = crate::test_support::test_context();
        let (window, picker) = crate::test_support::open_window(&mut cx, |window, cx| {
            cx.new(|cx| {
                let letters = vec![Letter::A, Letter::B];
                Picker::new(
                    "Letter",
                    "Search",
                    letters,
                    Choices::Single(Letter::A),
                    window,
                    cx,
                )
            })
        })?;
        cx.update(|app| {
            app.clear_key_bindings();
            crate::app::bind_keys(app);
        });
        let mut visual = VisualTestContext::from_window(window, &cx);
        visual.simulate_click(point(px(10.), px(10.)), Modifiers::default());
        cx.refresh()?;
        visual.simulate_keystrokes("down enter");
        cx.refresh()?;
        let chosen = cx.read(|app| picker.read(app).selected_value());
        assert_eq!(chosen, Some(Letter::B));
        Ok(())
    }
}
