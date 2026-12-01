// Ported from Tinycast, Archives/Service/ArchivesModule.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use gpui_kit::component::ActiveTheme;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{Context, Entity, FocusHandle, Subscription, Window, div, prelude::*};

pub struct Prompt {
    pub title: String,
    pub detail: String,
    pub submit: &'static str,
    pub secret: bool,
}

type Answer = Box<dyn FnOnce(Option<String>, &mut gpui_kit::App)>;

pub struct QuestionView {
    prompt: Prompt,
    focus: FocusHandle,
    input: Option<Entity<InputState>>,
    answer: Option<Answer>,
    _enter: Option<Subscription>,
}

impl QuestionView {
    pub fn new(
        prompt: Prompt,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let input = prompt.secret.then(|| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Password")
                    .masked(true)
            })
        });
        let enter = input.as_ref().map(|input| {
            cx.subscribe_in(input, window, |view, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.finish(true, window, cx);
                }
            })
        });
        Self {
            prompt,
            focus,
            input,
            answer: Some(answer),
            _enter: enter,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.input {
            input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
    }

    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(false, window, cx);
    }

    fn finish(&mut self, submit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let value = submit.then(|| {
            self.input
                .as_ref()
                .map_or_else(String::new, |input| input.read(cx).value().to_string())
        });
        if let Some(input) = self.input.take() {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if let Some(answer) = self.answer.take() {
            answer(value, cx);
        }
        window.remove_window();
    }
}

impl Render for QuestionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => view.cancel(window, cx),
                        "enter" if view.input.is_none() => view.finish(true, window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .p_4()
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(self.prompt.title.clone()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.prompt.detail.clone()),
            )
            .children(self.input.as_ref().map(Input::new))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .mt_auto()
                    .child(
                        Button::new("archive-question-cancel")
                            .label("Cancel")
                            .outline()
                            .on_click(cx.listener(|view, _, window, cx| view.cancel(window, cx))),
                    )
                    .child(
                        Button::new("archive-question-accept")
                            .label(self.prompt.submit)
                            .with_variant(if self.prompt.secret {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Danger
                            })
                            .on_click(
                                cx.listener(|view, _, window, cx| view.finish(true, window, cx)),
                            ),
                    ),
            )
    }
}
