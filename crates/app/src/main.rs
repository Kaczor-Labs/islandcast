use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, ClipboardItem, Entity, SharedString,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, WindowingRequest, point,
    px, size,
};
use islandcast::{images, now, scan};
use islandcast_core::Rect;
use islandcast_core::chord::Chord;
use islandcast_core::island::{PILL_HEIGHT, PILL_WIDTH, pill_frame};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::index::Kind;
use islandcast_core::launcher::palette::{Effect, Palette};
use islandcast_core::launcher::ranking::{self, RankingStore};
use islandcast_core::launcher::search_text::SearchSensitivity;
use islandcast_core::launcher::stored::{self, Stored};
use islandcast_core::launcher::system_action::{self, Confirmation, SystemAction};
use islandcast_core::launcher::{PANEL_HEIGHT, PANEL_WIDTH, panel_frame};
use islandcast_core::settings::tab::Tab;
use islandcast_core::settings::{WINDOW_HEIGHT, WINDOW_WIDTH, window_frame};
use islandcast_mac::{
    KeyCapture, Panel, displays, on_displays_changed, on_launcher_shortcut, set_launcher_shortcut,
};
use islandcast_ui::island::{Morph, Outline, Pill};
use islandcast_ui::launcher::settings::Items;
use islandcast_ui::launcher::{Answer, Dialog, Launcher};
use islandcast_ui::settings::about::{About, OpenLink};
use islandcast_ui::settings::general::{Change, General, Values};
use islandcast_ui::settings::{Close, Settings};

use std::time::Instant;

use islandcast_mac::app_settings::{self, MenuBarItem};
use islandcast_mac::settings_input_source;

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

/// Loads what was stored into the palette and returns the chord that summons the launcher.
fn load(palette: &mut Palette) -> Option<Chord> {
    let stored = read(stored::FILE_NAME)
        .map(|text| Stored::from_json(&text))
        .unwrap_or_default();
    let shortcut = stored.shortcut();
    stored.apply(palette);
    if let Some(text) = read(ranking::FILE_NAME) {
        palette.ranking = RankingStore::from_json(&text, now());
    }
    shortcut
}

fn save(palette: &Palette, shortcut: Option<Chord>) {
    write(stored::FILE_NAME, &Stored::of(palette, shortcut).to_json());
    write(ranking::FILE_NAME, &palette.ranking.to_json());
}

/// What the General page shows for these settings.
fn general_values(
    palette: &Palette,
    shortcut: Option<Chord>,
    shortcut_note: Option<SharedString>,
) -> Values {
    Values {
        shortcut,
        shortcut_note,
        shows_suggestions: palette.shows_suggestions,
        sensitivities: SearchSensitivity::ALL
            .iter()
            .map(|sensitivity| sensitivity.title().into())
            .collect(),
        sensitivity: SearchSensitivity::ALL
            .iter()
            .position(|sensitivity| *sensitivity == palette.sensitivity)
            .unwrap_or_default(),
        ranking_is_empty: palette.ranking.is_empty(),
        preferences: palette.preferences.clone(),
        launch_at_login: app_settings::launch_at_login(),
        login_note: None,
        system_number_format: palette.system_number_format,
        input_sources: settings_input_source::options(),
    }
}

fn start(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| theme.cursor_blink = CursorBlink::steady());
    islandcast_mac::install_romanization();

    // Bound once every window exists; the views' callbacks reach the island through it.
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
    let shortcut = load(&mut palette);
    palette.system_number_format = app_settings::number_format();
    let preferences = palette.preferences.clone();
    let view_slot = Rc::new(OnceCell::new());
    let (window, morph) = gpui_kit::open_window(panel_options(PANEL_WIDTH, PANEL_HEIGHT), cx, {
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
    let settings = open_settings(
        &view,
        shortcut,
        &island,
        later(Island::finish_hide_settings),
        cx,
    );
    let (general, about, settings_view) = (
        settings.general.clone(),
        settings.about.clone(),
        settings.view.clone(),
    );
    let bound = Rc::new(Island {
        pill,
        launcher,
        window,
        morph,
        view: view.clone(),
        settings,
        shortcut: Cell::new(shortcut),
        shortcut_note: RefCell::new(None),
        capture: RefCell::new(None),
        launcher_closed_at: Cell::new(None),
        menu_bar: RefCell::new(None),
        input_source: RefCell::new(None),
        login_note: RefCell::new(None),
    });
    let _ = island.set(bound.clone());
    bound.set_animations(preferences.animations_enabled, cx);
    bound.set_menu_bar(preferences.show_in_menu_bar, cx);
    bound.set_shows_in_captures(preferences.island_shows_in_captures);
    bound.watch_general_preferences(cx);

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
                islandcast_mac::open_url(url);
                later_hide(&island, cx);
            }
            Answer::Nothing => {}
        }
    })
    .detach();
    cx.subscribe(&settings_view, {
        let island = bound.clone();
        move |_, _: &Close, cx| {
            let island = island.clone();
            cx.spawn(async move |cx| island.hide_settings(cx)).detach();
        }
    })
    .detach();
    cx.subscribe(&general, {
        let island = bound.clone();
        move |_, change: &Change, cx| {
            let (island, change) = (island.clone(), change.clone());
            cx.spawn(async move |cx| island.apply(change, cx)).detach();
        }
    })
    .detach();
    cx.subscribe(&about, |_, link: &OpenLink, _| {
        islandcast_mac::open_url(link.0);
    })
    .detach();

    let executor = cx.foreground_executor().clone();
    let app = cx.to_async();
    let summoned = on_launcher_shortcut({
        let island = bound.clone();
        move || {
            let island = island.clone();
            let mut app = app.clone();
            executor
                .spawn(async move { Island::toggle(&island, &mut app) })
                .detach();
        }
    });
    if let Err(error) = summoned {
        eprintln!("Islandcast cannot hear the launcher shortcut: {error}");
    }
    bound.register_shortcut();
}

/// Opens the hidden Settings window: its pages, and the surface that grows it out of the pill.
fn open_settings(
    launcher: &Entity<Launcher>,
    shortcut: Option<Chord>,
    island: &Rc<OnceCell<Rc<Island>>>,
    closed: impl Fn(&mut App) + 'static,
    cx: &mut App,
) -> SettingsWindow {
    let values = general_values(launcher.read(cx).palette(), shortcut, None);
    let views = Rc::new(OnceCell::new());
    let (window, morph) = gpui_kit::open_window(panel_options(WINDOW_WIDTH, WINDOW_HEIGHT), cx, {
        let (views, launcher, island) = (views.clone(), launcher.clone(), island.clone());
        move |window, cx| {
            let general = cx.new(|cx| General::new(values, images(), window, cx));
            let about = cx.new(|_| About::new(env!("CARGO_PKG_VERSION"), images()));
            let items = |kind, window: &mut gpui_kit::Window, cx: &mut App| {
                cx.new(|cx| Items::new(launcher.clone(), kind, images(), window, cx))
            };
            let panes = vec![
                (Tab::General, general.clone().into()),
                (
                    Tab::Applications,
                    items(Kind::Application, window, cx).into(),
                ),
                (
                    Tab::SystemActions,
                    items(Kind::SystemAction, window, cx).into(),
                ),
                (Tab::About, about.clone().into()),
                (
                    Tab::SystemSettings,
                    cx.new(|cx| {
                        islandcast_ui::settings::system_settings::page(
                            launcher.clone(),
                            images(),
                            window,
                            cx,
                        )
                    })
                    .into(),
                ),
            ];
            let view = cx.new(|cx| Settings::new(panes, images(), window, cx));
            let _ = views.set((view.clone(), general, about));
            cx.new(|_| {
                Morph::new(
                    view.into(),
                    (PILL_WIDTH as f32, PILL_HEIGHT as f32),
                    (WINDOW_WIDTH as f32, WINDOW_HEIGHT as f32),
                    move |outline, _| {
                        if let Some(island) = island.get() {
                            island
                                .settings
                                .panel
                                .set_outline(outline_rect(outline), f64::from(outline.radius));
                        }
                    },
                    closed,
                )
            })
        }
    })
    .expect("the Settings window opens");
    let panel = window
        .update(cx, |_, window, _| Panel::adopt_settings(window))
        .expect("the Settings window remains open")
        .expect("the Settings window is an AppKit panel");
    let (view, general, about) = views.get().expect("the Settings views were built").clone();
    SettingsWindow {
        panel,
        window,
        morph,
        view,
        general,
        about,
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

fn later_settings(island: &Rc<Island>, tab: Option<Tab>, cx: &mut App) {
    let island = island.clone();
    cx.spawn(async move |cx| island.show_settings(tab, cx))
        .detach();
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
        Effect::Save => save(view.read(cx).palette(), island.shortcut.get()),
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
        Effect::RunCommand(id) => match Command::for_entry_id(&id) {
            Some(Command::Settings) => later_settings(island, None, cx),
            Some(Command::About) => later_settings(island, Some(Tab::About), cx),
            Some(Command::Quit) => cx.quit(),
            None => {}
        },
        Effect::QuitIslandcast => cx.quit(),
        Effect::HideAndPopToRoot => {
            let island = island.clone();
            cx.spawn(async move |cx| {
                island.hide(cx);
                island.launcher_closed_at.set(None);
            })
            .detach();
        }
        Effect::OpenSystemSettings(bundle_id) => {
            islandcast_mac::open_url(&format!("x-apple.systempreferences:{bundle_id}"));
        }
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

/// The Settings panel and the views in it.
struct SettingsWindow {
    panel: Panel,
    window: AnyWindowHandle,
    morph: Entity<Morph>,
    view: Entity<Settings>,
    general: Entity<General>,
    about: Entity<About>,
}

/// The three panels, the views in them and what the app itself remembers.
struct Island {
    pill: Panel,
    launcher: Panel,
    window: AnyWindowHandle,
    morph: Entity<Morph>,
    view: Entity<Launcher>,
    settings: SettingsWindow,
    /// The chord that summons the launcher.
    shortcut: Cell<Option<Chord>>,
    /// Why macOS did not take that chord.
    shortcut_note: RefCell<Option<SharedString>>,
    /// Hears the keys while the recorder is recording.
    capture: RefCell<Option<KeyCapture>>,
    launcher_closed_at: Cell<Option<Instant>>,
    menu_bar: RefCell<Option<MenuBarItem>>,
    input_source: RefCell<Option<settings_input_source::Session>>,
    login_note: RefCell<Option<SharedString>>,
}

/// The pill's outline inside a panel `width` points wide, where a surface starts to grow.
fn pill_outline(width: f64) -> Rect {
    Rect {
        x: (width - PILL_WIDTH) / 2.0,
        y: 0.0,
        width: PILL_WIDTH,
        height: PILL_HEIGHT,
    }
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
        if self.settings.panel.is_visible() {
            self.settings.panel.place(frame.map(window_frame));
        } else if self.launcher.is_visible() {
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
        if self.launcher.is_visible()
            && self
                .window
                .update(cx, |_, _, cx| self.morph.read(cx).is_opening_or_open())
                .unwrap_or(false)
        {
            self.launcher.make_key();
            return;
        }
        if self.settings.panel.is_visible() {
            // One surface grows out of the pill at a time: Settings makes way at once.
            let settings = &self.settings;
            let _ = settings.window.update(cx, |_, _, cx| {
                settings
                    .general
                    .update(cx, |general, cx| general.stop_recording(cx));
                settings.morph.update(cx, |morph, cx| morph.close_now(cx));
            });
            settings.panel.place(None);
        }
        let running = islandcast_mac::running_applications();
        let closed_at = self.launcher_closed_at.take();
        let age =
            closed_at.map(|closed_at| cx.background_executor().now().duration_since(closed_at));
        let mut input_source = None;
        let presented = self.window.update(cx, |_, window, cx| {
            self.view.update(cx, |view, cx| {
                view.set_running(running, cx);
                let preferences = &view.palette().preferences;
                input_source.clone_from(&preferences.input_source);
                if age.is_some_and(|age| age < preferences.pop_to_root_timeout.duration()) {
                    view.present_preserving_search(window, cx);
                } else {
                    view.present(window, cx);
                }
            });
            self.morph.update(cx, |morph, cx| morph.open(cx));
        });
        if presented.is_err() {
            return;
        }
        let mut session = input_source
            .as_deref()
            .and_then(settings_input_source::Session::begin);
        if !self.launcher.is_visible() {
            self.launcher
                .set_outline(pill_outline(PANEL_WIDTH), PILL_HEIGHT / 2.0);
            self.launcher.place(Some(panel_frame(frame)));
            self.pill.place(None);
        }
        self.launcher.make_key();
        if let Some(session) = &mut session {
            session.apply(&self.launcher);
        }
        self.input_source.replace(session);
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
        let closed = self.window.update(cx, |_, _, cx| {
            self.morph.update(cx, |morph, cx| {
                let was_open = morph.is_opening_or_open();
                morph.close(cx);
                was_open
            })
        });
        if matches!(closed, Ok(true)) {
            self.launcher_closed_at
                .set(Some(cx.background_executor().now()));
            self.input_source.take();
        }
    }

    fn finish_hide(island: &Rc<Self>, cx: &mut AsyncApp) {
        island.launcher.place(None);
        if !island.settings.panel.is_visible() {
            island.pill.place(Self::resting_frame());
        }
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

/// Settings: its window, and what its General page changes.
impl Island {
    /// Swaps whatever is showing for the Settings panel, drawn as the pill, and lets it grow.
    /// A window already open only moves to `tab`.
    fn show_settings(&self, tab: Option<Tab>, cx: &mut AsyncApp) {
        let Some(frame) = Self::resting_frame() else {
            return;
        };
        // The launcher makes way at once; its own shrink would end with the pill back.
        let closed = self.window.update(cx, |_, _, cx| {
            self.morph.update(cx, |morph, cx| {
                let was_open = morph.is_opening_or_open();
                morph.close_now(cx);
                was_open
            })
        });
        if matches!(closed, Ok(true)) {
            self.launcher_closed_at
                .set(Some(cx.background_executor().now()));
        }
        self.launcher.place(None);
        self.input_source.take();
        let values = self.general_values(cx);
        let settings = &self.settings;
        let presented = settings.window.update(cx, |_, window, cx| {
            let is_open = settings.morph.read(cx).is_opening_or_open();
            settings
                .view
                .update(cx, |view, cx| view.present(tab, is_open, cx));
            settings
                .general
                .update(cx, |general, cx| general.set_values(values, window, cx));
            settings.morph.update(cx, |morph, cx| morph.open(cx));
        });
        if presented.is_err() {
            return;
        }
        if !settings.panel.is_visible() {
            settings
                .panel
                .set_outline(pill_outline(WINDOW_WIDTH), PILL_HEIGHT / 2.0);
            settings.panel.place(Some(window_frame(frame)));
            self.pill.place(None);
        }
        settings.panel.make_key();
    }

    /// Starts the shrink; `finish_hide_settings` swaps the panels back when it is done.
    fn hide_settings(&self, cx: &mut AsyncApp) {
        let settings = &self.settings;
        let _ = settings.window.update(cx, |_, _, cx| {
            settings
                .general
                .update(cx, |general, cx| general.stop_recording(cx));
            settings.morph.update(cx, |morph, cx| morph.close(cx));
        });
    }

    fn finish_hide_settings(island: &Rc<Self>, _: &mut AsyncApp) {
        island.settings.panel.place(None);
        if !island.launcher.is_visible() {
            island.pill.place(Self::resting_frame());
        }
    }

    fn general_values(&self, cx: &mut AsyncApp) -> Values {
        let note = self.shortcut_note.borrow().clone();
        self.view.update(cx, |view, _| {
            let mut values = general_values(view.palette(), self.shortcut.get(), note);
            values.login_note = self.login_note.borrow().clone();
            values
        })
    }

    /// Hands the launcher's chord to macOS and notes a refusal for the General page.
    fn register_shortcut(&self) {
        let note = set_launcher_shortcut(self.shortcut.get())
            .err()
            .map(|error| {
                eprintln!("Islandcast could not register the launcher shortcut: {error}");
                "macOS did not take this shortcut. Record another one.".into()
            });
        self.shortcut_note.replace(note);
    }

    /// Carries out a change asked for on the General page, stores it and shows the result.
    fn apply(self: &Rc<Self>, change: Change, cx: &mut AsyncApp) {
        match change {
            Change::Recording(true) => {
                // The chord in force must reach the recorder instead of summoning the launcher.
                let _ = set_launcher_shortcut(None);
                let general = self.settings.general.clone();
                let executor = cx.foreground_executor().clone();
                let app = cx.clone();
                let capture = KeyCapture::start(move |chord| {
                    let (general, mut app) = (general.clone(), app.clone());
                    // In a task of its own: the monitor runs inside AppKit's event dispatch.
                    executor
                        .spawn(async move {
                            general.update(&mut app, |general, cx| general.key_pressed(chord, cx));
                        })
                        .detach();
                    // While it records, the recorder takes every key.
                    true
                });
                self.capture.replace(capture);
            }
            Change::Recording(false) => {
                self.capture.take();
                self.register_shortcut();
            }
            Change::Shortcut(chord) => {
                self.shortcut.set(chord);
                // A recording still under way registers the chord when it stops.
                if self.capture.borrow().is_none() {
                    self.register_shortcut();
                }
                self.edit_palette(cx, |_| {});
            }
            Change::ShowsSuggestions(shown) => {
                self.edit_palette(cx, |palette| palette.shows_suggestions = shown);
            }
            Change::Sensitivity(index) => {
                if let Some(&sensitivity) = SearchSensitivity::ALL.get(index) {
                    self.edit_palette(cx, |palette| palette.sensitivity = sensitivity);
                }
            }
            Change::ResetRanking => self.edit_palette(cx, |palette| palette.ranking.reset_all()),
            Change::LaunchAtLogin(enabled) => {
                let note = app_settings::set_launch_at_login(enabled)
                    .err()
                    .map(SharedString::from);
                self.login_note.replace(note);
            }
            Change::ShowInMenuBar(shows) => {
                self.edit_palette(cx, |palette| palette.preferences.show_in_menu_bar = shows);
                cx.update(|cx| self.set_menu_bar(shows, cx));
            }
            Change::PopToRoot(timeout) => {
                self.edit_palette(cx, |palette| {
                    palette.preferences.pop_to_root_timeout = timeout
                });
            }
            Change::EscapeBehavior(behavior) => {
                self.edit_palette(cx, |palette| {
                    palette.preferences.escape_key_behavior = behavior
                });
            }
            Change::InputSource(source) => {
                self.edit_palette(cx, |palette| palette.preferences.input_source = source);
            }
            Change::ShowAnimations(shows) => {
                self.edit_palette(cx, |palette| palette.preferences.animations_enabled = shows);
                cx.update(|cx| self.set_animations(shows, cx));
            }
            Change::CalcNumberStyle(style) => {
                self.edit_palette(cx, |palette| palette.preferences.calc_number_style = style);
            }
        }
        self.refresh_general(cx);
    }

    fn refresh_general(&self, cx: &mut AsyncApp) {
        let values = self.general_values(cx);
        let settings = &self.settings;
        let _ = settings.window.update(cx, |_, window, cx| {
            settings
                .general
                .update(cx, |general, cx| general.set_values(values, window, cx));
        });
    }

    /// Changes the launcher's settings and stores them.
    fn edit_palette(&self, cx: &mut AsyncApp, edit: impl FnOnce(&mut Palette)) {
        let shortcut = self.shortcut.get();
        self.view.update(cx, |view, cx| {
            edit(view.palette_mut());
            save(view.palette(), shortcut);
            cx.notify();
        });
    }
}

fn show_menu(cx: &mut App) {
    // The menu runs its own event loop, so open it after gpui has let go of the app state.
    cx.spawn(async |_| islandcast_mac::show_menu()).detach();
}

impl Island {
    fn set_animations(&self, enabled: bool, cx: &mut App) {
        self.morph
            .update(cx, |morph, _| morph.set_animations_enabled(enabled));
        self.settings
            .morph
            .update(cx, |morph, _| morph.set_animations_enabled(enabled));
    }

    fn set_shows_in_captures(&self, shows: bool) {
        self.pill.set_shows_in_captures(shows);
        self.launcher.set_shows_in_captures(shows);
        self.settings.panel.set_shows_in_captures(shows);
    }

    fn set_menu_bar(self: &Rc<Self>, shows: bool, cx: &App) {
        let mut item = self.menu_bar.borrow_mut();
        if !shows {
            item.take();
        } else if item.is_none() {
            let executor = cx.foreground_executor().clone();
            let app = cx.to_async();
            let callback = |action: fn(&Rc<Island>, &mut AsyncApp)| {
                let island = Rc::downgrade(self);
                let executor = executor.clone();
                let app = app.clone();
                move || {
                    let island = island.clone();
                    let mut app = app.clone();
                    executor
                        .spawn(async move {
                            if let Some(island) = island.upgrade() {
                                action(&island, &mut app);
                            }
                        })
                        .detach();
                }
            };
            *item = Some(MenuBarItem::new(
                callback(Island::show),
                callback(|island, cx| {
                    island.show_settings(None, cx);
                }),
            ));
        }
    }

    fn watch_general_preferences(self: &Rc<Self>, cx: &App) {
        let island = Rc::downgrade(self);
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        let refresh = move |locale_changed: bool| {
            let island = island.clone();
            let mut app = app.clone();
            executor
                .spawn(async move {
                    let Some(island) = island.upgrade() else {
                        return;
                    };
                    if locale_changed {
                        island.view.update(&mut app, |view, cx| {
                            view.palette_mut().system_number_format = app_settings::number_format();
                            cx.notify();
                        });
                    }
                    island.refresh_general(&mut app);
                })
                .detach();
        };
        app_settings::on_number_format_changed({
            let refresh = refresh.clone();
            move || refresh(true)
        });
        settings_input_source::on_options_changed(move || refresh(false));
    }
}
