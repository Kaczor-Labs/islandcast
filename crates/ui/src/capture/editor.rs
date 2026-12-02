// Ported from the Swift capture reference, Screenshots/UI/CaptureEditorView.swift,
// CaptureEditorToolbar.swift and CaptureEditorCanvas.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Selectable, Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Bounds, Context, Empty, EventEmitter, ExternalDragPayload, FileDragPaths,
    FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Render, RenderImage, Subscription, Window, canvas, div, img, prelude::*, px, rgb,
};
use islandcast_core::Rect;
use islandcast_core::capture::editor::{
    Blur, DragFile, Editor, Key, KeyAction, KeyEvent, Modifiers, PaintColor, Shape, Stroke, Style,
    Text, Tool,
};
use islandcast_core::capture::{Error, Image, Point};
use islandcast_core::launcher::PANEL_WIDTH;

use super::picture;
use crate::images::{Images, Weight};
use crate::theme::{self, radius, size, spacing};

const ACTION_HEIGHT: f32 = size::BAR_BUTTON_HEIGHT;

#[derive(Clone, Copy, Debug)]
pub enum Edit {
    Copy,
    Save,
    SaveAs,
    Close,
}

pub struct EditorView<T> {
    editor: Box<Editor>,
    text: T,
    preview: Option<Arc<RenderImage>>,
    preview_dirty: bool,
    preview_limit: (u32, u32),
    visible_frame: Rect,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    press: Option<gpui_kit::Point<Pixels>>,
    last_pointer: Option<Instant>,
    copy_event_source: Option<fn() -> Option<i64>>,
    drag_name: Option<fn() -> String>,
    input: Entity<InputState>,
    focus: FocusHandle,
    images: Images,
    promises: Vec<DragFile>,
    _subscription: Subscription,
}

use gpui_kit::Entity;

impl<T: 'static> EventEmitter<Edit> for EditorView<T> {}

impl<T: Text + 'static> EditorView<T> {
    pub fn window_size(editor: &Editor, visible_frame: Rect) -> (f64, f64) {
        let (width, height) = editor.canvas_size(visible_frame);
        (
            PANEL_WIDTH.max(width + f64::from(ACTION_HEIGHT + spacing::MD + spacing::XL * 2.)),
            height.max(8. * f64::from(ACTION_HEIGHT) + 7. * f64::from(spacing::XS))
                + f64::from(ACTION_HEIGHT + size::MENU_BUTTON + 2. * (spacing::XL + spacing::MD)),
        )
    }

    pub fn new(
        editor: Box<Editor>,
        text: T,
        visible_frame: Rect,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |view, input, event, window, cx| match event {
                    InputEvent::Change => {
                        let value = input.read(cx).value().to_string();
                        view.editor.edit_text(value, &view.text);
                    }
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        if view.editor.text_input().is_some() {
                            view.editor.commit_text();
                            view.focus(window, cx);
                            view.refresh(cx);
                        }
                    }
                    InputEvent::Focus => {}
                },
            );
        Self {
            editor,
            text,
            preview: None,
            preview_dirty: true,
            preview_limit: (0, 0),
            visible_frame,
            bounds: Rc::default(),
            press: None,
            last_pointer: None,
            copy_event_source: None,
            drag_name: None,
            input,
            focus: cx.focus_handle(),
            images,
            promises: Vec::new(),
            _subscription: subscription,
        }
    }

    pub fn with_copy_event_source(mut self, source: fn() -> Option<i64>) -> Self {
        self.copy_event_source = Some(source);
        self
    }

    pub fn with_drag_name(mut self, name: fn() -> String) -> Self {
        self.drag_name = Some(name);
        self
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    pub fn render_export(&self) -> Result<Image, Error> {
        self.editor.render(&self.text)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.preview_dirty = true;
        cx.notify();
    }

    fn update_preview(&mut self, window: &mut Window) {
        let (width, height) = self.editor.canvas_size(self.visible_frame);
        let scale = f64::from(window.scale_factor());
        let limit = (
            (width * scale).ceil() as u32,
            (height * scale).ceil() as u32,
        );
        if !self.preview_dirty && self.preview_limit == limit {
            return;
        }
        self.preview_dirty = false;
        self.preview_limit = limit;
        if let Ok(image) = self.editor.fitted_preview(limit, &self.text)
            && let Some(previous) = self.preview.replace(picture(&image))
        {
            let _ = window.drop_image(previous);
        }
    }

    fn act(&mut self, action: KeyAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            KeyAction::Ignore => {}
            KeyAction::Copy => cx.emit(Edit::Copy),
            KeyAction::Save => cx.emit(Edit::Save),
            KeyAction::SaveAs => cx.emit(Edit::SaveAs),
            KeyAction::Discard => cx.emit(Edit::Close),
            KeyAction::Close if self.editor.is_dirty() => {
                let view = cx.weak_entity();
                window.open_alert_dialog(cx, move |dialog, _, _| {
                    let view = view.clone();
                    dialog
                        .title("Discard this screenshot's edits?")
                        .child("It was not copied or saved yet.")
                        .ok_text("Discard")
                        .cancel_text("Cancel")
                        .on_ok(move |_, _, cx| {
                            view.update(cx, |_, cx| cx.emit(Edit::Close)).ok();
                            true
                        })
                });
            }
            KeyAction::Close => cx.emit(Edit::Close),
            action => {
                self.editor.apply_key(action);
                self.focus(window, cx);
                self.refresh(cx);
            }
        }
    }

    fn keyboard(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let key = match stroke.key.as_str() {
            "escape" => Key::Escape,
            "enter" => Key::Enter,
            "backspace" | "delete" => Key::Delete,
            key if key.len() == 1 => {
                let Some(character) = key.chars().next() else {
                    return;
                };
                Key::Character(character)
            }
            _ => return,
        };
        let modifiers = Modifiers {
            command: stroke.modifiers.platform,
            shift: stroke.modifiers.shift,
            option: stroke.modifiers.alt,
            control: stroke.modifiers.control,
        };
        let source = if modifiers.command && stroke.key.eq_ignore_ascii_case("c") {
            self.copy_event_source.and_then(|source| source())
        } else {
            None
        };
        let pointer_age = self.last_pointer.map(|at| at.elapsed());
        if let Some(action) = self.editor.window_key_action(
            KeyEvent {
                key,
                modifiers,
                repeat: event.is_held,
                posted_copy: false,
            },
            source,
            pointer_age,
        ) {
            cx.stop_propagation();
            self.act(action, window, cx);
        }
    }

    fn pixel(&self, position: gpui_kit::Point<Pixels>) -> Point {
        let bounds = self.bounds.get();
        let (width, height) = self.editor.image_size();
        Point {
            x: f64::from(f32::from(position.x - bounds.origin.x)) * f64::from(width)
                / f64::from(f32::from(bounds.size.width).max(1.)),
            y: f64::from(f32::from(position.y - bounds.origin.y)) * f64::from(height)
                / f64::from(f32::from(bounds.size.height).max(1.)),
        }
    }

    fn release(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(start) = self.press.take() else {
            return;
        };
        self.last_pointer = Some(Instant::now());
        let point = self.pixel(event.position);
        let distance = f64::from(f32::from(event.position.x - start.x))
            .hypot(f64::from(f32::from(event.position.y - start.y)));
        self.editor.pointer_up(point, distance, &self.text);
        if let Some((_, value)) = self.editor.text_input() {
            self.input.update(cx, |input, cx| {
                input.set_value(value.to_owned(), window, cx);
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
        self.refresh(cx);
    }

    fn action(&self, label: &'static str, action: KeyAction, cx: &mut Context<Self>) -> Button {
        Button::new(label)
            .label(label)
            .small()
            .on_click(cx.listener(move |view, _, window, cx| view.act(action, window, cx)))
    }

    fn style_button(
        &self,
        label: &'static str,
        selected: bool,
        update: impl Fn(&mut Style) + 'static,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(label)
            .label(label)
            .xsmall()
            .selected(selected)
            .on_click(cx.listener(move |view, _, _, cx| {
                let mut style = view.editor.style();
                update(&mut style);
                view.editor.set_style(style, &view.text);
                view.refresh(cx);
            }))
    }

    fn style_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tools = self.editor.style_tool();
        let style = self.editor.style();
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(spacing::XS))
            .min_h(px(size::MENU_BUTTON));
        match tools {
            Tool::Crop => {
                row = row
                    .child(self.action("Cancel", KeyAction::LeaveCrop, cx))
                    .child(
                        self.action("Apply Crop", KeyAction::ApplyCrop, cx)
                            .disabled(self.editor.crop_draft().is_none()),
                    );
            }
            Tool::Blur => {
                row = row
                    .child(self.style_button(
                        "Pixelate",
                        style.blur == Blur::Pixelate,
                        |style| style.blur = Blur::Pixelate,
                        cx,
                    ))
                    .child(self.style_button(
                        "Soft Blur",
                        style.blur == Blur::Soft,
                        |style| style.blur = Blur::Soft,
                        cx,
                    ));
            }
            Tool::Arrow | Tool::Text | Tool::Rectangle | Tool::Highlighter | Tool::Ellipse => {
                let colors = [
                    ("Red", PaintColor::Red),
                    ("Orange", PaintColor::Orange),
                    ("Yellow", PaintColor::Yellow),
                    ("Green", PaintColor::Green),
                    ("Blue", PaintColor::Blue),
                    ("Purple", PaintColor::Purple),
                    ("Black", PaintColor::Black),
                    ("White", PaintColor::White),
                ];
                for (label, color) in colors {
                    let [r, g, b] = color.srgb().map(|value| (value * 255.).round() as u8);
                    let swatch = div()
                        .size(px(14.))
                        .rounded_full()
                        .bg(rgb(u32::from_be_bytes([0, r, g, b])));
                    row = row.child(
                        self.style_button(
                            label,
                            style.color == color,
                            move |style| style.color = color,
                            cx,
                        )
                        .label("")
                        .child(swatch)
                        .accessibility_label(label),
                    );
                }
                if matches!(tools, Tool::Arrow | Tool::Rectangle | Tool::Ellipse) {
                    for (label, stroke) in [
                        ("Thin", Stroke::Thin),
                        ("Medium", Stroke::Medium),
                        ("Thick", Stroke::Thick),
                    ] {
                        row = row.child(self.style_button(
                            label,
                            style.stroke == stroke,
                            move |style| style.stroke = stroke,
                            cx,
                        ));
                    }
                }
                if tools == Tool::Text {
                    let (smaller, larger) = self.editor.text_size_steps();
                    row = row
                        .child(
                            self.style_button(
                                "Smaller Text",
                                false,
                                move |style| {
                                    if let Some(size) = smaller {
                                        style.text_size = size;
                                    }
                                },
                                cx,
                            )
                            .disabled(smaller.is_none()),
                        )
                        .child(style.text_size.to_string())
                        .child(
                            self.style_button(
                                "Larger Text",
                                false,
                                move |style| {
                                    if let Some(size) = larger {
                                        style.text_size = size;
                                    }
                                },
                                cx,
                            )
                            .disabled(larger.is_none()),
                        );
                }
            }
            Tool::Select => {}
        }
        row
    }

    fn drag(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        div()
            .id("drag-screenshot")
            .h(px(ACTION_HEIGHT))
            .flex()
            .items_center()
            .px(px(spacing::LG))
            .rounded_full()
            .bg(theme::control_surface())
            .child("Drag")
            .on_drag((), |_, _, _, cx| cx.new(|_| Empty))
            .external_drag_payload(move |_: &(), _, cx| {
                owner
                    .update(cx, |view, _| {
                        let mut export = match view.drag_name {
                            Some(name) => view.editor.begin_named_drag_export(&name()),
                            None => view.editor.begin_drag_export(),
                        };
                        let path = export.write(&std::env::temp_dir(), &view.text).ok()?;
                        view.promises.push(export.into_file()?);
                        Some(ExternalDragPayload::Files(FileDragPaths::new([(
                            path, false,
                        )])))
                    })
                    .ok()
                    .flatten()
            })
    }

    fn canvas(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (width, height) = self.editor.canvas_size(self.visible_frame);
        let (image_width, image_height) = self.editor.image_size();
        let outline = |rectangle: Rect| {
            let sx = width / f64::from(image_width);
            let sy = height / f64::from(image_height);
            div()
                .absolute()
                .left(px((rectangle.x * sx) as f32))
                .top(px((rectangle.y * sy) as f32))
                .w(px((rectangle.width * sx) as f32))
                .h(px((rectangle.height * sy) as f32))
        };
        let bounds = self.bounds.clone();
        let mut image = div()
            .relative()
            .flex_none()
            .w(px(width as f32))
            .h(px(height as f32))
            .children(self.preview.clone().map(|preview| img(preview).size_full()))
            .child(
                canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    view.focus(window, cx);
                    view.press = Some(event.position);
                    view.last_pointer = Some(Instant::now());
                    view.editor.pointer_down(view.pixel(event.position));
                    view.refresh(cx);
                }),
            )
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if view.press.is_some() {
                    view.last_pointer = Some(Instant::now());
                    view.editor.pointer_move(view.pixel(event.position));
                    view.refresh(cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release));
        let marker = |point: Point| {
            const EDGE: f32 = 7.;
            let x = point.x * width / f64::from(image_width);
            let y = point.y * height / f64::from(image_height);
            div()
                .absolute()
                .left(px(x as f32 - EDGE / 2.))
                .top(px(y as f32 - EDGE / 2.))
                .size(px(EDGE))
                .rounded_full()
                .bg(theme::text_primary())
                .border_1()
                .border_color(theme::control_surface())
        };
        let handles = |rect: Rect| {
            let at = |x: f64, y: f64| Point {
                x: rect.x + x * rect.width,
                y: rect.y + y * rect.height,
            };
            [
                at(0., 0.),
                at(0.5, 0.),
                at(1., 0.),
                at(1., 0.5),
                at(1., 1.),
                at(0.5, 1.),
                at(0., 1.),
                at(0., 0.5),
            ]
        };
        if let Some(rect) = self.editor.crop_draft() {
            let w = f64::from(image_width);
            let h = f64::from(image_height);
            let right = rect.x + rect.width;
            let bottom = rect.y + rect.height;
            let shade = |x, y, width, height| {
                outline(Rect {
                    x,
                    y,
                    width,
                    height,
                })
                .bg(gpui_kit::rgba(0x0000_008c))
            };
            image = image
                .child(shade(0., 0., w, rect.y))
                .child(shade(0., bottom, w, h - bottom))
                .child(shade(0., rect.y, rect.x, rect.height))
                .child(shade(right, rect.y, w - right, rect.height))
                .child(outline(rect).border_1().border_color(theme::text_primary()))
                .children(handles(rect).into_iter().map(marker));
        } else if let Some(mark) = self.editor.selected() {
            match mark.shape() {
                Shape::Arrow(points) => image = image.children(points.iter().copied().map(marker)),
                Shape::Rectangle(rect)
                | Shape::Ellipse(rect)
                | Shape::Highlighter(rect)
                | Shape::Blur(rect) => {
                    image = image.children(handles(*rect).into_iter().map(marker));
                }
                Shape::Text { bounds, .. } if self.editor.text_input().is_none() => {
                    image = image.child(
                        outline(*bounds)
                            .border_1()
                            .border_color(theme::text_primary()),
                    );
                }
                Shape::Text { .. } => {}
            }
        }
        let text: Option<AnyElement> = self.editor.text_input().map(|(rect, _)| {
            outline(rect)
                .min_w(px(88.))
                .child(Input::new(&self.input).small())
                .into_any_element()
        });
        div().relative().child(image).children(text)
    }
}

impl<T: Text + 'static> Render for EditorView<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_preview(window);
        let labels = [
            ("Select", "cursorarrow"),
            ("Arrow", "arrow.up.right"),
            ("Blur", "square.grid.3x3"),
            ("Crop", "crop"),
            ("Text", "textformat"),
            ("Rectangle", "rectangle"),
            ("Highlighter", "highlighter"),
            ("Ellipse", "circle"),
        ];
        let rail = div().flex().flex_col().gap(px(spacing::XS)).children(
            Tool::ALL
                .into_iter()
                .zip(labels)
                .map(|(tool, (label, symbol))| {
                    let glyph =
                        self.images
                            .symbol(symbol, 14., Weight::Medium, theme::text_primary(), 18.);
                    Button::new(label)
                        .small()
                        .selected(self.editor.tool() == tool)
                        .accessibility_label(label)
                        .child(glyph)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.act(KeyAction::Tool(tool), window, cx)
                        }))
                }),
        );
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keyboard))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(spacing::MD))
            .p(px(spacing::XL))
            .rounded(px(radius::PANEL))
            .bg(theme::control_surface())
            .overflow_hidden()
            .text_color(theme::text_primary())
            .text_size(px(13.))
            .child(
                div()
                    .w_full()
                    .h(px(ACTION_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(spacing::MD))
                    .child(
                        self.action("Undo", KeyAction::Undo, cx)
                            .disabled(!self.editor.can_undo()),
                    )
                    .child(
                        self.action("Redo", KeyAction::Redo, cx)
                            .disabled(!self.editor.can_redo()),
                    )
                    .child(div().flex_1())
                    .child(self.drag(cx))
                    .child(self.action("Discard", KeyAction::Discard, cx))
                    .child(self.action("Save", KeyAction::Save, cx))
                    .child(self.action("Copy", KeyAction::Copy, cx).primary()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(spacing::MD))
                    .child(rail)
                    .child(self.canvas(cx)),
            )
            .child(self.style_bar(cx))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{TestAppContext, WindowOptions};
    use islandcast_core::capture::editor::TextStyle;

    use super::*;

    struct NoText;

    impl Text for NoText {
        fn measure(&self, _: &str, _: TextStyle) -> (f64, f64) {
            unreachable!()
        }

        fn draw(&self, _: &str, _: TextStyle, _: (u32, u32)) -> Result<Image, Error> {
            unreachable!()
        }
    }

    #[gpui_kit::test]
    fn replacing_the_editor_preview_frees_its_atlas_entry(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, view) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let image = Image::new(100, 80, 1.0, vec![255; 100 * 80 * 4]).unwrap();
                    let screen = Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 800.0,
                        height: 600.0,
                    };
                    EditorView::new(
                        Box::new(Editor::new(image)),
                        NoText,
                        screen,
                        Images::none(),
                        window,
                        cx,
                    )
                })
            })
            .unwrap()
        });

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let old = view.read(cx).preview.clone().unwrap();
            assert!(window.has_image_atlas_entry(&old));
            view.update(cx, |view, cx| {
                let start = Point { x: 10.0, y: 20.0 };
                let end = Point { x: 70.0, y: 40.0 };
                view.editor.pointer_down(start);
                view.editor.pointer_move(end);
                view.refresh(cx);
            });
            window.render_frame(cx);
            let current = view.read(cx).preview.clone().unwrap();
            assert!(window.has_image_atlas_entry(&current));
            assert!(!window.has_image_atlas_entry(&old));
        })
        .unwrap();
    }
}
