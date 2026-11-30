mod samples;

#[cfg(test)]
mod tests;

use std::time::Duration;

use gpui_kit::assets::{AllAssets, IconName};
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, FocusHandle, KeyBinding, MouseButton, Render,
    Subscription, Task, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowOptions, actions, div, point, prelude::*, size,
};
use islandcast_ui::island::{Activity, IslandSurface, Pill};
use islandcast_ui::launcher::{Launcher, LauncherEvent};
use islandcast_ui::settings::{DisplaySettings, SettingsPage, SettingsView};
use islandcast_ui::theme::{
    CLEAR_SURFACE, GALLERY_HEIGHT, GALLERY_WIDTH, SETTINGS_HEIGHT, SETTINGS_WIDTH,
};

actions!(
    gallery,
    [
        OpenLauncher,
        ShowVolume,
        ShowBrightness,
        ShowProgress,
        ShowConfirmation,
        Rest,
        OpenSettings,
        ShowSystemActions,
        ShowDisplay,
        Quit
    ]
);

fn init(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    islandcast_ui::launcher::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("space", OpenLauncher, Some("GalleryClosed")),
        KeyBinding::new("v", ShowVolume, Some("GalleryClosed")),
        KeyBinding::new("b", ShowBrightness, Some("GalleryClosed")),
        KeyBinding::new("d", ShowProgress, Some("GalleryClosed")),
        KeyBinding::new("c", ShowConfirmation, Some("GalleryClosed")),
        KeyBinding::new("escape", Rest, Some("GalleryClosed")),
        KeyBinding::new("cmd-,", OpenSettings, Some("Gallery")),
        KeyBinding::new("f1", ShowSystemActions, Some("GallerySettings")),
        KeyBinding::new("f2", ShowDisplay, Some("GallerySettings")),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

fn main() {
    gpui_kit::application().with_assets(AllAssets).run(|cx| {
        init(cx);
        let display = cx
            .primary_display()
            .expect("gallery needs a display")
            .bounds();
        let gallery_size = size(
            GALLERY_WIDTH.min(display.size.width),
            GALLERY_HEIGHT.min(display.size.height),
        );
        let origin = point(
            display.center().x - gallery_size.width / 2.,
            display.origin.y,
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, gallery_size))),
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            is_movable: false,
            is_resizable: false,
            ..Default::default()
        };
        cx.open_window(options, gallery_root)
            .expect("open the gallery window");
        cx.activate(true);
    });
}

fn gallery_root(window: &mut Window, cx: &mut App) -> Entity<Root> {
    let gallery = cx.new(|cx| Gallery::new(window, cx));
    cx.new(|cx| Root::new(gallery, window, cx).bg(CLEAR_SURFACE))
}

struct Gallery {
    focus: FocusHandle,
    pill: Entity<Pill>,
    launcher: Entity<Launcher>,
    open: bool,
    activity: Activity,
    transfer: Option<Task<()>>,
    settings: Option<WindowHandle<Root>>,
    _launcher_events: Subscription,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let launcher = cx.new(|cx| Launcher::new(samples::blank(), samples::search, window, cx));
        let launcher_events =
            cx.subscribe_in(&launcher, window, |gallery, _, event, window, cx| {
                let activity = match event {
                    LauncherEvent::Dismissed => Activity::Idle,
                    LauncherEvent::Invoked { row, action: "run" } if row.starts_with("volume-") => {
                        let percent = row
                            .strip_prefix("volume-")
                            .and_then(|value| value.parse().ok())
                            .unwrap_or_default();
                        volume(percent)
                    }
                    LauncherEvent::Invoked { row, action } => {
                        let title = samples::result_title(row).unwrap_or(row.as_ref());
                        let message = match *action {
                            "open" => format!("Opening {title}"),
                            "move" => title.to_owned(),
                            "copy" => "Copied to Clipboard".to_owned(),
                            _ => format!("{title} selected"),
                        };
                        Activity::Confirmation(message.into())
                    }
                    LauncherEvent::Answer { value, action } => {
                        let verb = if *action == "paste" {
                            "Pasted"
                        } else {
                            "Copied"
                        };
                        Activity::Confirmation(format!("{verb} {value}").into())
                    }
                };
                gallery.set_activity(activity, window, cx);
            });
        Self {
            focus,
            pill: cx.new(|_| Pill::new(|_| {})),
            launcher,
            open: false,
            activity: Activity::Idle,
            transfer: None,
            settings: None,
            _launcher_events: launcher_events,
        }
    }

    fn open_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transfer = None;
        self.open = true;
        self.launcher
            .update(cx, |launcher, cx| launcher.open(window, cx));
        cx.notify();
    }

    fn set_activity(&mut self, activity: Activity, window: &mut Window, cx: &mut Context<Self>) {
        self.transfer = None;
        self.open = false;
        self.activity = activity;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn show_progress(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.activity, Activity::Progress { .. }) {
            self.set_activity(saved(), window, cx);
            return;
        }
        self.set_activity(
            Activity::Progress {
                file: "talk.mp4".into(),
                percent: 62,
            },
            window,
            cx,
        );
        self.transfer = Some(cx.spawn_in(window, async |gallery, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            _ = gallery.update_in(cx, |gallery, window, cx| {
                gallery.set_activity(saved(), window, cx);
            });
        }));
    }

    fn open_settings(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        }) {
            return;
        }
        let options = settings_options(cx);
        self.settings = cx.open_window(options, settings_root).ok();
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let island = IslandSurface::new(self.pill.clone(), self.activity.clone());
        div()
            .size_full()
            .key_context(if self.open {
                "Gallery"
            } else {
                "Gallery GalleryClosed"
            })
            .track_focus(&self.focus)
            .on_action(cx.listener(|gallery, _: &OpenLauncher, window, cx| {
                gallery.open_launcher(window, cx);
            }))
            .on_action(cx.listener(|gallery, _: &ShowVolume, window, cx| {
                gallery.set_activity(volume(75), window, cx);
            }))
            .on_action(cx.listener(|gallery, _: &ShowBrightness, window, cx| {
                gallery.set_activity(brightness(80), window, cx);
            }))
            .on_action(cx.listener(|gallery, _: &ShowProgress, window, cx| {
                gallery.show_progress(window, cx);
            }))
            .on_action(cx.listener(|gallery, _: &ShowConfirmation, window, cx| {
                gallery.set_activity(
                    Activity::Confirmation("Copied to Clipboard".into()),
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|gallery, _: &Rest, window, cx| {
                gallery.set_activity(Activity::Idle, window, cx);
            }))
            .on_action(cx.listener(|gallery, _: &OpenSettings, window, cx| {
                gallery.open_settings(window, cx);
            }))
            .child(if self.open {
                island.launcher(self.launcher.clone()).into_any_element()
            } else {
                div()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|gallery, _, window, cx| gallery.open_launcher(window, cx)),
                    )
                    .child(island)
                    .into_any_element()
            })
    }
}

fn saved() -> Activity {
    Activity::Confirmation("Saved to Downloads".into())
}

fn volume(percent: u8) -> Activity {
    Activity::Level {
        icon: if percent == 0 {
            IconName::VolumeX
        } else {
            IconName::Volume2
        },
        label: "Volume".into(),
        percent,
    }
}

fn brightness(percent: u8) -> Activity {
    Activity::Level {
        icon: IconName::Sun,
        label: "Brightness".into(),
        percent,
    }
}

fn settings_options(cx: &App) -> WindowOptions {
    let desired = size(SETTINGS_WIDTH, SETTINGS_HEIGHT);
    let bounds = cx.primary_display().map_or_else(
        || Bounds::centered(None, desired, cx),
        |display| {
            let visible = display.visible_bounds();
            let fitted = size(
                desired.width.min(visible.size.width),
                desired.height.min(visible.size.height),
            );
            Bounds::centered_at(visible.center(), fitted)
        },
    );
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Islandcast Settings".into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn settings_root(window: &mut Window, cx: &mut App) -> Entity<Root> {
    let content = cx.new(|cx| SettingsHost::new(window, cx));
    cx.new(|cx| Root::new(content, window, cx))
}

struct SettingsHost {
    view: Entity<SettingsView>,
    focus: FocusHandle,
}

impl SettingsHost {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let view = cx.new(|cx| {
            SettingsView::new(
                samples::system_commands(),
                DisplaySettings::new(60),
                SettingsPage::SystemActions,
                window,
                cx,
            )
        });
        Self { view, focus }
    }

    fn select(&self, page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.view
            .update(cx, |view, cx| view.select_page(page, window, cx));
    }
}

impl Render for SettingsHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .key_context("GallerySettings")
            .track_focus(&self.focus)
            .on_action(cx.listener(|settings, _: &ShowSystemActions, window, cx| {
                settings.select(SettingsPage::SystemActions, window, cx);
            }))
            .on_action(cx.listener(|settings, _: &ShowDisplay, window, cx| {
                settings.select(SettingsPage::Display, window, cx);
            }))
            .child(self.view.clone())
    }
}
