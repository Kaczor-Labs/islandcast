// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Settings/CustomWindowSizeEditorPanel.swift @ 63f29fd06813e8ddf4d32b14ad200accec1f543d
// Tinycast/Features/WindowManagement/Settings/WindowLayoutNumberField.swift @ 63f29fd06813e8ddf4d32b14ad200accec1f543d

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Selectable, Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, prelude::*,
    px,
};
use islandcast_core::window_management::{Anchor, CustomSize, DimensionUnit, Offset, SizeDraft};

use crate::form::{metrics, text};
use crate::images::{Images, Weight};
use crate::theme::{self, spacing};

const POSITIONS: [[(Anchor, &str); 3]; 3] = [
    [
        (Anchor::TopLeft, "rectangle.inset.topleading.filled"),
        (Anchor::Top, "rectangle.tophalf.filled"),
        (Anchor::TopRight, "rectangle.inset.toptrailing.filled"),
    ],
    [
        (Anchor::Left, "rectangle.lefthalf.filled"),
        (Anchor::Center, "rectangle.center.inset.filled"),
        (Anchor::Right, "rectangle.righthalf.filled"),
    ],
    [
        (Anchor::BottomLeft, "rectangle.inset.bottomleading.filled"),
        (Anchor::Bottom, "rectangle.bottomhalf.filled"),
        (Anchor::BottomRight, "rectangle.inset.bottomtrailing.filled"),
    ],
];

#[derive(Clone, Copy)]
enum NumberField {
    Width,
    Height,
    OffsetX,
    OffsetY,
}

/// Edits a draft while the app owns the persistent library.
pub(crate) struct SizeEditor {
    draft: SizeDraft,
    images: Rc<RefCell<Images>>,
    name: Entity<InputState>,
    dimensions: [Entity<InputState>; 2],
    offsets: [Entity<InputState>; 2],
    reference: Option<(f64, f64)>,
    error: Option<SharedString>,
    _inputs: Vec<Subscription>,
}

impl EventEmitter<SizeDraft> for SizeEditor {}

impl SizeEditor {
    pub(crate) fn new(
        size: Option<CustomSize>,
        reference: Option<(f64, f64)>,
        images: Rc<RefCell<Images>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = size.map_or_else(SizeDraft::default, |size| size.draft);
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Wide Center")
                .default_value(draft.name.clone())
        });
        let mut number =
            |value: i32| cx.new(|cx| InputState::new(window, cx).default_value(value.to_string()));
        let dimensions = [
            number(draft.spec.width.value),
            number(draft.spec.height.value),
        ];
        let offsets = [number(draft.spec.offset.x), number(draft.spec.offset.y)];
        let mut subscriptions = vec![cx.subscribe(&name, |editor, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                editor.error = None;
                cx.notify();
            }
        })];
        let fields = [
            NumberField::Width,
            NumberField::Height,
            NumberField::OffsetX,
            NumberField::OffsetY,
        ];
        for (field, input) in fields.into_iter().zip(dimensions.iter().chain(&offsets)) {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                move |editor, input, event, window, cx| match event {
                    InputEvent::Change => {
                        editor.commit_number(field, &input.read(cx).value(), false);
                        editor.error = None;
                        cx.notify();
                    }
                    InputEvent::Blur => {
                        let value = input.read(cx).value();
                        let normalized = editor.commit_number(field, &value, true).to_string();
                        if value.as_str() != normalized {
                            input.update(cx, |input, cx| input.set_value(normalized, window, cx));
                        }
                    }
                    _ => {}
                },
            ));
        }
        Self {
            draft,
            images,
            name,
            dimensions,
            offsets,
            reference,
            error: None,
            _inputs: subscriptions,
        }
    }

    pub(crate) fn set_error(&mut self, error: SharedString, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let mut draft = self.draft.clone();
        let spec = &mut draft.spec;
        draft.name = name;
        spec.width = spec.width.commit(&self.dimensions[0].read(cx).value());
        spec.height = spec.height.commit(&self.dimensions[1].read(cx).value());
        spec.offset.x = Offset::commit_axis(&self.offsets[0].read(cx).value(), spec.offset.x);
        spec.offset.y = Offset::commit_axis(&self.offsets[1].read(cx).value(), spec.offset.y);
        cx.emit(draft);
    }

    fn commit_number(&mut self, field: NumberField, input: &str, normalize: bool) -> i32 {
        use NumberField::*;

        let accepts = |candidate| normalize || input.trim().parse::<i32>() == Ok(candidate);
        let spec = &mut self.draft.spec;
        match field {
            Width | Height => {
                let dimension = if matches!(field, Width) {
                    &mut spec.width
                } else {
                    &mut spec.height
                };
                let next = dimension.commit(input);
                if accepts(next.value) {
                    *dimension = next;
                }
                dimension.value
            }
            OffsetX | OffsetY => {
                let offset = if matches!(field, OffsetX) {
                    &mut spec.offset.x
                } else {
                    &mut spec.offset.y
                };
                let next = Offset::commit_axis(input, *offset);
                if accepts(next) {
                    *offset = next;
                }
                *offset
            }
        }
    }

    fn set_unit(
        &mut self,
        axis: usize,
        unit: DimensionUnit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dimension, reference) = if axis == 0 {
            (
                &mut self.draft.spec.width,
                self.reference.map(|(width, _)| width),
            )
        } else {
            (
                &mut self.draft.spec.height,
                self.reference.map(|(_, height)| height),
            )
        };
        if dimension.unit == unit {
            return;
        }
        *dimension = dimension
            .commit(&self.dimensions[axis].read(cx).value())
            .converted(unit, reference);
        self.dimensions[axis].update(cx, |input, cx| {
            input.set_value(dimension.value.to_string(), window, cx);
        });
        cx.notify();
    }

    fn dimension_field(&self, axis: usize, cx: &mut Context<Self>) -> AnyElement {
        let (label, name, dimension) = if axis == 0 {
            ("W", "Width", self.draft.spec.width)
        } else {
            ("H", "Height", self.draft.spec.height)
        };
        let controls = [(DimensionUnit::Points, "pt"), (DimensionUnit::Percent, "%")]
            .into_iter()
            .map(|(unit, suffix)| {
                let editor = cx.weak_entity();
                Button::new(SharedString::from(format!("{name}-{suffix}")))
                    .label(suffix)
                    .accessibility_label(format!(
                        "{name} in {}",
                        if suffix == "%" { "percent" } else { "points" }
                    ))
                    .xsmall()
                    .selected(dimension.unit == unit)
                    .on_click(move |_, window, cx| {
                        editor
                            .update(cx, |editor, cx| editor.set_unit(axis, unit, window, cx))
                            .ok();
                    })
            });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(spacing::SM))
            .child(text(label, metrics::TITLE_FONT, theme::text_secondary()))
            .child(
                Input::new(&self.dimensions[axis])
                    .small()
                    .accessibility_id(name),
            )
            .children(controls)
            .into_any_element()
    }

    fn positions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(spacing::XS))
            .children(POSITIONS.map(|row| {
                div()
                    .flex()
                    .gap(px(spacing::XS))
                    .children(row.map(|(anchor, glyph)| {
                        let editor = cx.weak_entity();
                        let selected = self.draft.spec.anchor == anchor;
                        let color = if selected {
                            theme::text_primary()
                        } else {
                            theme::text_tertiary()
                        };
                        let picture = self.images.borrow_mut().symbol(
                            glyph,
                            19.0,
                            Weight::Regular,
                            color,
                            26.0,
                        );
                        Button::new(anchor.title())
                            .child(picture)
                            .accessibility_label(anchor.title())
                            .small()
                            .ghost()
                            .flex_1()
                            .h(px(34.0))
                            .selected(selected)
                            .on_click(move |_, _, cx| {
                                editor
                                    .update(cx, |editor, cx| {
                                        editor.draft.spec.anchor = anchor;
                                        cx.notify();
                                    })
                                    .ok();
                            })
                    }))
            }))
            .into_any_element()
    }
}

fn field(title: &'static str, content: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(spacing::SM))
        .child(text(title, metrics::TITLE_FONT, theme::text_primary()))
        .child(content)
}

impl Render for SizeEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let position = self.positions(cx);
        let editor = cx.weak_entity();
        let can_save = !self.name.read(cx).value().trim().is_empty();
        let offsets = [("X", "Horizontal offset"), ("Y", "Vertical offset")]
            .into_iter()
            .zip(&self.offsets)
            .map(|((label, name), input)| {
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(spacing::SM))
                    .child(text(label, metrics::TITLE_FONT, theme::text_secondary()))
                    .child(Input::new(input).small().accessibility_id(name))
                    .child(text("pt", metrics::TITLE_FONT, theme::text_secondary()))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(spacing::LG))
            .child(
                div()
                    .text_size(px(metrics::TITLE_FONT))
                    .text_color(theme::text_secondary())
                    .child("Resizes the window you were last in, on the display it is already on."),
            )
            .child(field(
                "Name",
                Input::new(&self.name)
                    .id("custom-size-name")
                    .accessibility_id("Name"),
            ))
            .child(field(
                "Size",
                div()
                    .flex()
                    .gap(px(spacing::LG))
                    .child(self.dimension_field(0, cx))
                    .child(self.dimension_field(1, cx)),
            ))
            .child(field(
                "Offset",
                div().flex().gap(px(spacing::LG)).children(offsets),
            ))
            .child(field("Position", position))
            .children(
                self.error
                    .clone()
                    .map(|error| text(error, metrics::TITLE_FONT, theme::destructive())),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(spacing::MD))
                    .child(
                        Button::new("cancel-custom-size")
                            .label("Cancel")
                            .outline()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("save-custom-size")
                            .label("Save")
                            .primary()
                            .disabled(!can_save)
                            .on_click(move |_, _, cx| {
                                editor.update(cx, |editor, cx| editor.save(cx)).ok();
                            }),
                    ),
            )
    }
}
