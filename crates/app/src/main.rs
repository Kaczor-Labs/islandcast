use std::rc::Rc;

use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, Entity, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, WindowingRequest, point, px, size,
};
use islandcast_core::Rect;
use islandcast_core::island::{PILL_HEIGHT, PILL_WIDTH, pill_frame};
use islandcast_core::launcher::{LAUNCHER_HEIGHT, LAUNCHER_WIDTH, launcher_frame};
use islandcast_mac::{
    Panel, displays, installed_apps, on_displays_changed, open_application,
    register_launcher_shortcut,
};
use islandcast_ui::island::Pill;
use islandcast_ui::launcher::{Launcher, LauncherAction, LauncherApp};

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        // The macOS accessory policy keeps Islandcast out of the Dock and menu bar.
        .with_windowing(WindowingRequest::Headless)
        .run(start);
}

fn start(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| theme.cursor_blink = CursorBlink::steady());

    // The Kit root paints an opaque theme background. The resting window needs its system blur.
    let pill = cx
        .open_window(panel_options(PILL_WIDTH, PILL_HEIGHT), |_, cx| {
            cx.new(|_| Pill::new(show_menu))
        })
        .and_then(|window| window.update(cx, |_, window, _| Panel::adopt_pill(window)))
        .expect("the island window opens")
        .expect("the island window is an AppKit panel");
    let (window, view) = gpui_kit::open_window(
        panel_options(LAUNCHER_WIDTH, LAUNCHER_HEIGHT),
        cx,
        |window, cx| cx.new(|cx| Launcher::new(window, cx)),
    )
    .expect("the launcher window opens");
    let launcher = window
        .update(cx, |_, window, _| Panel::adopt(window))
        .expect("the launcher window remains open")
        .expect("the launcher window is an AppKit panel");
    let island = Rc::new(Island {
        pill,
        launcher,
        window,
        view,
    });

    // AppKit frame and focus changes can call back into GPUI, so run them in their own tasks.
    let place = {
        let island = island.clone();
        let executor = cx.foreground_executor().clone();
        move || {
            let island = island.clone();
            executor.spawn(async move { island.place() }).detach();
        }
    };
    place();
    on_displays_changed(place);

    cx.subscribe(&island.view, {
        let island = island.clone();
        move |_, action, cx| {
            let island = island.clone();
            let id = match action {
                LauncherAction::Dismiss => None,
                LauncherAction::Open(id) => Some(id.clone()),
            };
            cx.foreground_executor()
                .spawn(async move {
                    if island.dismiss()
                        && let Some(id) = id
                    {
                        open_application(&id);
                    }
                })
                .detach();
        }
    })
    .detach();

    let executor = cx.foreground_executor().clone();
    let app = cx.to_async();
    match register_launcher_shortcut(move || {
        let island = island.clone();
        let mut app = app.clone();
        executor
            .spawn(async move { island.toggle(&mut app) })
            .detach();
    }) {
        Ok(()) => eprintln!("Islandcast registered the launcher shortcut"),
        Err(error) => eprintln!("Islandcast could not register the launcher shortcut: {error}"),
    }
}

fn panel_options(width: f64, height: f64) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(width as f32), px(height as f32)),
        ))),
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: false,
        show: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

struct Island {
    pill: Panel,
    launcher: Panel,
    window: AnyWindowHandle,
    view: Entity<Launcher>,
}

impl Island {
    fn resting_frame() -> Option<Rect> {
        pill_frame(&displays())
    }

    fn place(&self) {
        let frame = Self::resting_frame();
        if self.launcher.is_visible() {
            self.launcher.place(frame.map(launcher_frame));
        } else {
            self.pill.place(frame);
        }
    }

    fn dismiss(&self) -> bool {
        if !self.launcher.is_visible() {
            return false;
        }
        self.launcher.place(None);
        self.pill.place(Self::resting_frame());
        true
    }

    fn toggle(self: &Rc<Self>, cx: &mut AsyncApp) {
        if self.dismiss() {
            return;
        }
        let Some(frame) = Self::resting_frame() else {
            return;
        };
        let apps = installed_apps()
            .into_iter()
            .map(|app| {
                let (app, icon) = app.into_parts();
                LauncherApp::new(app, icon)
            })
            .collect();
        if self
            .window
            .update(cx, |_, window, cx| {
                self.view
                    .update(cx, |view, cx| view.present(apps, window, cx));
            })
            .is_ok()
        {
            self.launcher.place(Some(launcher_frame(frame)));
            self.pill.place(None);
            self.launcher.make_key();
            let island = Rc::downgrade(self);
            let executor = cx.foreground_executor().clone();
            self.launcher.watch_outside_click(move || {
                let island = island.clone();
                executor
                    .spawn(async move {
                        if let Some(island) = island.upgrade() {
                            island.dismiss();
                        }
                    })
                    .detach();
            });
        }
    }
}

fn show_menu(cx: &mut App) {
    // The menu runs its own event loop, so open it after gpui has let go of the app state.
    cx.spawn(async |_| islandcast_mac::show_menu()).detach();
}
