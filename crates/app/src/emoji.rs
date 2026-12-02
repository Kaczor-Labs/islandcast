// Ported from Tinycast, Tinycast/App/AppCore.swift and Tinycast/Features/Emoji/UI/EmojiCoordinator.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
//! Start the offline picker and deliver its actions to macOS.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui_kit::{App, AppContext, AsyncApp, Entity, SharedString};
use islandcast_core::chord::Chord;
use islandcast_core::emoji::{Catalog, Store};
use islandcast_core::launcher::command::Command;
use islandcast_core::settings::tab::Tab;
use islandcast_mac::emoji::{self as platform, PasteTarget};
use islandcast_mac::{KeyCapture, on_command_shortcut, set_command_shortcut};
use islandcast_ui::emoji::{LibraryChange, Origin, Request};
use islandcast_ui::launcher::{Answer, Dialog, Launcher};

use crate::{Island, data_folder};

const COMMAND: Command = Command::SearchEmoji;

#[derive(Default)]
pub(super) struct Emoji {
    store: RefCell<Option<Store>>,
    target: RefCell<Option<PasteTarget>>,
    shortcut: Cell<Option<Chord>>,
    shortcut_ready: Cell<bool>,
    recording: RefCell<Option<KeyCapture>>,
}

impl Emoji {
    pub fn capture_target(&self) {
        self.target.replace(platform::capture_target());
    }
}

pub(super) fn start(island: &Rc<Island>, cx: &mut App) {
    let stored = data_folder().and_then(|folder| {
        if let Err(error) = std::fs::create_dir_all(&folder) {
            eprintln!("Could not create Emoji & Symbols storage: {error}");
            return None;
        }
        match Store::open(&folder) {
            Ok(store) => Some(store),
            Err(error) => {
                eprintln!("{error}");
                None
            }
        }
    });
    let store = stored.or_else(|| Store::in_memory().ok());
    let storage_warning = match &store {
        Some(store) if store.is_persistent() => None,
        Some(_) => Some("Emoji changes are kept until you quit Islandcast."),
        None => Some("Emoji storage is unavailable. Changes can’t be saved."),
    };
    island.view.update(cx, |view, cx| {
        view.set_emoji_storage_warning(storage_warning, cx)
    });
    if let Some(mut store) = store {
        let preferences = read_store(store.preferences()).unwrap_or_default();
        let library = read_store(store.library()).unwrap_or_default();
        island
            .emoji
            .shortcut
            .set(read_store(store.shortcut()).flatten());
        island
            .view
            .update(cx, |view, cx| view.init_emoji(preferences, library, cx));
        island.emoji.store.replace(Some(store));
    }

    let view = island.view.clone();
    let languages = platform::preferred_keyword_languages();
    cx.spawn(async move |cx| {
        let catalog = cx
            .background_spawn(async move { Catalog::load(&languages) })
            .await;
        view.update(cx, |view, cx| view.set_emoji_catalog(catalog, cx));
    })
    .detach();

    cx.subscribe(&island.view, {
        let island = Rc::downgrade(island);
        move |view, request: &Request, cx| {
            let Some(island) = island.upgrade() else {
                return;
            };
            let request = *request;
            cx.spawn(async move |cx| run(&island, &view, request, cx))
                .detach();
        }
    })
    .detach();

    cx.observe(&island.settings.view, {
        let island = Rc::downgrade(island);
        move |settings, cx| {
            if settings.read(cx).tab() != Tab::Emoji
                && let Some(island) = island.upgrade()
            {
                island.emoji.recording.replace(None);
                island
                    .settings
                    .emoji
                    .update(cx, |page, cx| page.stop_recording(cx));
            }
        }
    })
    .detach();

    let executor = cx.foreground_executor().clone();
    let app = cx.to_async();
    let registration = on_command_shortcut(COMMAND, {
        let island = Rc::downgrade(island);
        move || {
            let Some(island) = island.upgrade() else {
                return;
            };
            let mut app = app.clone();
            executor
                .spawn(async move { show(&island, &mut app) })
                .detach();
        }
    });
    island.emoji.shortcut_ready.set(registration.is_ok());
    let note = registration
        .and_then(|()| set_command_shortcut(COMMAND, island.emoji.shortcut.get()))
        .err()
        .map(|error| error.to_string().into());
    island.view.update(cx, |view, cx| {
        view.set_emoji_shortcut(island.emoji.shortcut.get(), note, cx)
    });
}

pub(super) fn show(island: &Rc<Island>, cx: &mut AsyncApp) {
    let open = island
        .window
        .update(cx, |_, _, cx| island.morph.read(cx).is_opening_or_open())
        .unwrap_or(false);
    let picker_open = island
        .window
        .update(cx, |_, _, cx| island.view.read(cx).emoji_is_open())
        .unwrap_or(false);
    if open && picker_open {
        island.hide(cx);
        return;
    }
    let origin = if open {
        Origin::Launcher
    } else {
        island.show(cx);
        Origin::Shortcut
    };
    if !island.launcher.is_visible() {
        return;
    }
    let target = island.emoji.target.borrow();
    let name = target.as_ref().and_then(PasteTarget::name);
    let icon = target
        .as_ref()
        .and_then(PasteTarget::bundle_path)
        .map(str::to_owned);
    let _ = island.window.update(cx, |_, window, cx| {
        island.view.update(cx, |view, cx| {
            view.open_emoji(origin, name, icon, window, cx)
        });
    });
}

fn run(island: &Rc<Island>, view: &Entity<Launcher>, request: Request, cx: &mut AsyncApp) {
    if let Request::RecordShortcut(recording) = request {
        record_shortcut(island, recording, cx);
        return;
    }
    let mut storage = island.emoji.store.borrow_mut();
    let Some(store) = storage.as_mut() else {
        return;
    };
    match request {
        Request::Deliver(entry, action) => {
            let tone = view.update(cx, |view, _| view.emoji_preferences().tone);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let timestamp = i64::try_from(timestamp).unwrap_or(i64::MAX);
            let delivery = store.run(Some(&entry), tone, action, timestamp, |action, text| {
                if action.closes_picker() {
                    island.hide(cx);
                }
                platform::deliver(action, text, island.emoji.target.borrow().as_ref())
            });
            if let Err(error) = delivery {
                eprintln!("{error}");
            }
            refresh(view, store, LibraryChange::Use, cx);
        }
        Request::TogglePin(entry) => match store.toggle_pin(&entry) {
            Ok(_) => refresh(view, store, LibraryChange::TogglePin, cx),
            Err(error) => show_store_error(view, error, "Couldn't save Emoji & Symbols pins", cx),
        },
        Request::MovePin(entry, direction) => {
            let change = view.update(cx, |view, _| {
                view.emoji_catalog()
                    .map(|catalog| store.move_pin(catalog, &entry, direction))
            });
            match change {
                Some(Ok(true)) => refresh(view, store, LibraryChange::MovePin, cx),
                Some(Err(error)) => {
                    show_store_error(view, error, "Couldn't save Emoji & Symbols pins", cx)
                }
                _ => {}
            }
        }
        Request::Preferences(preferences) => match store.set_preferences(preferences) {
            Ok(()) => view.update(cx, |view, cx| view.set_emoji_preferences(preferences, cx)),
            Err(error) => {
                show_store_error(view, error, "Couldn't save Emoji & Symbols settings", cx)
            }
        },
        Request::Shortcut(chord) => apply_shortcut(island, view, store, chord, cx),
        Request::RecordShortcut(_) => {}
    }
}

fn read_store<T>(result: Result<T, islandcast_core::emoji::StoreError>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("{error}");
            None
        }
    }
}

fn refresh(view: &Entity<Launcher>, store: &mut Store, change: LibraryChange, cx: &mut AsyncApp) {
    if let Some(library) = read_store(store.library()) {
        view.update(cx, |view, cx| {
            view.update_emoji_library(library, change, cx)
        });
    }
}

fn show_store_error(
    view: &Entity<Launcher>,
    error: islandcast_core::emoji::StoreError,
    title: &str,
    cx: &mut AsyncApp,
) {
    eprintln!("{error}");
    view.update(cx, |view, cx| {
        view.ask(
            Dialog {
                symbol: "exclamationmark.triangle",
                title: title.into(),
                message: error.to_string(),
                confirm_title: None,
                answer: Answer::Nothing,
            },
            cx,
        );
    });
}

fn record_shortcut(island: &Island, recording: bool, cx: &mut AsyncApp) {
    island.emoji.recording.replace(None);
    if !recording {
        if let Err(error) = set_command_shortcut(COMMAND, island.emoji.shortcut.get()) {
            island.view.update(cx, |view, cx| {
                view.set_emoji_shortcut(
                    island.emoji.shortcut.get(),
                    Some(error.to_string().into()),
                    cx,
                )
            });
        }
        return;
    }
    if !island
        .settings
        .emoji
        .update(cx, |page, _| page.is_recording())
    {
        return;
    }
    let _ = set_command_shortcut(COMMAND, None);
    let page = island.settings.emoji.clone();
    let executor = cx.foreground_executor().clone();
    let app = cx.clone();
    let recorder = KeyCapture::start(move |chord| {
        let (page, mut app) = (page.clone(), app.clone());
        // The local AppKit monitor runs during dispatch, before GPUI can update the page.
        executor
            .spawn(async move {
                page.update(&mut app, |page, cx| page.key_pressed(chord, cx));
            })
            .detach();
        true
    });
    if recorder.is_none() {
        page_on_capture_failure(island, cx);
    }
    island.emoji.recording.replace(recorder);
}

fn page_on_capture_failure(island: &Island, cx: &mut AsyncApp) {
    island
        .settings
        .emoji
        .update(cx, |page, cx| page.stop_recording(cx));
    island.view.update(cx, |view, cx| {
        view.set_emoji_shortcut(
            island.emoji.shortcut.get(),
            Some("Couldn't start recording a shortcut".into()),
            cx,
        )
    });
}

fn apply_shortcut(
    island: &Island,
    view: &Entity<Launcher>,
    store: &mut Store,
    chord: Option<Chord>,
    cx: &mut AsyncApp,
) {
    let previous = island.emoji.shortcut.get();
    let result: Result<(), SharedString> = if !island.emoji.shortcut_ready.get() && chord.is_some()
    {
        Err("Couldn't listen for the shortcut".into())
    } else {
        set_command_shortcut(COMMAND, chord).map_err(|error| error.to_string().into())
    }
    .and_then(|()| {
        store
            .set_shortcut(chord)
            .map_err(|error| error.to_string().into())
    });
    let note = match result {
        Ok(()) => {
            island.emoji.shortcut.set(chord);
            None
        }
        Err(note) => {
            if let Err(error) = set_command_shortcut(COMMAND, previous) {
                eprintln!("Could not restore the Emoji & Symbols shortcut: {error}");
            }
            Some(note)
        }
    };
    view.update(cx, |view, cx| {
        view.set_emoji_shortcut(island.emoji.shortcut.get(), note, cx)
    });
}
