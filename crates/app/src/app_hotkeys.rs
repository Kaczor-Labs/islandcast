// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// the application bindings of Tinycast/Features/HotKeys/Service/HotKeyManager.swift
// (registering, pausing while a recorder waits, `conflictOwner`, `retargetHyperBindings` and
// `removeAppBindings`), the commit of Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift
// and `hotKeyDisplayName` and the scan's clean-up in Tinycast/App/AppCore.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: the source keeps every feature's hot keys in one manager, so one pause
// and one conflict search cover them all. Here each feature registers its own, so a recorder
// pauses, and names as the holder of a chord, only the launcher's shortcut, the window
// commands and the other applications. A chord another feature's command holds is refused
// without its name, because macOS will not register it twice.

//! The hot key of each application: registered with macOS, recorded in Settings.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{App, AsyncApp, SharedString};
use islandcast_core::chord::Chord;
use islandcast_core::launcher::index::Kind;
use islandcast_core::launcher::palette::{Effect, Palette};
use islandcast_mac::hyper_key::KeyCapture;
use islandcast_mac::{ActionShortcut, set_launcher_shortcut};
use islandcast_ui::launcher::settings::HotkeyChange;

use crate::{Island, window_management};

/// What the launcher's shortcut is called where a recorder names it as the holder of a chord.
const LAUNCHER_NAME: &str = "App Launcher";
/// The holder of a chord macOS refuses: another feature's command, which only macOS knows of.
const UNNAMED_HOLDER: &str = "another shortcut";

#[derive(Default)]
pub(super) struct AppHotkeys {
    /// The chords macOS listens for, by bundle identifier. Dropping one unregisters it.
    registered: RefCell<HashMap<String, (Chord, ActionShortcut)>>,
    /// Hears the keys while a recorder waits.
    capture: RefCell<Option<KeyCapture>>,
    /// Why the General page's recorder did not take a chord, until that page shows it.
    launcher_conflict: RefCell<Option<SharedString>>,
}

pub(super) fn start(island: &Rc<Island>, cx: &mut App) {
    let preferences = island.hyper_key.preferences();
    island
        .view
        .update(cx, |view, cx| view.set_hyper_key(preferences, cx));
    remove_uninstalled(island, cx);

    let weak = Rc::downgrade(island);
    cx.subscribe(
        &island.settings.applications,
        move |_, change: &HotkeyChange, cx| {
            let (weak, change) = (weak.clone(), change.clone());
            // Registering with macOS and starting a key monitor run in a task of their own,
            // after gpui has let go of the app state.
            cx.spawn(async move |cx| {
                let Some(island) = weak.upgrade() else { return };
                match change {
                    HotkeyChange::Recording(true) => begin(&island, cx),
                    HotkeyChange::Recording(false) => end(&island, cx),
                    HotkeyChange::Set { bundle_id, chord } => set(&island, &bundle_id, chord, cx),
                }
            })
            .detach();
        },
    )
    .detach();

    // The Applications switch and every edit of a hot key change what macOS listens for.
    let weak = Rc::downgrade(island);
    let revisions = |palette: &Palette| {
        (
            palette.visibility.revision(),
            palette.app_hotkeys.revision(),
        )
    };
    let mut seen = revisions(island.view.read(cx).palette());
    cx.observe(&island.view, move |view, cx| {
        let current = revisions(view.read(cx).palette());
        if current == seen {
            return;
        }
        seen = current;
        let weak = weak.clone();
        cx.spawn(async move |cx| {
            if let Some(island) = weak.upgrade() {
                cx.update(|cx| sync(&island, cx));
            }
        })
        .detach();
    })
    .detach();

    let island = island.clone();
    cx.spawn(async move |cx| cx.update(|cx| sync(&island, cx)))
        .detach();
}

/// Makes what macOS listens for match the stored hot keys. With Applications switched off
/// nothing is registered: a chord left with macOS would be swallowed in every other app.
fn sync(island: &Island, cx: &App) {
    let hotkeys = &island.app_hotkeys;
    if hotkeys.capture.borrow().is_some() || island.capture.borrow().is_some() {
        return;
    }
    let palette = island.view.read(cx).palette();
    let wanted: HashMap<&str, Chord> = palette
        .app_hotkeys
        .registrations(&palette.visibility)
        .collect();
    let mut registered = hotkeys.registered.borrow_mut();
    registered.retain(|bundle_id, (chord, _)| wanted.get(bundle_id.as_str()) == Some(chord));
    for (bundle_id, chord) in wanted {
        if registered.contains_key(bundle_id) {
            continue;
        }
        let pressed = bundle_id.to_owned();
        match ActionShortcut::register(chord, move || islandcast_mac::toggle_application(&pressed))
        {
            Ok(shortcut) => {
                registered.insert(bundle_id.to_owned(), (chord, shortcut));
            }
            // Something else may hold the chord; the hot key stays shown but does not fire.
            Err(error) => {
                eprintln!("Islandcast could not register the hot key of {bundle_id}: {error}");
            }
        }
    }
}

/// Takes every hot key this recorder knows away from macOS, so the chord in force reaches the
/// recorder instead of running.
pub(super) fn pause(island: &Island) {
    island.app_hotkeys.registered.borrow_mut().clear();
}

/// A recorder started waiting.
fn begin(island: &Rc<Island>, cx: &mut AsyncApp) {
    pause(island);
    let _ = set_launcher_shortcut(None);
    window_management::pause_for_launcher_recording(island);
    island.hyper_key.register_shortcut(None, true);
    let page = island.settings.applications.clone();
    let executor = cx.foreground_executor().clone();
    let app = cx.clone();
    let capture = island.hyper_key.capture(move |chord| {
        let (page, mut app) = (page.clone(), app.clone());
        // In a task of its own: the monitor runs inside AppKit's event dispatch.
        executor
            .spawn(async move {
                page.update(&mut app, |page, cx| page.key_pressed(chord, cx));
            })
            .detach();
        // While it records, the recorder takes every key.
        true
    });
    let hears_keys = capture.is_some();
    island.app_hotkeys.capture.replace(capture);
    if !hears_keys {
        island
            .settings
            .applications
            .update(cx, |page, cx| page.stop_recording(cx));
    }
}

/// The recorder stopped waiting: everything it paused listens again.
fn end(island: &Rc<Island>, cx: &mut AsyncApp) {
    island.app_hotkeys.capture.take();
    island.register_shortcut();
    window_management::launcher_shortcut_changed(island, cx);
    cx.update(|cx| sync(island, cx));
}

/// Stops a recording that is under way, as when the Settings window is put away.
pub(super) fn stop_recording(island: &Island, cx: &mut AsyncApp) {
    island
        .settings
        .applications
        .update(cx, |page, cx| page.stop_recording(cx));
}

/// Stores the chord a recorder took, or says who already holds it.
fn set(island: &Rc<Island>, bundle_id: &str, chord: Option<Chord>, cx: &mut AsyncApp) {
    let page = &island.settings.applications;
    if let Some(chord) = chord
        && let Some(owner) = cx.update(|cx| owner(island, chord, bundle_id, cx))
    {
        page.update(cx, |page, cx| page.refuse(&owner, cx));
        return;
    }
    island.view.update(cx, |view, cx| {
        let hotkeys = &mut view.palette_mut().app_hotkeys;
        let before = hotkeys.revision();
        hotkeys.set(bundle_id, chord);
        if hotkeys.revision() != before {
            cx.emit(Effect::Save);
        }
        cx.notify();
    });
    if chord.is_some() {
        page.update(cx, |page, cx| page.stop_recording(cx));
    }
}

/// Who holds `chord`, other than the application being recorded.
fn owner(island: &Island, chord: Chord, recording: &str, cx: &App) -> Option<String> {
    if island.shortcut.get() == Some(chord) {
        return Some(LAUNCHER_NAME.to_owned());
    }
    let palette = island.view.read(cx).palette();
    palette
        .app_hotkeys
        .owner(chord, Some(recording))
        .map(|bundle_id| application_name(palette, bundle_id))
        .or_else(|| window_management::shortcut_owner(island, chord))
        // Everything named above is paused while a recorder waits, so a chord macOS still
        // refuses is one of the other features' commands.
        .or_else(|| {
            ActionShortcut::register(chord, || {})
                .is_err()
                .then(|| UNNAMED_HOLDER.to_owned())
        })
}

/// The name the launcher lists the application under, or its bundle identifier when the
/// application is not listed.
fn application_name(palette: &Palette, bundle_id: &str) -> String {
    palette
        .index
        .entries()
        .iter()
        .find(|entry| {
            entry.kind == Kind::Application && entry.bundle_id.as_deref() == Some(bundle_id)
        })
        .map_or_else(|| bundle_id.to_owned(), |entry| entry.name.clone())
}

/// The name of the application that already holds a chord.
pub(super) fn shortcut_owner(island: &Island, chord: Chord, cx: &App) -> Option<String> {
    let palette = island.view.read(cx).palette();
    let bundle_id = palette.app_hotkeys.owner(chord, None)?;
    Some(application_name(palette, bundle_id))
}

/// Whether the launcher may take `chord`. An application that holds it keeps it, and the
/// General page is told why.
pub(super) fn allows_launcher_shortcut(island: &Island, chord: Option<Chord>, cx: &App) -> bool {
    let Some(chord) = chord else { return true };
    let Some(owner) = shortcut_owner(island, chord, cx) else {
        return true;
    };
    let note: SharedString = format!("This shortcut belongs to {owner}.").into();
    island.shortcut_note.replace(Some(note.clone()));
    island.app_hotkeys.launcher_conflict.replace(Some(note));
    false
}

pub(super) fn take_launcher_conflict(island: &Island) -> Option<SharedString> {
    island.app_hotkeys.launcher_conflict.take()
}

/// The General page's recorder stopped waiting.
pub(super) fn resume(island: &Island, cx: &mut AsyncApp) {
    cx.update(|cx| sync(island, cx));
}

/// Include Shift redefined the Hyper chord: the hot keys recorded with the old one follow,
/// and every key cap is spelled for the new setting.
pub(super) fn hyper_key_changed(island: &Island, retarget: bool, cx: &mut AsyncApp) {
    let preferences = island.hyper_key.preferences();
    let launcher = island.shortcut.get();
    island.view.update(cx, |view, cx| {
        if retarget {
            let hotkeys = &mut view.palette_mut().app_hotkeys;
            let before = hotkeys.revision();
            hotkeys.retarget(
                |chord| preferences.retarget(chord),
                |chord| {
                    launcher == Some(chord)
                        || window_management::shortcut_owner(island, chord).is_some()
                        || ActionShortcut::register(chord, || {}).is_err()
                },
            );
            if hotkeys.revision() != before {
                cx.emit(Effect::Save);
            }
        }
        view.set_hyper_key(preferences, cx);
    });
}

/// A deleted application takes its Settings row with it, so nothing else could clear its hot
/// key. Out of the index and unknown to macOS: leaving a search folder is not a delete.
pub(super) fn remove_uninstalled(island: &Island, cx: &mut App) {
    island.view.update(cx, |view, cx| {
        let palette = view.palette_mut();
        let listed = |bundle_id: &str| {
            palette.index.entries().iter().any(|entry| {
                entry.kind == Kind::Application && entry.bundle_id.as_deref() == Some(bundle_id)
            })
        };
        let gone: Vec<String> = palette
            .app_hotkeys
            .all()
            .keys()
            .filter(|bundle_id| {
                !listed(bundle_id) && !islandcast_mac::is_application_installed(bundle_id)
            })
            .cloned()
            .collect();
        if gone.is_empty() {
            return;
        }
        palette
            .app_hotkeys
            .remove_uninstalled(|bundle_id| gone.iter().any(|gone| gone == bundle_id));
        cx.emit(Effect::Save);
        cx.notify();
    });
}
