// Ported from the Swift capture reference, Screenshots/UI/ScreenshotSelectionSurface.swift
// (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b). AGPL-3.0-or-later.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    Context, EventEmitter, FocusHandle, MouseButton, RenderImage, Window, div, img, prelude::*, px,
    rgba,
};
use islandcast_core::Rect;
use islandcast_core::capture::{DisplayStill, Frozen, Point, Selection};

use super::picture;

#[derive(Clone, Copy, Debug)]
pub enum Pick {
    Selection(Selection),
    Display,
}

pub struct Selector {
    frozen: Rc<Frozen>,
    display: u32,
    frame: Rect,
    still: Arc<RenderImage>,
    start: Option<Point>,
    cursor: Option<Point>,
    focus: FocusHandle,
}

impl EventEmitter<Pick> for Selector {}

impl Selector {
    pub fn new(frozen: Rc<Frozen>, display: &DisplayStill, cx: &mut Context<Self>) -> Self {
        Self {
            frozen,
            display: display.id,
            frame: display.frame,
            still: picture(&display.image),
            start: None,
            cursor: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    fn global(&self, point: gpui_kit::Point<gpui_kit::Pixels>) -> Point {
        Point {
            x: self.frame.x + f64::from(f32::from(point.x)),
            y: self.frame.y + f64::from(f32::from(point.y)),
        }
    }

    fn highlight(&self) -> Option<Rect> {
        let cursor = self.cursor?;
        let frame = self.frame;
        let edge = |reference: Rect| {
            let x = reference.x.clamp(frame.x, frame.x + frame.width) - frame.x;
            let y = reference.y.clamp(frame.y, frame.y + frame.height) - frame.y;
            Rect {
                x,
                y,
                width: (reference.x + reference.width - frame.x).clamp(0., frame.width) - x,
                height: (reference.y + reference.height - frame.y).clamp(0., frame.height) - y,
            }
        };
        if let Some(start) = self.start
            && ((start.x - cursor.x).abs() >= 4.0 || (start.y - cursor.y).abs() >= 4.0)
        {
            return Some(edge(Rect {
                x: start.x.min(cursor.x),
                y: start.y.min(cursor.y),
                width: (start.x - cursor.x).abs(),
                height: (start.y - cursor.y).abs(),
            }));
        }
        match self.frozen.window_at(cursor) {
            Some((window, true)) => Some(edge(window.frame)),
            Some((_, false)) => None,
            None => Some(edge(frame)),
        }
    }
}

impl Render for Selector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let finish = |view: &mut Self,
                      event: &gpui_kit::MouseUpEvent,
                      _: &mut Window,
                      cx: &mut Context<Self>| {
            if let Some(start) = view.start.take() {
                let end = view.global(event.position);
                cx.emit(Pick::Selection(Selection::Gesture {
                    display: view.display,
                    start,
                    end,
                }));
                cx.notify();
            }
        };
        let dim = |x: f64, y: f64, w: f64, h: f64| {
            div()
                .absolute()
                .left(px(x as f32))
                .top(px(y as f32))
                .w(px(w as f32))
                .h(px(h as f32))
                .bg(rgba(0x0000_0073))
        };
        let w = self.frame.width;
        let h = self.frame.height;
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .track_focus(&self.focus)
            .cursor_crosshair()
            .child(img(self.still.clone()).size_full())
            .map(|view| match self.highlight() {
                Some(Rect {
                    x,
                    y,
                    width,
                    height,
                }) => view
                    .child(dim(0., 0., w, y))
                    .child(dim(0., y + height, w, h - y - height))
                    .child(dim(0., y, x, height))
                    .child(dim(x + width, y, w - x - width, height))
                    .child(
                        div()
                            .absolute()
                            .left(px(x as f32))
                            .top(px(y as f32))
                            .w(px(width as f32))
                            .h(px(height as f32))
                            .border_1()
                            .border_color(rgba(0xffff_ffdc)),
                    ),
                None => view.child(dim(0., 0., w, h)),
            })
            .on_mouse_move(
                cx.listener(|view, event: &gpui_kit::MouseMoveEvent, _, cx| {
                    view.cursor = Some(view.global(event.position));
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &gpui_kit::MouseDownEvent, window, cx| {
                    view.focus(window, cx);
                    let pointer = view.global(event.position);
                    view.start = Some(pointer);
                    view.cursor = Some(pointer);
                    cx.notify();
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(finish))
            .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| {
                    cx.emit(Pick::Selection(Selection::Cancel));
                }),
            )
            .on_key_down(cx.listener(|_, event: &gpui_kit::KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => cx.emit(Pick::Selection(Selection::Cancel)),
                    "space" | "enter" => cx.emit(Pick::Display),
                    _ => return,
                }
                cx.stop_propagation();
            }))
    }
}
