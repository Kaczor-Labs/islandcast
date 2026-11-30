//! The island's gpui views.

use gpui::{App, Context, MouseButton, Window, div, hsla, prelude::*, px};

/// The resting island: a dark tint and a thin light edge over the window's blur.
pub struct Pill {
    on_secondary_click: Box<dyn Fn(&mut App)>,
}

impl Pill {
    pub fn new(on_secondary_click: impl Fn(&mut App) + 'static) -> Self {
        Self {
            on_secondary_click: Box::new(on_secondary_click),
        }
    }
}

impl Render for Pill {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .rounded_full()
            .bg(hsla(0.0, 0.0, 0.0, 0.6))
            .border(px(0.5))
            .border_color(hsla(0.0, 0.0, 1.0, 0.25))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|pill, _, _, cx| (pill.on_secondary_click)(cx)),
            )
    }
}
