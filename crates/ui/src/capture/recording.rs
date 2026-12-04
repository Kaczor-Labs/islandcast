// Ported from the Swift capture reference, ScreenRecording/UI/RecordingTrimmerView.swift and
// ScreenRecording/Service/ScreenRecordingModule.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::{
    Bounds, Context, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, RenderImage, Window, canvas, div, img, prelude::*, px,
    rgb,
};
use islandcast_core::capture::{Image, Trim};

use super::picture;
use crate::images::{Images, Weight};
use crate::theme::{self, radius, size, spacing};

pub const VIDEO_WIDTH: f64 = 560.;
pub const VIDEO_HEIGHT: f64 = 315.;
pub const TRIMMER_HEIGHT: f64 = VIDEO_HEIGHT
    + size::KEY_CAP as f64 * 2.
    + size::BAR_BUTTON_HEIGHT as f64
    + 3. * spacing::XL as f64;

#[derive(Clone, Copy, Debug)]
pub enum StopRecording {
    Button,
    Menu,
}

pub struct RecordingStatus {
    elapsed: u64,
    images: Images,
}

impl EventEmitter<StopRecording> for RecordingStatus {}

impl RecordingStatus {
    pub fn new(images: Images) -> Self {
        Self { elapsed: 0, images }
    }

    pub fn tick(&mut self, elapsed: u64, cx: &mut Context<Self>) {
        if self.elapsed != elapsed {
            self.elapsed = elapsed;
            cx.notify();
        }
    }
}

impl Render for RecordingStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = rgb(0xff6a60).into();
        let minutes = self.elapsed / 60;
        let seconds = self.elapsed % 60;
        let icon = self
            .images
            .symbol("stop.circle", 16., Weight::Semibold, color, 18.);
        div()
            .size_full()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| cx.emit(StopRecording::Menu)),
            )
            .rounded_full()
            .bg(theme::control_surface())
            .border_1()
            .border_color(theme::white(0.14))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Button::new("stop-screen-recording")
                    .ghost()
                    .small()
                    .accessibility_label("Stop Recording")
                    .child(icon)
                    .child(format!("{minutes:02}:{seconds:02}"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(StopRecording::Button))),
            )
    }
}

#[derive(Clone, Copy, Debug)]
pub enum TrimAction {
    Change(Trim, f64),
    Save(Trim),
    Copy(Trim),
    Discard,
}

#[derive(Clone, Copy)]
enum Handle {
    Start,
    End,
}

pub struct Trimmer {
    trim: Trim,
    frames: Vec<Arc<RenderImage>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    handle: Option<Handle>,
    focus: FocusHandle,
}

impl EventEmitter<TrimAction> for Trimmer {}

impl Trimmer {
    pub fn new(trim: Trim, frames: &[Image], cx: &mut Context<Self>) -> Self {
        Self {
            trim,
            frames: frames.iter().map(picture).collect(),
            bounds: Rc::default(),
            handle: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn set_frames(&mut self, frames: &[Image], cx: &mut Context<Self>) {
        self.frames = frames.iter().map(picture).collect();
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    fn time(&self, x: Pixels) -> f64 {
        let bounds = self.bounds.get();
        let offset = f32::from(x - bounds.origin.x);
        f64::from((offset / f32::from(bounds.size.width).max(1.)).clamp(0., 1.))
            * self.trim.duration()
    }

    fn move_handle(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let time = self.time(x);
        match self.handle {
            Some(Handle::Start) => {
                self.trim.set_start(time);
                cx.emit(TrimAction::Change(self.trim, self.trim.start()));
            }
            Some(Handle::End) => {
                self.trim.set_end(time);
                cx.emit(TrimAction::Change(self.trim, self.trim.end()));
            }
            None => return,
        };
        cx.notify();
    }

    fn filmstrip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let width = VIDEO_WIDTH as f32 - 2. * spacing::XL;
        let fraction = |position: f64| (position / self.trim.duration().max(f64::EPSILON)) as f32;
        let left = width * fraction(self.trim.start());
        let right = width * fraction(self.trim.end());
        let bounds = self.bounds.clone();
        let handle = |offset: f32, role: &'static str| {
            div()
                .id(role)
                .absolute()
                .top_0()
                .left(px(offset.clamp(0., width - spacing::SM)))
                .h_full()
                .w(px(spacing::SM))
                .rounded_full()
                .bg(theme::text_primary())
                .cursor_ew_resize()
                .accessibility_id(role)
        };
        div()
            .id("recording-filmstrip")
            .relative()
            .w(px(width))
            .h(px(size::KEY_CAP * 2.))
            .overflow_hidden()
            .rounded(px(radius::ROW))
            .bg(theme::card_fill())
            .child(
                div()
                    .size_full()
                    .flex()
                    .children(self.frames.iter().map(|image| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(img(image.clone()).size_full())
                    })),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(px(left))
                    .bg(gpui_kit::rgba(0x0000_008c)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(right))
                    .right_0()
                    .top_0()
                    .h_full()
                    .bg(gpui_kit::rgba(0x0000_008c)),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(left))
                    .w(px((right - left).max(0.)))
                    .h_full()
                    .rounded(px(radius::ROW))
                    .border_1()
                    .border_color(theme::text_primary()),
            )
            .child(handle(left, "Trim start"))
            .child(handle(right, "Trim end"))
            .child(
                canvas(
                    move |bounds_now, _, _| bounds.set(bounds_now),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    let t = view.time(event.position.x);
                    view.handle = Some(
                        if (t - view.trim.start()).abs() <= (t - view.trim.end()).abs() {
                            Handle::Start
                        } else {
                            Handle::End
                        },
                    );
                    view.move_handle(event.position.x, cx);
                }),
            )
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                view.move_handle(event.position.x, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, _, _| view.handle = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, _, _| view.handle = None),
            )
    }
}

impl Render for Trimmer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = |seconds: f64| {
            let ticks = (10. * seconds).round() as u64;
            format!("{}:{:02}.{}", ticks / 600, ticks / 10 % 60, ticks % 10)
        };
        let duration = format!("{} – {}", clock(self.trim.start()), clock(self.trim.end()));
        let button = |label, action, cx: &mut Context<Self>| {
            Button::new(label)
                .small()
                .label(label)
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(action)))
        };
        div()
            .id("recording-trimmer")
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => cx.emit(TrimAction::Save(view.trim)),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(radius::PANEL))
            .bg(theme::control_surface())
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .h(px(VIDEO_HEIGHT as f32))
                    .overflow_hidden()
                    .bg(rgb(0x000000))
                    .children(
                        self.frames
                            .first()
                            .map(|frame| img(frame.clone()).size_full()),
                    ),
            )
            .child(
                div()
                    .p(px(spacing::XL))
                    .flex()
                    .flex_col()
                    .gap(px(spacing::XL))
                    .child(self.filmstrip(cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(spacing::MD))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(13.))
                                    .text_color(theme::text_secondary())
                                    .child(duration),
                            )
                            .child(button("Discard", TrimAction::Discard, cx).danger())
                            .child(button("Copy", TrimAction::Copy(self.trim), cx))
                            .child(button("Save", TrimAction::Save(self.trim), cx).primary()),
                    ),
            )
    }
}
