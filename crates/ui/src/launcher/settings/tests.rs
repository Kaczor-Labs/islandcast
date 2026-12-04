use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, App, Entity, SharedString, TestAppContext, Window, WindowOptions, prelude::*,
};
use islandcast_core::chord::{Chord, Modifiers};
use islandcast_core::launcher::index::{Entry, Index, Kind, system_action_entries};
use islandcast_core::launcher::palette::{Effect, Palette};
use islandcast_core::launcher::search_scopes;

use super::{CONFLICT_DWELL, HotkeyChange, Items, ScopesChange};
use crate::images::Images;
use crate::launcher::Launcher;

struct Scene {
    window: AnyWindowHandle,
    launcher: Entity<Launcher>,
    page: Entity<Items>,
    effects: Rc<RefCell<Vec<Effect>>>,
    /// What the hot key recorders asked the app for.
    hotkeys: Rc<RefCell<Vec<HotkeyChange>>>,
    /// What the Search Scopes section asked the app for.
    scopes: Rc<RefCell<Vec<ScopesChange>>>,
}

const MAIL: &str = "com.example.mail";

fn application(name: &str) -> Entry {
    let mut entry = Entry::new(format!("/Applications/{name}.app"), name, Kind::Application);
    entry.bundle_id = Some(format!("com.example.{}", name.to_lowercase()));
    entry.build_search_profile();
    entry
}

/// The page in a window of its own, beside the launcher's, as in the app.
fn open(cx: &mut TestAppContext, kind: Kind) -> Scene {
    cx.update(gpui_kit::init);
    let (_, launcher) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let applications = ["Calendar", "Mail", "Notes", "Safari"].map(application);
                    let index = Index::new(applications.to_vec(), system_action_entries());
                    Launcher::new(
                        Palette::new(index),
                        Images::none(),
                        "1.0",
                        || 1_800_000_000.0,
                        window,
                        cx,
                    )
                })
            })
        })
        .expect("the launcher's window opens");
    let (window, page) = cx
        .update(|cx| {
            let launcher = launcher.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| Items::new(launcher, kind, Images::none(), window, cx))
            })
        })
        .expect("the page's window opens");
    let effects = Rc::new(RefCell::new(Vec::new()));
    let hotkeys = Rc::new(RefCell::new(Vec::new()));
    let scopes = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = effects.clone();
        cx.subscribe(&launcher, move |_, effect: &Effect, _| {
            seen.borrow_mut().push(effect.clone());
        })
        .detach();
        let asked = hotkeys.clone();
        cx.subscribe(&page, move |_, change: &HotkeyChange, _| {
            asked.borrow_mut().push(change.clone());
        })
        .detach();
        let asked = scopes.clone();
        cx.subscribe(&page, move |_, change: &ScopesChange, _| {
            asked.borrow_mut().push(*change);
        })
        .detach();
    });
    let scene = Scene {
        window,
        launcher,
        page,
        effects,
        hotkeys,
        scopes,
    };
    scene.act(cx, |_, _| {});
    scene
}

impl Scene {
    fn act(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.window, |_, window, cx| {
            act(window, cx);
            window.render_frame(cx);
        })
        .expect("the window is open");
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<SharedString>) {
        let id = id.into();
        self.act(cx, |window, cx| window.click(id, cx));
    }

    fn shows(&self, cx: &mut TestAppContext, id: impl Into<SharedString>) -> bool {
        let id = id.into();
        cx.update_window(self.window, |_, window, _| window.try_find(id).is_some())
            .expect("the window is open")
    }

    fn palette<Value>(
        &self,
        cx: &mut TestAppContext,
        read: impl FnOnce(&Palette) -> Value,
    ) -> Value {
        cx.update(|cx| read(self.launcher.read(cx).palette()))
    }

    fn alias(&self, cx: &mut TestAppContext, key: &str) -> Option<String> {
        self.palette(cx, |palette| palette.aliases.alias(key).map(str::to_owned))
    }

    /// A key pressed in the window, as the app's monitor hands it to the page.
    fn key(&self, cx: &mut TestAppContext, chord: Chord) -> bool {
        let page = self.page.clone();
        let mut taken = false;
        self.act(cx, |_, cx| {
            taken = page.update(cx, |page, cx| page.key_pressed(chord, cx));
        });
        taken
    }

    /// What the app does with a chord nothing else holds: stores it and ends the recording.
    fn store(&self, cx: &mut TestAppContext, bundle_id: &str, chord: Option<Chord>) {
        let (launcher, page) = (self.launcher.clone(), self.page.clone());
        self.act(cx, |_, cx| {
            launcher.update(cx, |launcher, cx| {
                launcher.palette_mut().app_hotkeys.set(bundle_id, chord);
                cx.notify();
            });
            if chord.is_some() {
                page.update(cx, |page, cx| page.stop_recording(cx));
            }
        });
    }

    fn is_recording(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| self.page.read(cx).is_recording())
    }

    fn asked(&self) -> Vec<HotkeyChange> {
        self.hotkeys.take()
    }
}

const BARE: Modifiers = Modifiers {
    command: false,
    option: false,
    control: false,
    shift: false,
    function: false,
};
const ESCAPE: Chord = Chord {
    key_code: 53,
    modifiers: BARE,
};
const DELETE: Chord = Chord {
    key_code: 51,
    modifiers: BARE,
};
/// ⌥M.
const OPTION_M: Chord = Chord {
    key_code: 46,
    modifiers: Modifiers {
        option: true,
        ..BARE
    },
};

fn set(bundle_id: &str, chord: Option<Chord>) -> HotkeyChange {
    HotkeyChange::Set {
        bundle_id: bundle_id.to_owned(),
        chord,
    }
}

#[gpui_kit::test]
fn a_checkbox_hides_an_item_from_the_launcher_and_keeps_it_listed(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("show-{MAIL}"));
    assert!(!scene.palette(cx, |palette| palette.visibility.is_item_visible(MAIL)));
    assert_eq!(scene.effects.borrow().as_slice(), [Effect::Save]);
    assert!(
        scene.shows(cx, format!("show-{MAIL}")),
        "a hidden item left the list"
    );

    scene.click(cx, format!("show-{MAIL}"));
    assert!(scene.palette(cx, |palette| palette.visibility.is_item_visible(MAIL)));
}

#[gpui_kit::test]
fn the_switch_turns_the_category_off_and_leaves_its_list_dimmed(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::SystemAction);
    assert!(scene.shows(cx, "alias-system-action:lock-screen"));

    scene.click(cx, "enable-system-actions");
    assert!(!scene.palette(cx, |palette| {
        palette.visibility.is_kind_enabled(Kind::SystemAction)
    }));
    assert_eq!(scene.effects.borrow().as_slice(), [Effect::Save]);
    assert!(scene.shows(cx, "alias-system-action:lock-screen"));

    scene.click(cx, "enable-system-actions");
    assert!(scene.palette(cx, |palette| {
        palette.visibility.is_kind_enabled(Kind::SystemAction)
    }));
}

#[gpui_kit::test]
fn an_alias_is_stored_on_return_put_back_on_escape_and_removed_by_the_clear_button(
    cx: &mut TestAppContext,
) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("alias-{MAIL}"));
    scene.act(cx, |window, cx| window.input("ml", cx));
    assert_eq!(scene.alias(cx, MAIL), None, "typing alone stored an alias");
    scene.act(cx, |window, cx| window.press("enter", cx));
    assert_eq!(scene.alias(cx, MAIL).as_deref(), Some("ml"));
    assert_eq!(scene.effects.borrow().as_slice(), [Effect::Save]);

    scene.click(cx, format!("alias-{MAIL}"));
    scene.act(cx, |window, cx| window.input("x", cx));
    scene.act(cx, |window, cx| window.press("escape", cx));
    assert_eq!(scene.alias(cx, MAIL).as_deref(), Some("ml"));

    scene.click(cx, format!("clear-alias-{MAIL}"));
    assert_eq!(scene.alias(cx, MAIL), None);
}

#[gpui_kit::test]
fn tab_stores_an_alias_and_goes_on_to_the_item_below(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("alias-{MAIL}"));
    scene.act(cx, |window, cx| window.input("ml", cx));
    scene.act(cx, |window, cx| window.press("tab", cx));
    assert_eq!(scene.alias(cx, MAIL).as_deref(), Some("ml"));

    scene.act(cx, |window, cx| window.input("nt", cx));
    scene.act(cx, |window, cx| window.press("enter", cx));
    assert_eq!(scene.alias(cx, "com.example.notes").as_deref(), Some("nt"));
}

#[gpui_kit::test]
fn a_click_outside_the_field_stores_the_alias(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("alias-{MAIL}"));
    scene.act(cx, |window, cx| window.input("ml", cx));
    scene.click(cx, "show-com.example.safari");
    assert_eq!(scene.alias(cx, MAIL).as_deref(), Some("ml"));
}

#[gpui_kit::test]
fn only_an_application_has_a_hot_key_recorder(cx: &mut TestAppContext) {
    let applications = open(cx, Kind::Application);
    assert!(applications.shows(cx, format!("record-hotkey-{MAIL}")));
    let actions = open(cx, Kind::SystemAction);
    assert!(!actions.shows(cx, "record-hotkey-system-action:lock-screen"));
}

#[gpui_kit::test]
fn every_system_action_has_a_shortcut_recorder_shown_or_hidden(cx: &mut TestAppContext) {
    use islandcast_core::launcher::system_action::SystemAction;

    cx.update(|cx| {
        crate::display_sound::shortcuts::Shortcuts::install(cx);
    });
    let scene = open(cx, Kind::SystemAction);
    // One that changes the sound and one that does not.
    for action in [SystemAction::LockScreen, SystemAction::VolumeUp] {
        let launcher = scene.launcher.clone();
        scene.act(cx, |_, cx| {
            launcher.update(cx, |view, cx| {
                let visibility = &mut view.palette_mut().visibility;
                visibility.set_item_visible(false, &action.entry_id());
                cx.notify();
            });
        });
        assert!(
            scene.shows(cx, format!("display-sound-shortcut-{}", action.id())),
            "{}",
            action.name()
        );
    }
}

#[gpui_kit::test]
fn a_recorder_takes_every_key_and_hands_a_chord_to_the_app(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    assert!(!scene.key(cx, OPTION_M), "no recorder is waiting");

    scene.click(cx, format!("record-hotkey-{MAIL}"));
    assert_eq!(scene.asked(), [HotkeyChange::Recording(true)]);
    let bare_letter = Chord {
        key_code: 46,
        modifiers: BARE,
    };
    assert!(
        scene.key(cx, bare_letter),
        "a plain key leaked while recording"
    );
    assert_eq!(scene.asked(), [], "a plain key is no hot key");

    assert!(scene.key(cx, OPTION_M));
    assert_eq!(scene.asked(), [set(MAIL, Some(OPTION_M))]);
    assert!(scene.is_recording(cx), "the app ends a recording it stored");
    scene.store(cx, MAIL, Some(OPTION_M));
    assert_eq!(scene.asked(), [HotkeyChange::Recording(false)]);
    assert!(scene.shows(cx, format!("clear-hotkey-{MAIL}")));
}

#[gpui_kit::test]
fn leaving_settings_ends_a_recording(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    cx.update_window(scene.window, |_, window, _| window.activate_window())
        .expect("the window is open");
    cx.run_until_parked();
    scene.click(cx, format!("record-hotkey-{MAIL}"));
    assert_eq!(scene.asked(), [HotkeyChange::Recording(true)]);
    gpui_kit::VisualTestContext::from_window(scene.window, cx).deactivate_window();
    assert!(
        !scene.is_recording(cx),
        "the recorder outlived the window's focus"
    );
    assert_eq!(scene.asked(), [HotkeyChange::Recording(false)]);
}

#[gpui_kit::test]
fn escape_keeps_the_hot_key_and_delete_removes_it(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.store(cx, MAIL, Some(OPTION_M));
    scene.click(cx, format!("record-hotkey-{MAIL}"));
    assert!(scene.key(cx, ESCAPE));
    assert_eq!(
        scene.asked(),
        [
            HotkeyChange::Recording(true),
            HotkeyChange::Recording(false)
        ]
    );

    scene.click(cx, format!("record-hotkey-{MAIL}"));
    assert!(scene.key(cx, DELETE));
    assert_eq!(
        scene.asked(),
        [
            HotkeyChange::Recording(true),
            set(MAIL, None),
            HotkeyChange::Recording(false)
        ]
    );
}

#[gpui_kit::test]
fn a_second_click_on_the_recorder_and_a_click_elsewhere_end_the_recording(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("record-hotkey-{MAIL}"));
    scene.click(cx, format!("record-hotkey-{MAIL}"));
    assert!(!scene.is_recording(cx));

    scene.click(cx, format!("record-hotkey-{MAIL}"));
    scene.asked();
    // The click that ends one recording goes on to start the next.
    scene.click(cx, "record-hotkey-com.example.notes");
    assert_eq!(
        scene.asked(),
        [
            HotkeyChange::Recording(false),
            HotkeyChange::Recording(true)
        ]
    );
    assert!(scene.key(cx, OPTION_M));
    assert_eq!(scene.asked(), [set("com.example.notes", Some(OPTION_M))]);

    scene.click(cx, "show-com.example.safari");
    assert!(!scene.is_recording(cx));
    assert!(
        !scene.palette(cx, |palette| palette
            .visibility
            .is_item_visible("com.example.safari")),
        "the click that ended the recording did not reach the checkbox"
    );
}

#[gpui_kit::test]
fn a_refused_chord_names_its_holder_for_a_moment_and_the_recorder_keeps_waiting(
    cx: &mut TestAppContext,
) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("record-hotkey-{MAIL}"));
    let page = scene.page.clone();
    scene.act(cx, |_, cx| {
        page.update(cx, |page, cx| page.refuse("Notes", cx));
    });
    let note = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            scene
                .page
                .read(cx)
                .conflict
                .as_ref()
                .map(|(note, _)| note.to_string())
        })
    };
    assert_eq!(note(cx).as_deref(), Some("Used by Notes"));
    assert!(scene.is_recording(cx));

    cx.executor()
        .advance_clock(CONFLICT_DWELL + std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(note(cx), None);
    assert!(scene.is_recording(cx));
    assert!(scene.key(cx, OPTION_M), "the recorder stopped taking keys");
}

#[gpui_kit::test]
fn the_clear_button_removes_a_hot_key_without_recording(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    assert!(!scene.shows(cx, format!("clear-hotkey-{MAIL}")));
    scene.store(cx, MAIL, Some(OPTION_M));
    // The button shows while the pointer is over the recorder.
    scene.act(cx, |window, cx| {
        window.hover(SharedString::from(format!("record-hotkey-{MAIL}")), cx);
    });
    scene.click(cx, format!("clear-hotkey-{MAIL}"));
    assert_eq!(scene.asked(), [set(MAIL, None)]);
}

#[gpui_kit::test]
fn a_recording_row_filtered_out_of_the_list_releases_the_keyboard(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("record-hotkey-{MAIL}"));
    scene.click(cx, "items-filter");
    assert!(
        !scene.is_recording(cx),
        "a click in the filter is a click elsewhere"
    );

    scene.click(cx, format!("record-hotkey-{MAIL}"));
    let filter = scene.page.clone();
    scene.act(cx, |window, cx| {
        let filter = filter.read(cx).filter.clone();
        filter.update(cx, |input, cx| input.set_value("Notes", window, cx));
    });
    scene.act(cx, |_, _| {});
    assert!(!scene.shows(cx, format!("record-hotkey-{MAIL}")));
    assert!(!scene.is_recording(cx));
}

#[gpui_kit::test]
fn search_scopes_are_removed_added_and_restored_and_each_change_asks_for_a_rescan(
    cx: &mut TestAppContext,
) {
    let scene = open(cx, Kind::Application);
    let scopes =
        |cx: &mut TestAppContext| scene.palette(cx, |palette| palette.search_scopes.clone());
    assert_eq!(scopes(cx), search_scopes::DEFAULTS);
    assert!(
        !scene.shows(cx, "restore-search-scopes"),
        "the defaults offer a restore"
    );

    scene.click(cx, "remove-scope-/Applications/Utilities");
    assert!(
        !scopes(cx)
            .iter()
            .any(|scope| scope == "/Applications/Utilities")
    );
    assert_eq!(scopes(cx).len(), search_scopes::DEFAULTS.len() - 1);
    assert_eq!(scene.scopes.take(), [ScopesChange::Changed]);
    assert_eq!(scene.effects.take(), [Effect::Save]);

    // Adding is the app's panel; the page only asks for it.
    scene.click(cx, "add-search-scope");
    assert_eq!(scene.scopes.take(), [ScopesChange::Add]);
    let page = scene.page.clone();
    scene.act(cx, |_, cx| {
        page.update(cx, |page, cx| {
            // One of them is already listed, with a trailing slash.
            page.add_scopes(
                vec!["/opt/tools/".to_owned(), "/Applications/".to_owned()],
                cx,
            );
        });
    });
    assert_eq!(scopes(cx).last().map(String::as_str), Some("/opt/tools"));
    assert_eq!(scopes(cx).len(), search_scopes::DEFAULTS.len());
    assert_eq!(scene.scopes.take(), [ScopesChange::Changed]);
    // A folder that is not there is listed with its warning.
    assert!(scene.shows(cx, "missing-scope-/opt/tools"));

    // What is already listed changes nothing and asks for nothing.
    scene.act(cx, |_, cx| {
        page.update(cx, |page, cx| {
            page.add_scopes(vec!["/opt/tools".to_owned()], cx)
        });
    });
    assert!(scene.scopes.take().is_empty());

    scene.click(cx, "restore-search-scopes");
    assert_eq!(scopes(cx), search_scopes::DEFAULTS);
    assert_eq!(scene.scopes.take(), [ScopesChange::Changed]);
    assert!(!scene.shows(cx, "restore-search-scopes"));
}

#[gpui_kit::test]
fn system_actions_have_no_search_scopes(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::SystemAction);
    assert!(!scene.shows(cx, "add-search-scope"));
}

#[gpui_kit::test]
fn a_click_outside_a_system_action_recorder_ends_it(cx: &mut TestAppContext) {
    use crate::display_sound::shortcuts::{Record, Shortcuts};
    use islandcast_core::launcher::system_action::SystemAction;

    let shortcuts = cx.update(Shortcuts::install);
    let records = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = records.clone();
        cx.subscribe(&shortcuts, move |_, record: &Record, _| {
            seen.borrow_mut().push(*record);
        })
        .detach();
    });
    let scene = open(cx, Kind::SystemAction);
    let rows = system_action_entries();
    let action = SystemAction::for_entry_id(&rows[0].id).expect("the first row is an action");
    scene.act(cx, |_, cx| {
        shortcuts.update(cx, |view, cx| view.set_recording(Some(action), cx));
    });
    scene.click(cx, "enable-system-actions");
    assert!(
        matches!(records.borrow().as_slice(), [Record::Cancel]),
        "{:?}",
        records.borrow()
    );
}
