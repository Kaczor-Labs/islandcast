mod ai_usage;
mod alarm;
mod app_hotkeys;
mod archives;
mod backup;
mod bluetooth;
mod display_sound;
mod hyper_key;
mod push;
mod text_items;
mod timer;
mod transcription_server;

use std::cell::{Cell, OnceCell, RefCell};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, ClipboardItem, Entity, SharedString, Task,
    TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    WindowingRequest, point, px, size,
};
use islandcast::{command_index, images, now, scan};
use islandcast_core::Rect;
use islandcast_core::chord::Chord;
use islandcast_core::island::{Appearance, PILL_HEIGHT, PILL_WIDTH, pill_frame_with};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::index::Kind;
use islandcast_core::launcher::palette::{Effect, Palette};
use islandcast_core::launcher::ranking::{self, RankingStore};
use islandcast_core::launcher::search_text::SearchSensitivity;
use islandcast_core::launcher::stored::{self, Stored};
use islandcast_core::launcher::system_action::{self, Confirmation, SystemAction};
use islandcast_core::launcher::{PANEL_HEIGHT, PANEL_WIDTH};
use islandcast_core::settings::tab::Tab;
use islandcast_core::settings::{WINDOW_HEIGHT, WINDOW_WIDTH, valid_json_file};
use islandcast_mac::hyper_key::KeyCapture;
use islandcast_mac::{
    Panel, displays, on_displays_changed, on_launcher_shortcut, set_launcher_shortcut,
};
use islandcast_ui::island::{Morph, Outline, Pill, open_clear_window};
use islandcast_ui::launcher::settings::{Items, ScopesChange};
use islandcast_ui::launcher::{Answer, Dialog, Launcher};
use islandcast_ui::settings::about::{About, OpenLink};
use islandcast_ui::settings::general::{Change, General, Values};
use islandcast_ui::settings::{Close, EndRecording, Settings};

mod capture;
mod clipboard;
mod day;
mod dictation;
mod downloads_extras;
mod emoji;
mod file_search;
mod keyboard_mouse;
mod mac_tools;
mod music;
mod processes;
mod script_commands;
mod system_monitor;
mod system_notices;
mod window_management;
use std::time::Instant;

use islandcast_mac::app_settings;
use islandcast_ui::settings::island::{
    Island as IslandSettings, MusicPlayerInIsland, SetAppearance, ShowInCaptures,
    SystemMonitorEnabled,
};

fn main() {
    // A push is a client of the running island: it opens no window and no Dock icon.
    if let Some(code) = push::command(&std::env::args_os().collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    if let Some(result) = islandcast_mac::file_search::helper(std::env::args_os()) {
        if let Err(error) = result {
            eprintln!("Could not build the file index: {error}");
            std::process::exit(1);
        }
        return;
    }
    let _backup_lock = match backup::lock() {
        Ok(lock) => lock,
        Err(error) => {
            eprintln!("Islandcast cannot open its data: {error}");
            return;
        }
    };
    let application = gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        // The macOS accessory policy keeps Islandcast out of the Dock and menu bar.
        .with_windowing(WindowingRequest::Headless);
    application.on_open_urls(|urls| {
        archives::open_urls(&urls);
        downloads_extras::open_urls(urls);
    });
    application.run(start);
}

/// Where Islandcast keeps what it remembers.
fn data_folder() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Islandcast"))
}

fn speech_models(home: &Path) -> PathBuf {
    home.join("Library/Caches/Islandcast/Speech")
}

fn read(file: &str) -> Option<String> {
    std::fs::read_to_string(data_folder()?.join(file)).ok()
}

fn write(file: &str, text: &str) {
    let Some(folder) = data_folder() else { return };
    if let Err(error) = write_settings_file(&folder, file, text) {
        eprintln!("Islandcast could not save {file}: {error}");
    }
}

fn write_settings_file(folder: &Path, file: &str, text: &str) -> io::Result<()> {
    let path = folder.join(file);
    match fs::read(&path) {
        Ok(previous) if previous == text.as_bytes() => return Ok(()),
        Ok(previous) if !valid_json_file(file, &previous) => {
            let backup = folder.join(format!("{file}.corrupt"));
            let mut temporary = tempfile::Builder::new()
                .prefix(&format!("{file}.corrupt-"))
                .tempfile_in(folder)?;
            temporary.write_all(&previous)?;
            match temporary.persist_noclobber(backup) {
                Ok(_) => {}
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                    error.file.keep()?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir_all(folder)?,
        Err(error) => return Err(error),
    }

    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    temporary.write_all(text.as_bytes())?;
    temporary.persist(path)?;
    Ok(())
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
        sensitivities: SearchSensitivity::ALL
            .iter()
            .map(|sensitivity| sensitivity.title().into())
            .collect(),
        sensitivity: SearchSensitivity::ALL
            .iter()
            .position(|sensitivity| *sensitivity == palette.sensitivity)
            .unwrap_or_default(),
        ranking_is_empty: palette.ranking.is_empty(),
        shows_suggestions: palette.shows_suggestions,
        preferences: palette.preferences.clone(),
        launch_at_login: app_settings::launch_at_login(),
        login_note: None,
        system_number_format: palette.system_number_format(),
    }
}

fn start(cx: &mut App) {
    let backup_status = backup::restore_on_start();
    let restore_failed = matches!(
        backup_status,
        Some(islandcast_ui::settings::backup::Status::Failure(_))
    );
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| theme.cursor_blink = CursorBlink::steady());
    islandcast_mac::install_romanization();
    let display_sound = display_sound::Feature::start(cx);
    let speech = islandcast_core::downloads_extras::speech_use::SpeechUse::default();
    transcription_server::setup(speech.clone(), cx);

    // Bound once every window exists; the views' callbacks reach the island through it.
    let island: Rc<OnceCell<Rc<Island>>> = Rc::new(OnceCell::new());
    text_items::setup(&island, cx);
    ai_usage::setup(&island, cx);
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
    let pill_window = cx
        .open_window(panel_options(PILL_WIDTH, PILL_HEIGHT), |_, cx| {
            let indicator = cx.new(|_| {
                islandcast_ui::display_sound::Indicator::new(
                    display_sound.feedback.clone(),
                    images(),
                )
            });
            cx.new(|_| Pill::new(later(Island::toggle), show_menu).with_level_indicator(indicator))
        })
        .expect("the island window opens");
    let (pill, pill_view) = pill_window
        .update(cx, |_, window, cx| (Panel::adopt_pill(window), cx.entity()))
        .expect("the island window stays open");
    let pill = pill.expect("the island window is an AppKit panel");

    let mut palette = Palette::new(command_index());
    let shortcut = load(&mut palette);
    let file_home = islandcast_mac::file_search::home();
    palette.set_file_search(palette.file_preferences.enabled.then_some(&file_home));
    let window_management =
        window_management::WindowManagement::new(data_folder(), &mut palette.index);
    // Language & Region's number format; the downloads feature adds exchange rates later.
    palette.set_calculator(
        islandcast_mac::downloads_extras::calculator::environment(None),
        None,
    );
    let preferences = palette.preferences.clone();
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
    let settings = open_settings(
        &view,
        shortcut,
        FeaturePages {
            window_management: &window_management,
            display_sound: &display_sound.controls,
            backup_status,
        },
        cx,
    );
    let (general, about, settings_view) = (
        settings.general.clone(),
        settings.about.clone(),
        settings.view.clone(),
    );
    let hyper_key = hyper_key::HyperKey::start(&island, cx);
    let bound = Rc::new(Island {
        pill,
        launcher,
        window,
        morph,
        view: view.clone(),
        settings,
        shortcut: Cell::new(shortcut),
        hyper_key,
        shortcut_note: RefCell::new(None),
        shortcut_refused: Cell::new(false),
        capture: RefCell::new(None),
        display_sound,
        emoji: emoji::Emoji::default(),
        system_monitor: system_monitor::SystemMonitor::default(),
        file_search: file_search::Feature::new(file_home),
        app_hotkeys: app_hotkeys::AppHotkeys::default(),
        window_management,
        capture_feature: OnceCell::new(),
        pill_view,
        download_pill_width: Cell::new(None),
        alarm_pill_width: Cell::new(None),
        archive_pill_width: Cell::new(None),
        script_pill_width: Cell::new(None),
        system_pill_width: Cell::new(None),
        system_notices: RefCell::default(),
        bluetooth_pill_width: Cell::new(None),
        timer_pill_width: Cell::new(None),
        dictation_pill_width: Cell::new(None),
        launcher_search_expires: Cell::new(None),
        application_scan: RefCell::new(None),
        previous_app_pid: Cell::new(None),
        quit_targets: Cell::default(),
        login_note: RefCell::new(None),
        music: music::Music::default(),
    });
    let _ = island.set(bound.clone());
    cx.observe(&view, {
        let island = Rc::downgrade(&bound);
        move |view, cx| {
            let Some(island) = island.upgrade() else {
                return;
            };
            if !island.morph.read(cx).is_opening_or_open() {
                return;
            }
            if island.morph.read(cx).panel_height() != view.read(cx).panel_height() {
                // AppKit calls GPUI's bounds callback synchronously during a native resize.
                cx.spawn(async move |cx| {
                    if island.launcher.is_visible() && island.launcher_is_open(cx) {
                        let height = cx.read_entity(&island.view, |view, _| view.panel_height());
                        island.launcher.resize_from_top(f64::from(height));
                        island.morph.update(cx, |morph, cx| {
                            morph.set_panel_height(height, cx);
                        });
                        // Notices hang from the launcher's lower edge, which just moved.
                        display_sound::place_feedback(&island, cx);
                        clipboard::place_notice(cx);
                    }
                })
                .detach();
            }
        }
    })
    .detach();
    text_items::launcher_ready(cx);
    clipboard::setup(&bound, cx);
    push::setup(&bound, cx);
    file_search::start(&bound, cx);
    music::start(&bound, cx);
    bound.pill_view.update(cx, |pill, _| {
        pill.on_reveal_download(islandcast_mac::downloads_extras::desktop::reveal);
    });
    bound.set_animations(preferences.animations_enabled, cx);
    bound.set_shows_in_captures(preferences.island_shows_in_captures);
    bound.show_appearance(preferences.island_appearance, cx);
    system_monitor::publish(&bound, preferences.system_monitor_enabled, cx);
    bound.watch_number_format(cx);
    if restore_failed {
        // The user restarted for this restore; say on screen that it did not happen.
        later_settings(&bound, Some(Tab::Backup), cx);
    }
    cx.on_app_quit({
        let island = bound.clone();
        move |_| {
            island.hyper_key.shutdown();
            std::future::ready(())
        }
    })
    .detach();

    display_sound::observe_feedback(&bound, cx);
    let place = later(Island::place);
    place(cx);
    {
        let executor = cx.foreground_executor().clone();
        let island = bound.clone();
        let app = cx.to_async();
        on_displays_changed(move || {
            let island = island.clone();
            let app = app.clone();
            executor
                .spawn(async move { island.place_now(&app) })
                .detach();
        });
    }
    {
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        let island = Rc::downgrade(&bound);
        islandcast_mac::on_running_applications_changed(move || {
            let (island, mut app) = (island.clone(), app.clone());
            executor
                .spawn(async move {
                    // A hidden launcher reads the list when it is next shown.
                    let Some(island) = island
                        .upgrade()
                        .filter(|island| island.launcher.is_visible())
                    else {
                        return;
                    };
                    let running = islandcast_mac::running_applications();
                    island
                        .view
                        .update(&mut app, |view, cx| view.set_running(running, cx));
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
            Answer::SetVolume(level) => display_sound::apply_volume(&island, level, cx),
            Answer::CancelVolume => later_hide(&island, cx),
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
    cx.subscribe(&settings_view, {
        let island = bound.clone();
        move |_, _: &EndRecording, cx| {
            let island = island.clone();
            cx.spawn(async move |cx| island.end_recordings(cx)).detach();
        }
    })
    .detach();
    cx.subscribe(&general, {
        let island = bound.clone();
        move |_, change: &Change, cx| {
            let (island, change) = (island.clone(), *change);
            cx.spawn(async move |cx| island.apply(change, cx)).detach();
        }
    })
    .detach();
    cx.subscribe(&about, |_, link: &OpenLink, _| {
        islandcast_mac::open_url(link.0);
    })
    .detach();
    cx.subscribe(&bound.settings.island, {
        let island = bound.clone();
        move |_, change: &ShowInCaptures, cx| {
            let island = island.clone();
            let shows = change.0;
            cx.spawn(async move |cx| island.set_captures_shown(shows, cx))
                .detach();
        }
    })
    .detach();
    cx.subscribe(&bound.settings.island, {
        let island = bound.clone();
        move |_, change: &SetAppearance, cx| {
            let (island, appearance) = (island.clone(), change.0);
            cx.spawn(async move |cx| island.set_appearance(appearance, cx))
                .detach();
        }
    })
    .detach();
    cx.subscribe(&bound.settings.island, {
        let island = bound.clone();
        move |_, change: &SystemMonitorEnabled, cx| {
            let island = island.clone();
            let enabled = change.0;
            cx.spawn(async move |cx| system_monitor::set_enabled(&island, enabled, cx))
                .detach();
        }
    })
    .detach();
    cx.subscribe(&bound.settings.island, {
        let island = bound.clone();
        move |page, change: &MusicPlayerInIsland, cx| {
            let enabled = change.0;
            island.view.update(cx, |view, _| {
                view.palette_mut().preferences.music_player_enabled = enabled;
                save(view.palette(), island.shortcut.get());
            });
            page.update(cx, |page, cx| page.set_music_player(enabled, cx));
            music::set_enabled(&island, enabled, cx);
        }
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
    Island::rescan(&bound, cx);
    app_hotkeys::start(&bound, cx);
    watch_search_scopes(&bound, cx);
    emoji::start(&bound, cx);
    window_management::wire(&bound, cx);
    capture::setup(&bound, cx);
    timer::setup(&bound, cx);
    downloads_extras::setup(&bound, speech.clone(), cx);
    dictation::setup(&bound, speech, cx);
    archives::setup(&bound, cx);
    script_commands::setup(&bound, cx);
    system_notices::setup(&bound, cx);
    bluetooth::setup(&bound, cx);
    day::setup(&bound, cx);
    alarm::setup(&bound, cx);
}

/// Does what the Applications page's Search Scopes ask: opens the panel that adds some, and
/// reads the applications again once the list has changed.
fn watch_search_scopes(island: &Rc<Island>, cx: &mut App) {
    let weak = Rc::downgrade(island);
    cx.subscribe(
        &island.settings.applications,
        move |page, change: &ScopesChange, cx| match change {
            ScopesChange::Add => {
                let page = page.downgrade();
                let cx = cx.to_async();
                islandcast_mac::choose_search_scopes(move |paths| {
                    // The page stores them, and reports the change if they were new.
                    page.update(&mut cx.clone(), |page, cx| page.add_scopes(paths, cx))
                        .ok();
                });
            }
            ScopesChange::Changed => {
                if let Some(island) = weak.upgrade() {
                    Island::rescan(&island, cx);
                }
            }
        },
    )
    .detach();
}

/// What the feature pages that are started before the Settings window are built from.
struct FeaturePages<'a> {
    window_management: &'a window_management::WindowManagement,
    display_sound: &'a Entity<islandcast_ui::settings::display_sound::Controls>,
    backup_status: Option<islandcast_ui::settings::backup::Status>,
}

/// Opens the hidden Settings window and its pages.
fn open_settings(
    launcher: &Entity<Launcher>,
    shortcut: Option<Chord>,
    pages: FeaturePages<'_>,
    cx: &mut App,
) -> SettingsWindow {
    let FeaturePages {
        window_management,
        display_sound,
        backup_status,
    } = pages;
    let values = general_values(launcher.read(cx).palette(), shortcut, None);
    let window_values = window_management.values();
    let views = Rc::new(OnceCell::new());
    let (window, _) = open_clear_window(settings_options(), cx, {
        let (views, launcher) = (views.clone(), launcher.clone());
        let display_sound = display_sound.clone();
        move |window, cx| {
            let island_settings = cx.new(|cx| {
                IslandSettings::new(
                    values.preferences.island_shows_in_captures,
                    values.preferences.island_appearance,
                    bluetooth::settings(),
                    day::values(),
                    window,
                    cx,
                )
                .with_system_monitor(values.preferences.system_monitor_enabled)
                .with_music_player(values.preferences.music_player_enabled)
            });
            let general = cx.new(|cx| General::new(values, images(), window, cx));
            let calculator_rows = downloads_extras::calculator_rows(cx);
            let script_folder_row = script_commands::folder_row(cx);
            general.update(cx, |general, _| {
                general.attach_calculator_rows(calculator_rows);
                general.attach_script_folder_row(script_folder_row);
            });
            let about = cx.new(|_| About::new(env!("CARGO_PKG_VERSION"), images()));
            let items = |kind, window: &mut gpui_kit::Window, cx: &mut App| {
                cx.new(|cx| Items::new(launcher.clone(), kind, images(), window, cx))
            };
            let applications = items(Kind::Application, window, cx);
            let emoji = cx.new(|cx| {
                islandcast_ui::settings::emoji::EmojiSettings::new(
                    launcher.clone(),
                    images(),
                    window,
                    cx,
                )
            });
            let file_search = cx.new(|cx| {
                let file_values = islandcast_ui::file_search::SettingsValues {
                    preferences: launcher.read(cx).palette().file_preferences.clone(),
                    shortcut: launcher.read(cx).palette().file_shortcut,
                    ..Default::default()
                };
                islandcast_ui::file_search::Settings::new(
                    launcher.clone(),
                    file_values,
                    images(),
                    window,
                    cx,
                )
            });
            let window_management = cx.new(|cx| {
                islandcast_ui::settings::window_management::WindowManagement::new(
                    launcher.clone(),
                    window_values,
                    images(),
                    window,
                    cx,
                )
            });
            let capture_page = cx.new(|cx| {
                islandcast_ui::settings::capture::CapturePage::new(
                    Default::default(),
                    images(),
                    window,
                    cx,
                )
            });
            let dictation_page = cx.new(|cx| {
                islandcast_ui::dictation::Settings::new(dictation::preferences(), window, cx)
            });
            let mut panes = vec![
                (Tab::Dictation, dictation_page.clone().into()),
                (Tab::General, general.clone().into()),
                (Tab::Backup, backup::page(backup_status, cx).into()),
                (Tab::Applications, applications.clone().into()),
                (
                    Tab::SystemActions,
                    items(Kind::SystemAction, window, cx).into(),
                ),
                (Tab::About, about.clone().into()),
                (
                    Tab::KeyboardMouse,
                    keyboard_mouse::start(data_folder().as_deref(), window, cx).into(),
                ),
                (
                    Tab::MacTools,
                    mac_tools::start(data_folder().as_deref(), window, cx).into(),
                ),
                (
                    Tab::DisplaySound,
                    cx.new(|cx| {
                        islandcast_ui::settings::display_sound::DisplaySound::new(
                            display_sound,
                            images(),
                            window,
                            cx,
                        )
                    })
                    .into(),
                ),
                (Tab::Emoji, emoji.clone().into()),
                (Tab::FileSearch, file_search.clone().into()),
                (Tab::WindowManagement, window_management.clone().into()),
                (Tab::Capture, capture_page.clone().into()),
                (Tab::Island, island_settings.clone().into()),
            ];
            panes.extend(text_items::panes(window, cx));
            panes.extend(ai_usage::panes(window, cx));
            panes.extend(clipboard::panes(window, cx));
            panes.extend(downloads_extras::panes(window, cx));
            panes.push((Tab::Transcription, transcription_server::pane(window, cx)));
            let view = cx.new(|cx| Settings::new(panes, images(), window, cx));
            let _ = views.set((
                view.clone(),
                general,
                applications,
                about,
                emoji,
                file_search,
                window_management,
                capture_page,
                dictation_page,
                island_settings,
            ));
            view
        }
    })
    .expect("the Settings window opens");
    let (
        view,
        general,
        applications,
        about,
        emoji,
        file_search,
        window_management,
        capture_page,
        dictation_page,
        island,
    ) = views.get().expect("the Settings views were built").clone();
    let native = window
        .update(cx, |_, window, cx| {
            // The close button puts the window away; its pages live as long as the app.
            let view = view.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.emit(Close));
                false
            });
            islandcast_mac::SettingsWindow::adopt(window)
        })
        .expect("the Settings window remains open")
        .expect("the Settings window is an AppKit window");
    SettingsWindow {
        native,
        window,
        view,
        general,
        applications,
        about,
        emoji,
        file_search,
        window_management,
        capture_page,
        dictation_page,
        island,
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

/// Hands freed memory back to the system once the pictures released this turn are gone: they
/// are dropped in deferred calls, which run in order.
fn release_memory(cx: &mut App) {
    cx.defer(|_| {
        islandcast_mac::release_memory();
    });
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
        Effect::File(hit, action) => {
            let island = island.clone();
            cx.spawn(async move |cx| file_search::perform(&island, hit, action, cx))
                .detach();
        }
        Effect::DragFile(hit) => {
            let island = island.clone();
            cx.spawn(async move |cx| file_search::drag(&island, hit, cx))
                .detach();
        }
        Effect::SearchFiles(query) => {
            let island = island.clone();
            cx.spawn(async move |cx| file_search::show(&island, query, cx))
                .detach();
        }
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
        Effect::Save => {
            let palette = view.read(cx).palette();
            save(palette, island.shortcut.get());
            text_items::save_favorites(cx, &palette.favorites);
        }
        Effect::RunSystemAction(action) => match SystemActionRequest::of(island, action) {
            SystemActionRequest::Nothing => later_hide(island, cx),
            SystemActionRequest::Ask(dialog) => view.update(cx, |view, cx| view.ask(dialog, cx)),
            SystemActionRequest::Run => run_system_action(island, action, cx),
        },
        Effect::RunCommand(id) => match Command::for_entry_id(&id) {
            Some(Command::Settings) => later_settings(island, None, cx),
            Some(Command::About) => later_settings(island, Some(Tab::About), cx),
            Some(Command::MacTools) => later_settings(island, Some(Tab::MacTools), cx),
            Some(Command::UndoFinderTweaks) => {
                let island = island.clone();
                cx.spawn(async move |cx| {
                    island.show_settings(Some(Tab::MacTools), cx);
                    cx.update(mac_tools::undo_all);
                })
                .detach();
            }
            Some(Command::Quit) => cx.quit(),
            Some(Command::SearchFiles) => {
                let island = island.clone();
                cx.spawn(async move |cx| file_search::show(&island, String::new(), cx))
                    .detach();
            }
            Some(Command::SearchEmoji) => {
                let island = island.clone();
                cx.spawn(async move |cx| emoji::show(&island, cx)).detach();
            }
            Some(Command::KillProcess) => {
                let island = island.clone();
                cx.spawn(async move |cx| processes::show(&island, cx))
                    .detach();
            }
            Some(Command::AiUsage) => ai_usage::show(island, cx),
            Some(Command::SystemMonitor) => {
                let island = island.clone();
                cx.spawn(async move |cx| system_monitor::show(&island, cx))
                    .detach();
            }
            Some(
                command @ (Command::ClipboardHistory
                | Command::PasteSequentially
                | Command::PastePlainText
                | Command::CopyPath
                | Command::RenameInFinder),
            ) => clipboard::run(command),
            Some(
                command @ (Command::NoiseControlAnc
                | Command::NoiseControlTransparency
                | Command::NoiseControlAdaptive
                | Command::NoiseControlOff),
            ) => bluetooth::run(island, command, cx),
            Some(_) => text_items::command(&id, cx),
            None if islandcast_core::music::Command::from_id(&id).is_some() => {
                music::run(island, &id, cx)
            }
            None if alarm::owns(&id) => alarm::run(&id, cx),
            None if islandcast_core::taildrop::owns_command(&id) => {
                clipboard::run_taildrop(&id, cx)
            }
            None if id == timer::QUERY_ENTRY => timer::run_query(cx),
            None => {
                window_management::launch(island, &id, cx);
                capture::run(island, &id, cx);
            }
        },
        Effect::TextItem(id, action) => {
            let launcher = view.read(cx);
            let query = launcher.palette().query().to_owned();
            let arguments = launcher.quicklink_arguments(&id, cx);
            text_items::root_item(&id, action, query, arguments, cx);
        }
        Effect::QuitIslandcast => cx.quit(),
        Effect::AcceptCalculation(calculation, action, format) => {
            downloads_extras::accept(&calculation, action, format, cx);
        }
        Effect::HideAndPopToRoot => {
            let island = island.clone();
            cx.spawn(async move |cx| {
                island.hide(cx);
                island.launcher_search_expires.set(None);
            })
            .detach();
        }
    }
}

/// What choosing a system action leads to, from its launcher row or from its shortcut.
enum SystemActionRequest {
    /// Quit All Applications with nothing to quit.
    Nothing,
    /// The action wants a yes first.
    Ask(Dialog),
    Run,
}

impl SystemActionRequest {
    fn of(island: &Island, action: SystemAction) -> Self {
        let prompt = match action.confirmation() {
            Confirmation::Computed => {
                let targets = islandcast_mac::quit_all_targets();
                if targets.is_empty() {
                    return Self::Nothing;
                }
                let prompt = system_action::quit_all_prompt(targets.len());
                island.quit_targets.set(targets);
                prompt
            }
            _ => action.prompt(islandcast_mac::finder_warns_before_emptying_trash),
        };
        match prompt {
            Some(prompt) => Self::Ask(Dialog {
                symbol: prompt.symbol,
                title: prompt.title,
                message: prompt.message,
                confirm_title: Some(prompt.confirm_title),
                answer: Answer::Run(action),
            }),
            None => Self::Run,
        }
    }
}

/// A system action's shortcut was pressed: the same thing its launcher row does, with the
/// launcher brought up only for an action that asks first.
fn request_system_action(island: &Rc<Island>, action: SystemAction, cx: &mut App) {
    match SystemActionRequest::of(island, action) {
        SystemActionRequest::Nothing => {}
        SystemActionRequest::Ask(dialog) => {
            let island = island.clone();
            cx.spawn(async move |cx| {
                if !island.launcher_is_open(cx) {
                    island.show(cx);
                }
                island.view.update(cx, |view, cx| view.ask(dialog, cx));
            })
            .detach();
        }
        SystemActionRequest::Run => run_system_action(island, action, cx),
    }
}

/// Puts the launcher away, runs the action off the main thread, and reports the result.
fn run_system_action(island: &Rc<Island>, action: SystemAction, cx: &mut App) {
    if display_sound::dispatch(island, action, cx) {
        return;
    }
    let island = island.clone();
    cx.spawn(async move |cx| {
        let previous_app_pid = if action == SystemAction::HideOtherApps {
            if island.launcher_is_open(cx) {
                island.previous_app_pid.get()
            } else {
                islandcast_mac::frontmost_application_pid()
            }
        } else {
            None
        };
        let quit_targets = if action == SystemAction::QuitAllApps {
            island.quit_targets.take()
        } else {
            Vec::new()
        };
        island.hide(cx);
        let outcome = cx
            .background_spawn(async move {
                islandcast_mac::run_system_action(action, previous_app_pid, &quit_targets)
            })
            .await;
        let failure = match outcome {
            Err(failure) => failure,
            Ok(feedback) => {
                if let Some(feedback) = feedback {
                    island.display_sound.show_message(feedback, cx);
                }
                return;
            }
        };
        let dialog = Dialog {
            symbol: action.sf_symbol(),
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

/// The Settings window: titled, resizable and at the normal level, as in Tinycast
/// (`AppWindowController.makeWindow`). It opens at its minimum size.
fn settings_options() -> WindowOptions {
    let size = size(px(WINDOW_WIDTH as f32), px(WINDOW_HEIGHT as f32));
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Settings".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(
                px(islandcast_ui::settings::TRAFFIC_LIGHTS.0),
                px(islandcast_ui::settings::TRAFFIC_LIGHTS.1),
            )),
        }),
        kind: WindowKind::Normal,
        focus: false,
        show: false,
        // The toolbar the view draws moves the window, so its buttons take clicks at once.
        app_owns_titlebar_drag: true,
        window_min_size: Some(size),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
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

/// The Settings window and the views in it.
struct SettingsWindow {
    native: islandcast_mac::SettingsWindow,
    window: AnyWindowHandle,
    view: Entity<Settings>,
    general: Entity<General>,
    applications: Entity<Items>,
    about: Entity<About>,
    emoji: Entity<islandcast_ui::settings::emoji::EmojiSettings>,
    file_search: Entity<islandcast_ui::file_search::Settings>,
    window_management: Entity<islandcast_ui::settings::window_management::WindowManagement>,
    capture_page: Entity<islandcast_ui::settings::capture::CapturePage>,
    dictation_page: Entity<islandcast_ui::dictation::Settings>,
    island: Entity<IslandSettings>,
}

/// The two panels and the Settings window, the views in them and what the app itself remembers.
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
    /// macOS refused the chord just recorded, so the previous one was kept.
    shortcut_refused: Cell<bool>,
    /// Hears the keys while the recorder is recording.
    capture: RefCell<Option<KeyCapture>>,
    display_sound: display_sound::Feature,
    emoji: emoji::Emoji,
    system_monitor: system_monitor::SystemMonitor,
    file_search: file_search::Feature,
    app_hotkeys: app_hotkeys::AppHotkeys,
    window_management: window_management::WindowManagement,
    capture_feature: OnceCell<Rc<capture::Runtime>>,
    pill_view: Entity<Pill>,
    download_pill_width: Cell<Option<f64>>,
    alarm_pill_width: Cell<Option<f64>>,
    archive_pill_width: Cell<Option<f64>>,
    script_pill_width: Cell<Option<f64>>,
    system_pill_width: Cell<Option<f64>>,
    system_notices: RefCell<islandcast_core::system_notices::Monitor>,
    bluetooth_pill_width: Cell<Option<f64>>,
    /// The resting pill's width while it shows a countdown.
    timer_pill_width: Cell<Option<f64>>,
    dictation_pill_width: Cell<Option<f64>>,
    launcher_search_expires: Cell<Option<Instant>>,
    application_scan: RefCell<Option<Task<()>>>,
    previous_app_pid: Cell<Option<i32>>,
    /// The applications Quit All Applications counted in its confirmation.
    quit_targets: Cell<Vec<i32>>,
    login_note: RefCell<Option<SharedString>>,
    hyper_key: hyper_key::HyperKey,
    music: music::Music,
}

thread_local! {
    /// The saved pill appearance, which every caller of `Island::resting_frame` places by.
    static APPEARANCE: Cell<Appearance> = Cell::new(Appearance::default());
}

/// The pill's outline inside a panel `width` points wide, where a surface starts to grow.
fn pill_outline(width: f64) -> Rect {
    let size = APPEARANCE.get().size;
    Rect {
        x: (width - size.width()) / 2.0,
        y: 0.0,
        width: size.width(),
        height: size.height(),
    }
}

impl Island {
    fn resting_frame() -> Option<Rect> {
        pill_frame_with(&displays(), APPEARANCE.get())
    }

    /// Draws the pill, and the surface that grows out of it, as `appearance` says. The caller
    /// places the panels again.
    fn show_appearance(&self, appearance: Appearance, cx: &mut App) {
        APPEARANCE.set(appearance);
        self.pill_view
            .update(cx, |pill, cx| pill.set_appearance(appearance, cx));
        self.morph.update(cx, |morph, _| morph.set_pill(appearance));
    }

    /// Saves the Island page's appearance and moves the pill to match.
    fn set_appearance(&self, appearance: Appearance, cx: &mut AsyncApp) {
        self.edit_palette(cx, |palette| {
            palette.preferences.island_appearance = appearance;
        });
        cx.update(|cx| self.show_appearance(appearance, cx));
        let settings = &self.settings;
        let _ = settings.window.update(cx, |_, window, cx| {
            settings
                .island
                .update(cx, |page, cx| page.set_appearance(appearance, window, cx));
        });
        self.place_now(cx);
    }

    /// The launcher's frame at its current height: the compact bar's or the full list's.
    fn launcher_frame(&self, pill: Rect, cx: &impl AppContext) -> Rect {
        let height = cx.read_entity(&self.view, |view, _| view.panel_height());
        pill.grown_from_top(PANEL_WIDTH, f64::from(height))
    }

    fn place(island: &Rc<Self>, cx: &mut AsyncApp) {
        island.place_now(cx);
    }

    /// Puts the launcher, if it is showing, where the displays now say it belongs.
    fn place_now(&self, cx: &AsyncApp) {
        let frame = Self::resting_frame();
        if self.launcher.is_visible() {
            self.launcher
                .place(frame.map(|pill| self.launcher_frame(pill, cx)));
        }
        display_sound::place_feedback(self, cx);
        clipboard::place_notice(cx);
    }

    fn launcher_is_open(&self, cx: &mut AsyncApp) -> bool {
        self.window
            .update(cx, |_, _, cx| self.morph.read(cx).is_opening_or_open())
            .unwrap_or(false)
    }

    fn toggle(island: &Rc<Self>, cx: &mut AsyncApp) {
        if island.launcher_is_open(cx) {
            island.hide(cx);
        } else {
            island.show(cx);
        }
    }

    /// Swaps the pill for the launcher's panel, drawn as the pill, and lets it grow.
    fn show(self: &Rc<Self>, cx: &mut AsyncApp) {
        if cx.update(|cx| archives::has_pending_password_question(cx)) {
            return;
        }
        let Some(frame) = Self::resting_frame() else {
            return;
        };
        cx.update(|cx| self.probe_system(cx));
        if !self.launcher_is_open(cx) && !self.settings.native.is_key() {
            self.previous_app_pid
                .set(islandcast_mac::frontmost_application_pid());
        }
        if !self.launcher.is_visible() && !self.settings.native.is_key() {
            self.emoji.capture_target();
            self.file_search.capture_target();
        }
        window_management::remember_focus(self);
        if !self.launcher.is_visible() {
            cx.update(text_items::launcher_opening);
            cx.update(clipboard::launcher_opened);
            cx.update(script_commands::launcher_opening);
            cx.update(bluetooth::refresh);
        }
        let running = islandcast_mac::running_applications();
        let preserve_search = self
            .launcher_search_expires
            .take()
            .is_some_and(|expires| cx.background_executor().now() < expires);
        let paste_target = self.file_search.paste_target();
        let presented = self.window.update(cx, |_, window, cx| {
            downloads_extras::update_calculator(cx);
            self.view.update(cx, |view, cx| {
                view.set_running(running, cx);
                view.palette_mut().set_file_paste_target(paste_target);
                if preserve_search {
                    view.present_preserving_search(window, cx);
                } else {
                    view.present(window, cx);
                }
            });
            let height = self.view.read(cx).panel_height();
            self.morph.update(cx, |morph, cx| {
                morph.set_panel_height(height, cx);
                morph.open(cx);
            });
            height
        });
        let Ok(height) = presented else { return };
        let reopened = self.launcher.is_visible();
        if reopened {
            // Opened again while it was still closing: it keeps its place and takes the new
            // height, and the notices under it follow.
            self.launcher.resize_from_top(f64::from(height));
        } else {
            self.launcher.set_outline(
                pill_outline(PANEL_WIDTH),
                APPEARANCE.get().size.height() / 2.0,
            );
            self.launcher
                .place(Some(frame.grown_from_top(PANEL_WIDTH, f64::from(height))));
            self.pill.place(None);
        }
        display_sound::place_feedback(self, cx);
        clipboard::place_notice(cx);
        self.launcher.make_key();
        if reopened {
            return;
        }
        cx.update(|cx| file_search::root_query(self, cx));
        let island = Rc::downgrade(self);
        let executor = cx.foreground_executor().clone();
        let app = cx.clone();
        self.launcher.watch_outside_click(move || {
            let (island, mut app) = (island.clone(), app.clone());
            executor
                .spawn(async move {
                    if let Some(island) = island.upgrade()
                        && !island.file_search.is_sharing()
                    {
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
        // Reads stop as the shrink starts, not when it ends.
        system_monitor::stop(self, cx);
        if matches!(closed, Ok(true)) {
            self.file_search.close();
            self.view.update(cx, |view, cx| view.clear_file_images(cx));
            self.remember_launcher_search(cx);
        }
    }

    /// The timeout in force when the launcher closes determines whether the next summon
    /// keeps its search. Checking the deadline on open keeps a hidden launcher timer-free.
    fn remember_launcher_search(&self, cx: &mut AsyncApp) {
        let delay = self.view.update(cx, |view, _| {
            view.palette().preferences.pop_to_root_timeout.duration()
        });
        let expires = (!delay.is_zero()).then(|| cx.background_executor().now() + delay);
        self.launcher_search_expires.set(expires);
    }

    fn finish_hide(island: &Rc<Self>, cx: &mut AsyncApp) {
        if island.launcher_is_open(cx) {
            return;
        }
        island.launcher.place(None);
        system_monitor::put_away(island, cx);
        display_sound::place_feedback(island, cx);
        clipboard::place_notice(cx);
        cx.update(text_items::launcher_closed);
        // Its page and pictures are built again on the next summon.
        island.view.update(cx, |view, cx| view.let_go(cx));
        clipboard::shrink_memory();
        cx.update(release_memory);
        // The next summon lists what is installed now.
        cx.update(|cx| Self::rescan(island, cx));
    }

    /// Reads the applications from the search scopes now in force.
    fn rescan(island: &Rc<Self>, cx: &mut App) {
        let weak = Rc::downgrade(island);
        let scopes = island.view.read(cx).palette().search_scopes.clone();
        let pending = cx.spawn(async move |cx| {
            // Only the applications are taken from the scan, so every feature's rows stay.
            let index = cx.background_spawn(async move { scan(&scopes) }).await;
            let Some(island) = weak.upgrade() else { return };
            island.view.update(cx, |view, cx| {
                view.palette_mut().index.replace_applications(index);
                cx.notify();
            });
            cx.update(|cx| app_hotkeys::remove_uninstalled(&island, cx));
        });
        // A newer scan supersedes the previous result, including after a scope change.
        island.application_scan.replace(Some(pending));
    }
}

/// Settings: its window, and what its General page changes.
impl Island {
    /// Brings the Settings window to the front. A window already open only moves to `tab`.
    /// Settings is a window of its own: the launcher goes back into the pill, and neither
    /// surface keeps the other from opening.
    fn show_settings(self: &Rc<Self>, tab: Option<Tab>, cx: &mut AsyncApp) {
        let settings = &self.settings;
        if self.launcher.is_visible() {
            self.hide(cx);
        } else if !settings.native.is_key() {
            self.emoji.capture_target();
            self.file_search.capture_target();
            cx.update(text_items::launcher_opening);
        }
        let values = self.general_values(cx);
        self.hyper_key
            .refresh(settings.window, &settings.general, cx);
        let is_open = settings.native.is_open();
        let presented = settings.window.update(cx, |_, window, cx| {
            settings
                .view
                .update(cx, |view, cx| view.present(tab, is_open, window, cx));
            settings
                .general
                .update(cx, |general, cx| general.set_values(values, window, cx));
        });
        if presented.is_err() {
            return;
        }
        settings.native.raise();
        self.display_sound.recheck_tap();
        display_sound::place_feedback(self, cx);
        clipboard::place_notice(cx);
        // Activating the application is asynchronous, so the window is raised again on the
        // next turn, unless it was closed in between.
        let island = self.clone();
        cx.spawn(async move |_| {
            if island.settings.native.is_open() {
                island.settings.native.raise();
            }
        })
        .detach();
    }

    /// Puts the Settings window away and ends whatever its pages were recording.
    fn hide_settings(self: &Rc<Self>, cx: &mut AsyncApp) {
        self.end_recordings(cx);
        let settings = &self.settings;
        let _ = settings.window.update(cx, |_, window, cx| {
            window_management::leave_settings(settings, window, cx);
        });
        settings.view.update(cx, |view, cx| view.put_away(cx));
        settings.native.close();
        display_sound::place_feedback(self, cx);
        clipboard::place_notice(cx);
        cx.update(release_memory);
    }

    /// Ends every Settings shortcut recorder, which resumes the shortcuts it paused.
    fn end_recordings(self: &Rc<Self>, cx: &mut AsyncApp) {
        display_sound::stop_recording(self, cx);
        app_hotkeys::stop_recording(self, cx);
        let settings = &self.settings;
        settings
            .general
            .update(cx, |general, cx| general.stop_recording(cx));
        settings
            .window_management
            .update(cx, |page, cx| page.stop_recording(cx));
        settings
            .capture_page
            .update(cx, |page, cx| page.stop_recording(cx));
        settings
            .emoji
            .update(cx, |page, cx| page.stop_recording(cx));
        settings
            .file_search
            .update(cx, |page, cx| page.stop_recording(cx));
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
        let refused: Option<SharedString> = self.shortcut_refused.take().then(|| {
            "macOS did not take that shortcut. Your previous shortcut is still selected.".into()
        });
        self.hyper_key.register_shortcut(self.shortcut.get(), false);
        self.shortcut_note.replace(
            note.or(refused)
                .or_else(|| window_management::take_launcher_conflict(self))
                .or_else(|| app_hotkeys::take_launcher_conflict(self)),
        );
    }

    fn retarget_launcher_shortcut(&self, cx: &mut AsyncApp) {
        let Some(chord) = self.hyper_key.retarget(self.shortcut.get()) else {
            return;
        };
        if Some(chord) == self.shortcut.get() {
            return;
        }
        if let Some(owner) = window_management::shortcut_owner(self, chord)
            .or_else(|| cx.update(|cx| app_hotkeys::shortcut_owner(self, chord, cx)))
        {
            self.shortcut_note
                .replace(Some(format!("This shortcut belongs to {owner}.").into()));
            return;
        }
        if let Err(error) = set_launcher_shortcut(Some(chord)) {
            eprintln!("Islandcast could not retarget the launcher shortcut: {error}");
            self.register_shortcut();
            if self.shortcut_note.borrow().is_none() {
                self.shortcut_note.replace(Some(
                    "macOS did not take the new shortcut. Your previous shortcut is still selected."
                        .into(),
                ));
            }
            return;
        }
        self.shortcut.set(Some(chord));
        self.hyper_key.register_shortcut(Some(chord), false);
        self.shortcut_note.replace(None);
        self.edit_palette(cx, |_| {});
    }

    /// Carries out a change asked for on the General page, stores it and shows the result.
    fn apply(self: &Rc<Self>, change: Change, cx: &mut AsyncApp) {
        match change {
            Change::Recording(true) => {
                // The chord in force must reach the recorder instead of summoning the launcher.
                let _ = set_launcher_shortcut(None);
                window_management::pause_for_launcher_recording(self);
                app_hotkeys::pause(self);
                self.hyper_key.register_shortcut(None, true);
                let general = self.settings.general.clone();
                let executor = cx.foreground_executor().clone();
                let app = cx.clone();
                let capture = self.hyper_key.capture(move |chord| {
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
                if let Some(capture) = capture {
                    self.capture.replace(Some(capture));
                } else {
                    eprintln!("Islandcast could not start the launcher shortcut recorder");
                    self.settings
                        .general
                        .update(cx, |general, cx| general.stop_recording(cx));
                }
            }
            Change::Recording(false) => {
                self.capture.take();
                self.register_shortcut();
                window_management::launcher_shortcut_changed(self, cx);
                app_hotkeys::resume(self, cx);
            }
            Change::Shortcut(chord)
                if window_management::allows_launcher_shortcut(self, chord)
                    && cx.update(|cx| app_hotkeys::allows_launcher_shortcut(self, chord, cx)) =>
            {
                // Kept only once macOS takes it, so a refused chord never replaces one that
                // works (Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift:255-267).
                let recording = self.capture.borrow().is_some();
                let taken = set_launcher_shortcut(chord);
                if recording {
                    // The recorder keeps the keys until it stops, and registers the chord then.
                    let _ = set_launcher_shortcut(None);
                }
                if let Err(error) = taken {
                    eprintln!(
                        "Islandcast could not register the recorded launcher shortcut: {error}"
                    );
                    self.shortcut_refused.set(true);
                } else {
                    self.shortcut.set(chord);
                    self.edit_palette(cx, |_| {});
                }
                if !recording {
                    self.register_shortcut();
                }
            }
            Change::Shortcut(_) => {}
            Change::Sensitivity(index) => {
                if let Some(&sensitivity) = SearchSensitivity::ALL.get(index) {
                    self.edit_palette(cx, |palette| palette.sensitivity = sensitivity);
                }
            }
            Change::ResetRanking => self.edit_palette(cx, |palette| palette.ranking.reset_all()),
            Change::ShowSuggestions(shows) => {
                self.edit_palette(cx, |palette| palette.shows_suggestions = shows);
            }
            Change::LaunchAtLogin(enabled) => {
                let note = app_settings::set_launch_at_login(enabled)
                    .err()
                    .map(SharedString::from);
                self.login_note.replace(note);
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
            Change::ShowAnimations(shows) => {
                self.edit_palette(cx, |palette| palette.preferences.animations_enabled = shows);
                cx.update(|cx| self.set_animations(shows, cx));
            }
            Change::CalcNumberStyle(style) => {
                self.edit_palette(cx, |palette| palette.preferences.calc_number_style = style);
                // The calculator's own screens show numbers in the format now in force.
                cx.update(downloads_extras::update_calculator);
            }
            Change::HyperKey(change) => {
                let retarget = self.hyper_key.apply(change);
                if retarget {
                    self.retarget_launcher_shortcut(cx);
                }
                app_hotkeys::hyper_key_changed(self, retarget, cx);
                if retarget {
                    display_sound::hyper_key_changed(self, cx);
                }
                self.hyper_key
                    .refresh(self.settings.window, &self.settings.general, cx);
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
    }

    fn set_shows_in_captures(&self, shows: bool) {
        self.pill.set_shows_in_captures(shows);
        self.launcher.set_shows_in_captures(shows);
        self.settings.native.set_shows_in_captures(shows);
    }

    /// "Show in screenshots and videos" is one setting, stored in settings.json, whether the
    /// Island page or the Capture page changes it.
    fn set_captures_shown(self: &Rc<Self>, shows: bool, cx: &mut AsyncApp) {
        self.edit_palette(cx, |palette| {
            palette.preferences.island_shows_in_captures = shows
        });
        self.set_shows_in_captures(shows);
        self.settings
            .island
            .update(cx, |page, cx| page.set_shows(shows, cx));
        if let Some(capture) = self.capture_feature.get() {
            capture.set_sharing(self, shows, cx);
        }
    }

    fn watch_number_format(self: &Rc<Self>, cx: &App) {
        let island = Rc::downgrade(self);
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        app_settings::on_number_format_changed(move || {
            let island = island.clone();
            let mut app = app.clone();
            executor
                .spawn(async move {
                    let Some(island) = island.upgrade() else {
                        return;
                    };
                    island.view.update(&mut app, |view, cx| {
                        let palette = view.palette_mut();
                        let rates = palette.rates().cloned();
                        palette.set_calculator(
                            islandcast_mac::downloads_extras::calculator::environment(None),
                            rates,
                        );
                        cx.notify();
                    });
                    island.refresh_general(&mut app);
                })
                .detach();
        });
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::write_settings_file;

    #[test]
    fn gpui_bundle_supports_macos_14() {
        let plist = include_str!("../Info.plist");
        let minimum = plist
            .split_once("<key>LSMinimumSystemVersion</key>")
            .map(|(_, rest)| rest.trim_start());
        assert!(minimum.is_some_and(|value| value.starts_with("<string>14.0</string>")));
    }

    #[test]
    fn timer_query_keeps_its_launcher_id() {
        assert_eq!(super::timer::QUERY_ENTRY, "timer:query");
    }

    #[test]
    fn saving_settings_replaces_the_file_without_rewriting_open_snapshots() {
        let folder = tempfile::tempdir().unwrap();
        let name = "settings.json";
        let path = folder.path().join(name);
        std::fs::write(&path, r#"{"favoriteApps":["previous.test"]}"#).unwrap();
        let mut previous = std::fs::File::open(&path).unwrap();

        write_settings_file(folder.path(), name, "{}").unwrap();

        let mut snapshot = String::new();
        previous.read_to_string(&mut snapshot).unwrap();
        assert_eq!(snapshot, r#"{"favoriteApps":["previous.test"]}"#);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{}");
        assert!(!folder.path().join("settings.json.corrupt").exists());
    }
    #[test]
    fn saving_only_replaces_the_settings_file_that_changed() {
        use std::os::unix::fs::MetadataExt;

        let folder = tempfile::tempdir().unwrap();
        let settings = "settings.json";
        let ranking = "launcher-ranking.json";
        let unchanged = r#"{"favoriteApps":["example.test"]}"#;
        let path = folder.path().join(settings);
        std::fs::write(&path, unchanged).unwrap();
        let original = std::fs::File::open(&path).unwrap();
        std::fs::write(folder.path().join(ranking), "{}").unwrap();

        write_settings_file(folder.path(), settings, unchanged).unwrap();
        write_settings_file(
            folder.path(),
            ranking,
            r#"{"example.test":{"anchor":2,"openedAt":1,"searchTerms":[]}}"#,
        )
        .unwrap();

        assert_eq!(
            std::fs::metadata(path).unwrap().ino(),
            original.metadata().unwrap().ino()
        );
        assert_ne!(
            std::fs::read_to_string(folder.path().join(ranking)).unwrap(),
            "{}"
        );
    }

    #[test]
    fn saving_a_plain_text_setting_keeps_no_damaged_copy() {
        let folder = tempfile::tempdir().unwrap();
        let name = "script-commands-folder";
        for chosen in ["Scripts/One", "Scripts/Two", "Scripts/Three"] {
            write_settings_file(folder.path(), name, chosen).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(folder.path().join(name)).unwrap(),
            "Scripts/Three"
        );
        let names: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [name]);
    }

    #[test]
    fn saving_repaired_settings_keeps_the_damaged_bytes() {
        let folder = tempfile::tempdir().unwrap();
        let damage = [
            (
                "settings.json",
                br#"{"favoriteApps":false,"launcherShowsSuggestions":false}"#.as_slice(),
            ),
            ("hyper-key.json", b"\xff"),
            ("archive-settings.json", br#"{"enabled":"broken"}"#),
            ("launcher-ranking.json", br#"{"example.test":false}"#),
        ];
        for (name, bytes) in damage {
            std::fs::write(folder.path().join(name), bytes).unwrap();
            write_settings_file(folder.path(), name, "{}").unwrap();
        }
        let missing: Vec<_> = damage
            .into_iter()
            .filter(|(name, bytes)| {
                std::fs::read(folder.path().join(format!("{name}.corrupt")))
                    .as_deref()
                    .ok()
                    != Some(*bytes)
            })
            .map(|(name, _)| name)
            .collect();
        assert!(missing.is_empty(), "missing original bytes for {missing:?}");

        let name = "settings.json";
        let second_damage = b"{";
        std::fs::write(folder.path().join(name), second_damage).unwrap();
        write_settings_file(folder.path(), name, "{}").unwrap();
        assert_eq!(
            std::fs::read(folder.path().join("settings.json.corrupt")).unwrap(),
            damage[0].1
        );
        assert!(std::fs::read_dir(folder.path()).unwrap().any(|entry| {
            let entry = entry.unwrap();
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("settings.json.corrupt-")
                && std::fs::read(entry.path()).unwrap() == second_damage
        }));
    }
}
