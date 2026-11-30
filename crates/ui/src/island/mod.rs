//! The island's views.

mod surface;

pub use surface::{Activity, ActivityView, IslandSurface};

use gpui_kit::{App, Context, MouseButton, Window, div, prelude::*};

use crate::theme::{ISLAND_EDGE, ISLAND_EDGE_WIDTH, PILL_FILL};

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
            .bg(PILL_FILL)
            .border(ISLAND_EDGE_WIDTH)
            .border_color(ISLAND_EDGE)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|pill, _, _, cx| (pill.on_secondary_click)(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{MouseButton, TestAppContext, VisualTestContext, point, px, size};

    use super::Pill;

    #[gpui_kit::test]
    fn only_a_right_click_requests_the_quit_menu(cx: &mut TestAppContext) {
        let requests = Rc::new(Cell::new(0));
        let record = requests.clone();
        let window = cx.open_window(size(px(96.), px(24.)), |_, _| {
            Pill::new(move |_| record.set(record.get() + 1))
        });
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let center = cx.update(|window, cx| {
            window.render_frame(cx);
            let size = window.viewport_size();
            point(size.width / 2., size.height / 2.)
        });

        cx.simulate_click(center, Default::default());
        assert_eq!(requests.get(), 0, "left click opened the quit menu");

        cx.simulate_mouse_down(center, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(center, MouseButton::Right, Default::default());
        assert_eq!(
            requests.get(),
            1,
            "right click should open the quit menu once"
        );
    }
}
