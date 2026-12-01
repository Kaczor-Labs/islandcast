use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, App, ElementId, Entity, SharedString, TestAppContext, Window, WindowOptions,
    prelude::*,
};
use islandcast_core::chord::{Chord, Modifiers};
use islandcast_core::clipboard::{Command, Settings, Shortcut, Storage, Switch};

use super::{Change, Excluded, Kind, Page, Values, chord_of, shortcut_of};
use crate::images::Images;

const OPTION_COMMAND_V: Chord = Chord {
    key_code: 9,
    modifiers: Modifiers {
        command: true,
        option: true,
        control: false,
        shift: false,
        function: false,
    },
};

fn bare(key_code: u16) -> Chord {
    Chord {
        key_code,
        modifiers: Modifiers::default(),
    }
}

struct Scene {
    window: AnyWindowHandle,
    page: Entity<Page>,
    changes: Rc<RefCell<Vec<Change>>>,
}

fn open(cx: &mut TestAppContext, kind: Kind, values: Values) -> Scene {
    cx.update(gpui_kit::init);
    let (window, page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| Page::new(kind, values, Images::none(), window, cx))
            })
        })
        .expect("the window opens");
    let changes = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = changes.clone();
        cx.subscribe(&page, move |_, change: &Change, _| {
            seen.borrow_mut().push(change.clone());
        })
        .detach();
    });
    let scene = Scene {
        window,
        page,
        changes,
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

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        self.act(cx, |window, cx| window.click(id, cx));
    }

    fn shows(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        cx.update_window(self.window, |_, window, _| window.try_find(id).is_some())
            .expect("the window is open")
    }

    /// Hands the recorder a key, as the app does while it records.
    fn key(&self, cx: &mut TestAppContext, chord: Chord) -> bool {
        let taken = cx.update(|cx| self.page.update(cx, |page, cx| page.key_pressed(chord, cx)));
        self.act(cx, |_, _| {});
        taken
    }

    fn take_changes(&self) -> Vec<Change> {
        self.changes.take()
    }
}

fn recorder(command: Command) -> ElementId {
    ("record-shortcut", command as usize).into()
}

#[test]
fn a_shortcut_survives_the_trip_to_a_chord_and_back() {
    let shortcut = shortcut_of(OPTION_COMMAND_V);
    assert_eq!(
        shortcut,
        Shortcut {
            key_code: 9,
            modifiers: 0x0100 | 0x0800
        }
    );
    assert_eq!(chord_of(shortcut), OPTION_COMMAND_V);
}

#[gpui_kit::test]
fn an_off_history_still_offers_to_clear_its_saved_copies(cx: &mut TestAppContext) {
    let mut values = Values::default();
    values.settings.history_enabled = false;
    let scene = open(cx, Kind::History, values);
    assert!(scene.shows(cx, "enable-clipboard-history"));
    assert!(scene.shows(cx, "clear-history"));
    for hidden in ["clipboard-retention", "exclude-application"] {
        assert!(
            !scene.shows(cx, hidden),
            "{hidden} shows while history is off"
        );
    }
    assert!(!scene.shows(cx, recorder(Command::History)));

    scene.click(cx, "enable-clipboard-history");
    assert_eq!(scene.take_changes(), [Change::HistoryEnabled(true)]);

    // The page holds no setting itself: the sections come with the app's answer.
    scene.act(cx, |window, cx| {
        scene.page.update(cx, |page, cx| {
            page.set_values(Values::default(), window, cx);
        });
    });
    assert!(scene.shows(cx, recorder(Command::PasteSequentially)));
    for shown in [
        "clipboard-retention",
        "exclude-application",
        "clear-history",
    ] {
        assert!(
            scene.shows(cx, shown),
            "{shown} is missing while history is on"
        );
    }
}

#[gpui_kit::test]
fn the_recorder_binds_a_chord_to_its_command_and_clears_it_on_delete(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::History, Values::default());
    assert!(
        !scene.key(cx, OPTION_COMMAND_V),
        "a key was taken while idle"
    );

    scene.click(cx, recorder(Command::History));
    assert_eq!(scene.take_changes(), [Change::Recording(true)]);
    // A bare letter is no shortcut: the recorder keeps waiting.
    assert!(scene.key(cx, bare(0)));
    assert!(scene.take_changes().is_empty());

    assert!(scene.key(cx, OPTION_COMMAND_V));
    assert_eq!(
        scene.take_changes(),
        [
            Change::Shortcut(Command::History, Some(shortcut_of(OPTION_COMMAND_V))),
            Change::Recording(false)
        ]
    );

    scene.click(cx, recorder(Command::History));
    assert!(scene.key(cx, bare(51)));
    assert_eq!(
        scene.take_changes(),
        [
            Change::Recording(true),
            Change::Shortcut(Command::History, None),
            Change::Recording(false)
        ]
    );

    scene.click(cx, recorder(Command::History));
    assert!(scene.key(cx, bare(53)));
    assert_eq!(
        scene.take_changes(),
        [Change::Recording(true), Change::Recording(false)]
    );
}

#[gpui_kit::test]
fn the_history_page_reports_its_switches_and_the_apps_it_lists(cx: &mut TestAppContext) {
    let mut settings = Settings::default();
    settings.excluded_apps.insert("com.example.vault".into());
    let values = Values {
        settings,
        excluded: vec![Excluded {
            bundle_id: "com.example.vault".into(),
            name: "Vault".into(),
            path: None,
        }],
        ..Values::default()
    };
    let scene = open(cx, Kind::History, values);

    scene.click(cx, "clipboard-index-text");
    assert_eq!(scene.take_changes(), [Change::IndexText(true)]);

    scene.click(cx, "include-com.example.vault");
    assert_eq!(
        scene.take_changes(),
        [Change::Include("com.example.vault".into())]
    );

    scene.click(cx, "exclude-application");
    assert_eq!(scene.take_changes(), [Change::Exclude]);
}

#[gpui_kit::test]
fn a_switch_that_is_on_brings_its_command_and_the_pages_one_grant_notice(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Files, Values::default());
    assert!(!scene.shows(cx, recorder(Command::PastePlainText)));
    assert!(!scene.shows(cx, "grant-access"));

    scene.click(cx, ("Clipboard", 0usize));
    assert_eq!(
        scene.take_changes(),
        [Change::Switch(Switch::PastePlainText, true)]
    );

    let mut values = Values::default();
    values.settings.switches.insert(Switch::PastePlainText);
    scene.act(cx, |window, cx| {
        scene.page.update(cx, |page, cx| {
            page.set_values(values, window, cx);
        });
    });
    assert!(scene.shows(cx, recorder(Command::PastePlainText)));
    assert!(!scene.shows(cx, recorder(Command::CopyPath)));

    scene.click(cx, "grant-access");
    assert_eq!(scene.take_changes(), [Change::GrantAccess]);

    // With access granted the row goes.
    let mut values = Values {
        is_trusted: true,
        ..Values::default()
    };
    values.settings.switches.insert(Switch::PastePlainText);
    scene.act(cx, |window, cx| {
        scene.page.update(cx, |page, cx| {
            page.set_values(values, window, cx);
        });
    });
    assert!(!scene.shows(cx, "grant-access"));
}

#[gpui_kit::test]
fn an_alias_is_stored_when_its_field_is_left_with_return(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::History, Values::default());
    scene.click(cx, ("alias", Command::History as usize));
    scene.act(cx, |window, cx| {
        window.input("ch", cx);
        window.press("enter", cx);
    });
    assert_eq!(
        scene.take_changes(),
        [Change::Alias(Command::History, "ch".into())]
    );
}

#[gpui_kit::test]
fn taildrop_device_controls_share_the_published_command_id(cx: &mut TestAppContext) {
    // Ported from Tests/nc-Taildrop-settings-test.swift.
    let id = "command:nc-taildrop-to-test-laptop";
    let alias = format!("alias-{id}");
    let recorder = format!("record-shortcut-{id}");
    let checkbox = format!("show-command-{id}");
    let scene = open(cx, Kind::Files, Values::default());
    let devices = islandcast_core::taildrop::parse_devices("100.64.0.2\tTest Laptop\n");
    scene.act(cx, |_, cx| {
        scene.page.update(cx, |page, cx| {
            page.set_taildrop_devices(devices, BTreeSet::new(), cx);
        });
    });
    assert!(scene.shows(cx, "taildrop-enabled"));
    assert!(!scene.shows(cx, SharedString::from(recorder.clone())));

    let mut values = Values::default();
    values.settings.taildrop.enabled = true;
    scene.act(cx, |window, cx| {
        scene
            .page
            .update(cx, |page, cx| page.set_values(values, window, cx));
    });
    scene.click(cx, SharedString::from(alias));
    scene.act(cx, |window, cx| {
        window.input("send", cx);
        window.press("enter", cx);
    });
    assert_eq!(
        scene.take_changes(),
        [Change::TaildropAlias(id.into(), "send".into())]
    );

    scene.click(cx, SharedString::from(recorder.clone()));
    assert!(scene.key(cx, OPTION_COMMAND_V));
    assert_eq!(
        scene.take_changes(),
        [
            Change::Recording(true),
            Change::TaildropShortcut(id.into(), Some(OPTION_COMMAND_V)),
            Change::Recording(false),
        ]
    );

    scene.click(cx, SharedString::from(checkbox));
    assert_eq!(
        scene.take_changes(),
        [Change::TaildropVisibility(id.into(), false)]
    );

    scene.act(cx, |_, cx| {
        scene.page.update(cx, |page, cx| {
            page.set_taildrop_devices(Vec::new(), BTreeSet::new(), cx);
        });
    });
    assert!(!scene.shows(cx, SharedString::from(recorder)));
}

#[gpui_kit::test]
fn the_history_page_says_when_history_cannot_be_saved(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::History, Values::default());
    assert!(!scene.shows(cx, "clipboard-storage-notice"));
    for storage in [Storage::Session, Storage::Unavailable] {
        let values = Values {
            storage,
            ..Values::default()
        };
        scene.act(cx, |window, cx| {
            scene
                .page
                .update(cx, |page, cx| page.set_values(values, window, cx));
        });
        assert!(scene.shows(cx, "clipboard-storage-notice"), "{storage:?}");
    }
}
