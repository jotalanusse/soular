use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    select::{SearchableVec, Select, SelectItem, SelectState},
};
use gpui_kit::{
    App, AppContext as _, Bounds, Context, Div, DragMoveEvent, Entity, InteractiveElement as _,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Render, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, px, relative,
};

use soular_analysis::GameTick;

use super::charts::PlotHost as _;
use crate::format::Clock;
use crate::shortcuts::PlaybackCommand;
use crate::theme::size;
use crate::theme::text::{TextRole, TextStyled as _};

use super::dashboard::Dashboard;
use super::event_overlay::{self, EventTrack};
use super::model::{MatchTime, PreparedReplay};
use super::time_axis::TimeAxis;
use super::transport::{PlaybackSpeed, SeekSurface, Transport};

const RAIL_OFFSET: Pixels = event_overlay::PLAYBACK_ANNOTATION_HEIGHT;

pub(super) type SpeedItems = SearchableVec<PlaybackSpeed>;

impl SelectItem for PlaybackSpeed {
    type Value = Self;

    fn title(&self) -> SharedString {
        self.label().into()
    }

    fn value(&self) -> &Self::Value {
        self
    }
}

struct SeekDrag;

impl Render for SeekDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div()
    }
}

pub(super) fn speed_state(
    window: &mut Window,
    cx: &mut Context<Dashboard>,
) -> Entity<SelectState<SpeedItems>> {
    let selected = PlaybackSpeed::ALL
        .iter()
        .position(|&speed| speed == PlaybackSpeed::default())
        .map(gpui_kit::component::IndexPath::new);
    cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(PlaybackSpeed::ALL.to_vec()),
            selected,
            window,
            cx,
        )
    })
}

pub(super) fn transport_bar(
    prepared: &PreparedReplay,
    transport: &Transport,
    speed: &Entity<SelectState<SpeedItems>>,
    seek: Stateful<Div>,
    cx: &Context<Dashboard>,
) -> Div {
    let tick = transport.tick(prepared.time);
    let control = size::CONTROL.to_pixels(cx.theme().font_size);
    let (play_icon, play_label) = if transport.is_playing() {
        (IconName::Pause, "Pause")
    } else {
        (IconName::Play, "Play")
    };
    crate::theme::card(cx)
        .py(crate::theme::space::SECTION_GAP)
        .debug_selector(|| "replay-playback-card".to_owned())
        .flex()
        .flex_wrap()
        .items_start()
        .gap(crate::theme::space::SECTION_GAP)
        .child(
            div()
                .flex()
                .flex_none()
                .mt(RAIL_OFFSET - control / 2.)
                .h(control)
                .items_center()
                .gap(crate::theme::space::ITEM_GAP)
                .child(transport_button(
                    "replay-play-pause",
                    play_icon,
                    SharedString::from(play_label),
                    PlaybackCommand::Toggle,
                    cx,
                ))
                .child(transport_button(
                    "replay-rewind",
                    IconName::RotateCcw,
                    PlaybackCommand::Rewind.label(),
                    PlaybackCommand::Rewind,
                    cx,
                ))
                .child(transport_button(
                    "replay-fast-forward",
                    IconName::RotateCw,
                    PlaybackCommand::Forward.label(),
                    PlaybackCommand::Forward,
                    cx,
                ))
                .child(
                    div()
                        .debug_selector(|| "replay-speed".to_owned())
                        .w(size::SPEED_PICKER_WIDTH)
                        .child(
                            crate::theme::picker_trigger(
                                Select::new(speed).with_size(size::PICKER),
                                cx,
                            )
                            .id("replay-speed")
                            .menu_width(size::SPEED_MENU_WIDTH),
                        ),
                ),
        )
        .child(match_clock(prepared, tick, cx))
        .child(seek)
}

pub(super) fn time_at_pointer(time: MatchTime, bounds: Bounds<Pixels>, x: Pixels) -> GameTick {
    if bounds.size.width <= px(0.) {
        return time.start;
    }
    time.tick_at_fraction(f64::from((x - bounds.left()) / bounds.size.width))
}

pub(super) fn seek_slider(
    prepared: &PreparedReplay,
    tick: GameTick,
    markers: &Rc<EventTrack>,
    cx: &Context<Dashboard>,
) -> Stateful<Div> {
    let time = prepared.time;
    let bounds = Rc::new(Cell::new(None));
    let hover_bounds = Rc::clone(&bounds);
    let press_bounds = Rc::clone(&bounds);
    let drag_bounds = Rc::clone(&bounds);
    let position = fraction(time, tick);
    div()
        .id("replay-seek")
        .debug_selector(|| "replay-seek".to_owned())
        .relative()
        .h(RAIL_OFFSET + size::SEEK_HANDLE + super::time_axis::height(cx))
        .flex_1()
        .min_w(size::SPEED_PICKER_MIN_WIDTH)
        .rounded(crate::theme::border::SMALL_RADIUS)
        .cursor_pointer()
        .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
            if !hovered {
                view.leave_plot(SeekSurface::Timeline, cx);
            }
        }))
        .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
            if let Some(area) = hover_bounds.get() {
                view.preview_tick(
                    SeekSurface::Timeline,
                    time_at_pointer(time, area, event.position.x),
                    cx,
                );
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                if let Some(area) = press_bounds.get() {
                    view.scrub_tick(
                        SeekSurface::Timeline,
                        time_at_pointer(time, area, event.position.x),
                        cx,
                    );
                }
            }),
        )
        .on_drag(SeekDrag, |_, _, _, cx| cx.new(|_| SeekDrag))
        .on_drag_move(
            cx.listener(move |view, event: &DragMoveEvent<SeekDrag>, _, cx| {
                if let Some(area) = drag_bounds.get() {
                    view.scrub_tick(
                        SeekSurface::Timeline,
                        time_at_pointer(time, area, event.event.position.x),
                        cx,
                    );
                }
            }),
        )
        .child(track(bounds, position, time, markers, cx))
        .child(
            div()
                .absolute()
                .top(RAIL_OFFSET + size::SEEK_HANDLE)
                .left_0()
                .right_0()
                .child(TimeAxis::Timeline(cx.weak_entity()).replay(prepared, cx)),
        )
}

fn match_clock(prepared: &PreparedReplay, tick: GameTick, cx: &App) -> Div {
    let rem_size = cx.theme().font_size;
    let paused = prepared.is_paused_at(tick);
    let mut lines = TextRole::Clock.line_height().to_pixels(rem_size);
    if paused {
        lines += TextRole::Note.line_height().to_pixels(rem_size);
    }
    let height = lines.max(size::CONTROL.to_pixels(rem_size));
    div()
        .debug_selector(|| "match-clock".to_owned())
        .flex_none()
        .mt(RAIL_OFFSET - height / 2.)
        .h(height)
        .flex()
        .flex_col()
        .justify_center()
        .w(size::CLOCK_WIDTH)
        .text_center()
        .text_role(TextRole::Clock)
        .child(
            div()
                .debug_selector(|| "match-clock-time".into())
                .child(Clock(prepared.elapsed_seconds(tick)).to_string()),
        )
        .children(paused.then(|| {
            div()
                .debug_selector(|| "match-clock-paused".into())
                .text_role(TextRole::Note)
                .child("Paused")
        }))
}

fn transport_button(
    id: &'static str,
    icon: IconName,
    label: SharedString,
    command: PlaybackCommand,
    cx: &Context<Dashboard>,
) -> impl gpui_kit::IntoElement + use<> {
    div()
        .id(label.clone())
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
        })
        .child(
            crate::theme::icon_button(id, icon, crate::theme::ButtonRole::Ordinary, cx)
                .debug_selector(move || id.to_owned())
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.playback_command(command, window, cx);
                })),
        )
}

fn track(
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    position: f32,
    time: MatchTime,
    markers: &Rc<EventTrack>,
    cx: &Context<Dashboard>,
) -> Div {
    let theme = cx.theme();
    div()
        .debug_selector(|| "replay-seek-track".to_owned())
        .absolute()
        .left_0()
        .right_0()
        .top_0()
        .bottom_0()
        .child(event_overlay::event_markers(
            Rc::clone(markers),
            time,
            SeekSurface::Timeline,
            cx,
        ))
        .child(
            div()
                .absolute()
                .left(event_overlay::EDGE_INSET)
                .right(event_overlay::EDGE_INSET)
                .top_0()
                .bottom_0()
                .child(
                    canvas(move |area, _, _| bounds.set(Some(area)), |_, (), _, _| {}).size_full(),
                )
                .child(
                    div()
                        .debug_selector(|| "replay-seek-rail".to_owned())
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(RAIL_OFFSET)
                        .mt(-size::SEEK_TRACK_HEIGHT / 2.)
                        .h(size::SEEK_TRACK_HEIGHT)
                        .rounded_full()
                        .bg(theme.border)
                        .child(
                            div()
                                .debug_selector(|| "replay-seek-progress".to_owned())
                                .h_full()
                                .w(relative(position))
                                .rounded_full()
                                .bg(theme.slider_bar),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "replay-seek-handle".to_owned())
                        .absolute()
                        .top(RAIL_OFFSET)
                        .left(relative(position))
                        .mt(-size::SEEK_HANDLE / 2.)
                        .ml(-size::SEEK_HANDLE / 2.)
                        .size(size::SEEK_HANDLE)
                        .rounded_full()
                        .bg(theme.foreground),
                ),
        )
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "GPUI draws positions with float32 precision"
)]
fn fraction(time: MatchTime, tick: GameTick) -> f32 {
    time.fraction(tick) as f32
}
