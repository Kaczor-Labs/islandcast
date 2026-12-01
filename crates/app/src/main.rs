use std::cell::OnceCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, ClipboardItem, Entity,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, WindowingRequest, point,
    px, size,
};
use islandcast::{images, now, scan};
use islandcast_core::Rect;
use islandcast_core::island::{PILL_HEIGHT, PILL_WIDTH, pill_frame};
use islandcast_core::launcher::palette::{Effect, Palette};
use islandcast_core::launcher::ranking::{self, RankingStore};
use islandcast_core::launcher::stored::{self, Stored};
use islandcast_core::launcher::system_action::{self, Confirmation, SystemAction};
use islandcast_core::launcher::{PANEL_HEIGHT, PANEL_WIDTH, panel_frame};
use islandcast_mac::{Panel, displays, on_displays_changed, register_launcher_shortcut};
use islandcast_ui::island::{Morph, Outline, Pill, open_clear_window};
use islandcast_ui::launcher::{Answer, Dialog, Launcher};

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        // The macOS accessory policy keeps Islandcast out of the Dock and menu bar.
        .with_windowing(WindowingRequest::Headless)
        .run(start);
}

/// Where Islandcast keeps what it remembers.
fn data_folder() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Islandcast"))
}

fn read(file: &str) -> Option<String> {
    std::fs::read_to_string(data_folder()?.join(file)).ok()
}

fn write(file: &str, text: &str) {
    let Some(folder) = data_folder() else { return };
    if std::fs::create_dir_all(&folder).is_err() || std::fs::write(folder.join(file), text).is_err()
    {
        eprintln!("Islandcast could not save {file}");
    }
}

fn load(palette: &mut Palette) {
    if let Some(text) = read(stored::FILE_NAME) {
        Stored::from_json(&text).apply(palette);
    }
    if let Some(text) = read(ranking::FILE_NAME) {
        palette.ranking = RankingStore::from_json(&text, now());
    }
}

fn save(palette: &Palette) {
    write(stored::FILE_NAME, &Stored::of(palette).to_json());
    write(ranking::FILE_NAME, &palette.ranking.to_json());
}

fn start(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| theme.cursor_blink = CursorBlink::steady());
    islandcast_mac::install_romanization();

    // Bound once both windows exist; the views' callbacks reach the island through it.
    let island: Rc<OnceCell<Rc<Island>>> = Rc::new(OnceCell::new());
    let later = |act: fn(&Rc<Island>, &mut AsyncApp)| {
        let island = island.clone();
        move |cx: &mut App| {
            let island = island.clone();
            // AppKit frame and focus changes can call back into GPUI, so they run in their own
            // tasks, after gpui has let go of the app state.
            cx.spawn(async move |cx| {
                if let Some(island) = island.get() {
                    act(island, cx);
                }
            })
            .detach();
        }
    };

    // The Kit root paints an opaque theme background. The resting window needs its system blur.
    let pill = cx
        .open_window(panel_options(PILL_WIDTH, PILL_HEIGHT), |_, cx| {
            cx.new(|_| Pill::new(later(Island::toggle), show_menu))
        })
        .and_then(|window| window.update(cx, |_, window, _| Panel::adopt_pill(window)))
        .expect("the island window opens")
        .expect("the island window is an AppKit panel");

    let mut palette = Palette::new(scan());
    load(&mut palette);
    let view_slot = Rc::new(OnceCell::new());
    let (window, morph) = open_clear_window(panel_options(PANEL_WIDTH, PANEL_HEIGHT), cx, {
        let view_slot = view_slot.clone();
        let outline_island = island.clone();
        let closed = later(Island::finish_hide);
        move |window, cx| {
            let view = cx.new(|cx| {
                Launcher::new(
                    palette,
                    images(),
                    env!("CARGO_PKG_VERSION"),
                    now,
                    window,
                    cx,
                )
            });
            let _ = view_slot.set(view.clone());
            cx.new(|_| {
                Morph::new(
                    view.into(),
                    (PILL_WIDTH as f32, PILL_HEIGHT as f32),
                    (PANEL_WIDTH as f32, PANEL_HEIGHT as f32),
                    move |outline, _| {
                        if let Some(island) = outline_island.get() {
                            island
                                .launcher
                                .set_outline(outline_rect(outline), f64::from(outline.radius));
                        }
                    },
                    closed,
                )
            })
        }
    })
    .expect("the launcher window opens");
    let launcher = window
        .update(cx, |_, window, _| Panel::adopt_launcher(window))
        .expect("the launcher window remains open")
        .expect("the launcher window is an AppKit panel");
    let view: Entity<Launcher> = view_slot
        .get()
        .expect("the launcher view was built")
        .clone();
    let bound = Rc::new(Island {
        pill,
        launcher,
        window,
        morph,
        view: view.clone(),
    });
    let _ = island.set(bound.clone());

    let place = later(Island::place);
    place(cx);
    {
        let executor = cx.foreground_executor().clone();
        let island = bound.clone();
        on_displays_changed(move || {
            let island = island.clone();
            executor.spawn(async move { island.place_now() }).detach();
        });
    }
    {
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        let view = view.clone();
        islandcast_mac::on_running_applications_changed(move || {
            let (view, mut app) = (view.clone(), app.clone());
            executor
                .spawn(async move {
                    let running = islandcast_mac::running_applications();
                    view.update(&mut app, |view, cx| view.set_running(running, cx));
                })
                .detach();
        });
    }

    cx.subscribe(&view, {
        let island = bound.clone();
        move |view, effect: &Effect, cx| perform(&island, &view, effect.clone(), cx)
    })
    .detach();
    cx.subscribe(&view, {
        let island = bound.clone();
        move |_, answer: &Answer, cx| match *answer {
            Answer::Run(action) => run_system_action(&island, action, cx),
            Answer::OpenSettings(url) => {
                islandcast_mac::open_settings_url(url);
                later_hide(&island, cx);
            }
            Answer::Nothing => {}
        }
    })
    .detach();

    let executor = cx.foreground_executor().clone();
    let app = cx.to_async();
    match register_launcher_shortcut(move || {
        let island = bound.clone();
        let mut app = app.clone();
        executor
            .spawn(async move { Island::toggle(&island, &mut app) })
            .detach();
    }) {
        Ok(()) => eprintln!("Islandcast registered the launcher shortcut"),
        Err(error) => eprintln!("Islandcast could not register the launcher shortcut: {error}"),
    }
}

fn outline_rect(outline: Outline) -> Rect {
    Rect {
        x: f64::from(outline.x),
        y: f64::from(outline.y),
        width: f64::from(outline.width),
        height: f64::from(outline.height),
    }
}

fn later_hide(island: &Rc<Island>, cx: &mut App) {
    let island = island.clone();
    cx.spawn(async move |cx| island.hide(cx)).detach();
}

/// Carries out what the launcher's rules decided.
fn perform(island: &Rc<Island>, view: &Entity<Launcher>, effect: Effect, cx: &mut App) {
    match effect {
        Effect::Hide => later_hide(island, cx),
        Effect::Launch(path) => islandcast_mac::open_application(&path),
        Effect::ShowInFinder(path) => islandcast_mac::show_in_finder(&path),
        Effect::Quit {
            path,
            bundle_id,
            force,
        } => {
            // The launcher stays put when there was nothing to quit.
            if islandcast_mac::quit_application(&bundle_id, &path, force) {
                later_hide(island, cx);
            }
        }
        Effect::Restart { path, bundle_id } => {
            if !islandcast_mac::quit_application(&bundle_id, &path, false) {
                return;
            }
            cx.spawn(async move |cx| {
                // Up to five seconds for the app to leave; one that refuses is left running.
                for _ in 0..100 {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    if !islandcast_mac::is_application_running(&bundle_id, &path) {
                        islandcast_mac::open_application(&path);
                        return;
                    }
                }
            })
            .detach();
        }
        Effect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
        Effect::Save => save(view.read(cx).palette()),
        Effect::RunSystemAction(action) => {
            let prompt = match action.confirmation() {
                Confirmation::Computed => {
                    let targets = islandcast_mac::quit_all_target_count();
                    if targets == 0 {
                        later_hide(island, cx);
                        return;
                    }
                    system_action::quit_all_prompt(targets)
                }
                _ => action.prompt(islandcast_mac::finder_warns_before_emptying_trash()),
            };
            match prompt {
                Some(prompt) => view.update(cx, |view, cx| {
                    view.ask(
                        Dialog {
                            symbol: prompt.symbol,
                            title: prompt.title,
                            message: prompt.message,
                            confirm_title: Some(prompt.confirm_title),
                            answer: Answer::Run(action),
                        },
                        cx,
                    );
                }),
                None => run_system_action(island, action, cx),
            }
        }
        // Islandcast lists no commands yet.
        Effect::RunCommand(_) => {}
        Effect::QuitIslandcast => cx.quit(),
    }
}

/// Puts the launcher away, runs the action off the main thread, and brings the launcher back
/// only to say why an action failed.
fn run_system_action(island: &Rc<Island>, action: SystemAction, cx: &mut App) {
    let island = island.clone();
    cx.spawn(async move |cx| {
        island.hide(cx);
        let outcome = cx
            .background_spawn(async move { islandcast_mac::run_system_action(action) })
            .await;
        let Err(failure) = outcome else { return };
        let dialog = Dialog {
            symbol: "exclamationmark.triangle",
            title: format!("“{}” Failed", action.name()),
            message: failure.message,
            confirm_title: failure
                .settings_url
                .map(|_| "Open System Settings…".to_owned()),
            answer: failure
                .settings_url
                .map_or(Answer::Nothing, Answer::OpenSettings),
        };
        island.show(cx);
        island.view.update(cx, |view, cx| view.ask(dialog, cx));
    })
    .detach();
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

/// The two panels and the views in the launcher's.
struct Island {
    pill: Panel,
    launcher: Panel,
    window: AnyWindowHandle,
    morph: Entity<Morph>,
    view: Entity<Launcher>,
}

impl Island {
    fn resting_frame() -> Option<Rect> {
        pill_frame(&displays())
    }

    fn place(island: &Rc<Self>, _: &mut AsyncApp) {
        island.place_now();
    }

    /// Puts whichever panel is showing where the displays now say it belongs.
    fn place_now(&self) {
        let frame = Self::resting_frame();
        if self.launcher.is_visible() {
            self.launcher.place(frame.map(panel_frame));
        } else {
            self.pill.place(frame);
        }
    }

    fn toggle(island: &Rc<Self>, cx: &mut AsyncApp) {
        let opening = island
            .window
            .update(cx, |_, _, cx| island.morph.read(cx).is_opening_or_open())
            .unwrap_or(false);
        if opening {
            island.hide(cx);
        } else {
            island.show(cx);
        }
    }

    /// Swaps the pill for the launcher's panel, drawn as the pill, and lets it grow.
    fn show(self: &Rc<Self>, cx: &mut AsyncApp) {
        let Some(frame) = Self::resting_frame() else {
            return;
        };
        let running = islandcast_mac::running_applications();
        let presented = self.window.update(cx, |_, window, cx| {
            self.view.update(cx, |view, cx| {
                view.set_running(running, cx);
                view.present(window, cx);
            });
            self.morph.update(cx, |morph, cx| morph.open(cx));
        });
        if presented.is_err() || self.launcher.is_visible() {
            return;
        }
        self.launcher.set_outline(
            Rect {
                x: (PANEL_WIDTH - PILL_WIDTH) / 2.0,
                y: 0.0,
                width: PILL_WIDTH,
                height: PILL_HEIGHT,
            },
            PILL_HEIGHT / 2.0,
        );
        self.launcher.place(Some(panel_frame(frame)));
        self.pill.place(None);
        self.launcher.make_key();
        let island = Rc::downgrade(self);
        let executor = cx.foreground_executor().clone();
        let app = cx.clone();
        self.launcher.watch_outside_click(move || {
            let (island, mut app) = (island.clone(), app.clone());
            executor
                .spawn(async move {
                    if let Some(island) = island.upgrade() {
                        island.hide(&mut app);
                    }
                })
                .detach();
        });
    }

    /// Starts the shrink; `finish_hide` swaps the panels back when it is done.
    fn hide(&self, cx: &mut AsyncApp) {
        let _ = self.window.update(cx, |_, _, cx| {
            self.morph.update(cx, |morph, cx| morph.close(cx))
        });
    }

    fn finish_hide(island: &Rc<Self>, cx: &mut AsyncApp) {
        island.launcher.place(None);
        island.pill.place(Self::resting_frame());
        // The next summon lists what is installed now.
        let view = island.view.clone();
        cx.spawn(async move |cx| {
            let index = cx.background_spawn(async { scan() }).await;
            view.update(cx, |view, cx| {
                view.palette_mut().index = index;
                cx.notify();
            });
        })
        .detach();
    }
}

fn show_menu(cx: &mut App) {
    // The menu runs its own event loop, so open it after gpui has let go of the app state.
    cx.spawn(async |_| islandcast_mac::show_menu()).detach();
}
