use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, AppContext, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    WindowingRequest, point, px, size,
};
use islandcast_core::island::{PILL_HEIGHT, PILL_WIDTH, pill_frame};
use islandcast_mac::{Panel, displays, on_displays_changed};
use islandcast_ui::island::Pill;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        // On macOS this only makes the app an accessory from launch: no Dock icon, no menu bar.
        .with_windowing(WindowingRequest::Headless)
        .run(|cx: &mut App| {
            // Before any window: the kit's components read what this sets up.
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(PILL_WIDTH as f32), px(PILL_HEIGHT as f32)),
                ))),
                titlebar: None,
                // A pop-up is a non-activating panel: clicking it leaves the front app in front.
                kind: WindowKind::PopUp,
                focus: false,
                // Hidden until the panel is placed below.
                show: false,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let panel = cx
                .open_window(options, |_, cx| cx.new(|_| Pill::new(show_menu)))
                .and_then(|window| window.update(cx, |_, window, _| Panel::adopt(window)))
                .expect("the island window opens")
                .expect("gpui windows are AppKit windows");

            // Moving the panel to a display with another scale makes gpui update the window, and
            // gpui drops that update while its app state is borrowed, as it is here and may be
            // when AppKit reports a display change. So every move runs as its own task.
            let executor = cx.foreground_executor().clone();
            let place = move || {
                let panel = panel.clone();
                executor
                    .spawn(async move { panel.place(pill_frame(&displays())) })
                    .detach();
            };
            place();
            on_displays_changed(place);
        });
}

fn show_menu(cx: &mut App) {
    // The menu runs its own event loop, so open it after gpui has let go of the app state.
    cx.spawn(async |_| islandcast_mac::show_menu()).detach();
}
