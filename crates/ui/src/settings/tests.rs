use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::test::{ElementSnapshot, TestWindowExt};
use gpui_kit::{AnyWindowHandle, App, Entity, TestAppContext, Window, WindowOptions, prelude::*};
use islandcast_core::chord::{Chord, Modifiers};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::compact_bar::CompactBar;
use islandcast_core::launcher::index::Index;
use islandcast_core::launcher::palette::Palette;
use islandcast_core::settings::tab::Tab;

use super::about::{About, OpenLink};
use super::general::{Change, General, Values};
use super::{Close, EndRecording, Settings};
use crate::images::Images;

struct Scene {
    window: AnyWindowHandle,
    settings: Entity<Settings>,
    general: Entity<General>,
    changes: Rc<RefCell<Vec<Change>>>,
    closes: Rc<Cell<usize>>,
    links: Rc<RefCell<Vec<&'static str>>>,
}

const COMMAND_K: Chord = Chord {
    key_code: 40,
    modifiers: Modifiers {
        command: true,
        option: false,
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

pub(super) fn values() -> Values {
    Values {
        shortcut: Some(COMMAND_K),
        shortcut_note: None,
        sensitivities: vec!["Low".into(), "Medium".into(), "High".into()],
        sensitivity: 1,
        ranking_is_empty: false,
        shows_suggestions: false,
        compact_mode: true,
        compact_bar: CompactBar::default(),
        off_commands: vec![Command::SearchFiles],
        preferences: Default::default(),
        launch_at_login: false,
        login_note: None,
        system_number_format: Default::default(),
    }
}

fn open(cx: &mut TestAppContext) -> Scene {
    cx.update(gpui_kit::init);
    let views = Rc::new(RefCell::new(None));
    let (window, settings) = cx
        .update(|cx| {
            let views = views.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let general = cx.new(|cx| General::new(values(), Images::none(), window, cx));
                let about = cx.new(|_| About::new("1.0", Images::none()));
                views.replace(Some((general.clone(), about.clone())));
                let panes = vec![(Tab::General, general.into()), (Tab::About, about.into())];
                cx.new(|cx| Settings::new(panes, Images::none(), window, cx))
            })
        })
        .expect("the window opens");
    let (general, about) = views.take().expect("the pages were built");
    let changes = Rc::new(RefCell::new(Vec::new()));
    let closes = Rc::new(Cell::new(0));
    let links = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = changes.clone();
        cx.subscribe(&general, move |_, change: &Change, _| {
            seen.borrow_mut().push(*change);
        })
        .detach();
        let seen = closes.clone();
        cx.subscribe(&settings, move |_, _: &Close, _| seen.set(seen.get() + 1))
            .detach();
        // As the app does: every recorder ends when Settings asks.
        let page = general.clone();
        cx.subscribe(&settings, move |_, _: &EndRecording, cx| {
            page.update(cx, |general, cx| general.stop_recording(cx));
        })
        .detach();
        let seen = links.clone();
        cx.subscribe(&about, move |_, link: &OpenLink, _| {
            seen.borrow_mut().push(link.0);
        })
        .detach();
    });
    let scene = Scene {
        window,
        settings,
        general,
        changes,
        closes,
        links,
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

    fn click(&self, cx: &mut TestAppContext, id: &'static str) {
        self.act(cx, |window, cx| window.click(id, cx));
    }

    fn tab(&self, cx: &mut TestAppContext) -> Tab {
        cx.update(|cx| self.settings.read(cx).tab())
    }

    /// Hands the recorder a key, as the app does while it records.
    fn key(&self, cx: &mut TestAppContext, chord: Chord) -> bool {
        let taken = cx.update(|cx| {
            self.general
                .update(cx, |general, cx| general.key_pressed(chord, cx))
        });
        self.act(cx, |_, _| {});
        taken
    }

    fn take_changes(&self) -> Vec<Change> {
        self.changes.take()
    }
}

#[gpui_kit::test]
fn the_sidebar_moves_between_pages_and_the_toolbar_goes_back_and_forward(cx: &mut TestAppContext) {
    let scene = open(cx);
    assert_eq!(scene.tab(cx), Tab::General);

    scene.click(cx, "settings-tab-about");
    assert_eq!(scene.tab(cx), Tab::About);
    scene.click(cx, "settings-tab-applications");
    assert_eq!(scene.tab(cx), Tab::Applications);

    scene.click(cx, "settings-back");
    assert_eq!(scene.tab(cx), Tab::About);
    scene.click(cx, "settings-back");
    assert_eq!(scene.tab(cx), Tab::General);
    // Nowhere further back: the button does nothing.
    scene.click(cx, "settings-back");
    assert_eq!(scene.tab(cx), Tab::General);

    scene.click(cx, "settings-forward");
    assert_eq!(scene.tab(cx), Tab::About);
}

#[gpui_kit::test]
fn the_search_lists_results_and_a_result_opens_its_page_and_lights_its_row(
    cx: &mut TestAppContext,
) {
    use std::time::Duration;

    use crate::form::{MARK_DWELL, MARK_FADE, Mark, Marked};

    let scene = open(cx);
    let lit = |cx: &mut TestAppContext| {
        cx.update_window(scene.window, |_, window, cx| Mark::lit(window, cx))
            .expect("the window is open")
    };
    let finds = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(scene.window, |_, window, _| window.try_find(id).is_some())
            .expect("the window is open")
    };

    // Command-F puts the caret in the field, and a query replaces the pages with results.
    scene.act(cx, |window, cx| window.press("cmd-f", cx));
    scene.act(cx, |window, cx| window.input("learned", cx));
    assert!(!finds(cx, "settings-tab-about"));
    assert!(finds(cx, "settings-result-General/Search/Learned ranking"));

    // A row's result opens its page and lights the row; the light fades and goes out.
    scene.click(cx, "settings-result-General/Search/Learned ranking");
    assert_eq!(scene.tab(cx), Tab::General);
    assert_eq!(lit(cx), Some((Marked::Row("Learned ranking"), false)));
    cx.executor().advance_clock(MARK_DWELL);
    scene.act(cx, |_, _| {});
    assert_eq!(lit(cx), Some((Marked::Row("Learned ranking"), true)));
    cx.executor()
        .advance_clock(MARK_FADE + Duration::from_millis(1));
    scene.act(cx, |_, _| {});
    assert_eq!(lit(cx), None);

    // A page's result just opens the page, and it is a move the toolbar goes back from.
    scene.act(cx, |window, cx| window.press("escape", cx));
    assert!(finds(cx, "settings-tab-about"), "Escape kept the query");
    scene.act(cx, |window, cx| window.input("credits", cx));
    scene.click(cx, "settings-result-About//About");
    assert_eq!(scene.tab(cx), Tab::About);
    assert_eq!(lit(cx), None);
    scene.click(cx, "settings-back");
    assert_eq!(scene.tab(cx), Tab::General);

    // Any other navigation puts a pulse out.
    scene.act(cx, |window, cx| window.press("escape", cx));
    scene.act(cx, |window, cx| window.input("links", cx));
    scene.click(cx, "settings-result-About/Links/Links");
    assert_eq!(lit(cx), Some((Marked::Section("Links"), false)));
    scene.act(cx, |window, cx| window.press("escape", cx));
    scene.click(cx, "settings-tab-general");
    assert_eq!(lit(cx), None);
    assert_eq!(scene.closes.get(), 0, "Escape put the window away");

    // The arrow keys walk the results from the field, opening each one they land on.
    scene.act(cx, |window, cx| window.input("default action", cx));
    scene.act(cx, |window, cx| window.press("down", cx));
    assert_eq!(scene.tab(cx), Tab::Clipboard);
    scene.act(cx, |window, cx| window.press("down", cx));
    assert_eq!(scene.tab(cx), Tab::Snippets);
    scene.act(cx, |window, cx| window.press("up", cx));
    scene.act(cx, |window, cx| window.press("up", cx));
    assert_eq!(scene.tab(cx), Tab::Clipboard, "the first result is the top");
    assert_eq!(lit(cx), Some((Marked::Row("Default action"), false)));
    scene.act(cx, |window, cx| window.press("escape", cx));

    // Nothing found says so.
    scene.act(cx, |window, cx| window.input("zzqqxxj", cx));
    assert!(finds(cx, "settings-search-empty"));
}

#[gpui_kit::test]
fn a_window_being_opened_starts_over_and_an_open_one_moves_to_the_page(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.click(cx, "settings-tab-about");

    scene.act(cx, |window, cx| window.press("cmd-f", cx));
    scene.act(cx, |window, cx| window.input("learned", cx));

    scene.act(cx, |window, cx| {
        scene
            .settings
            .update(cx, |settings, cx| settings.present(None, true, window, cx));
    });
    assert_eq!(scene.tab(cx), Tab::About, "an open window lost its page");
    assert!(cx.update(|cx| !scene.settings.read(cx).search.read(cx).value().is_empty()));

    scene.act(cx, |window, cx| {
        scene
            .settings
            .update(cx, |settings, cx| settings.present(None, false, window, cx));
    });
    assert_eq!(scene.tab(cx), Tab::General);
    assert!(cx.update(|cx| scene.settings.read(cx).search.read(cx).value().is_empty()));

    scene.act(cx, |window, cx| {
        scene.settings.update(cx, |settings, cx| {
            settings.present(Some(Tab::About), false, window, cx);
        });
    });
    assert_eq!(scene.tab(cx), Tab::About);
}

#[gpui_kit::test]
fn command_w_asks_for_the_window_to_be_put_away_and_escape_does_not(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.act(cx, |window, cx| window.press("cmd-w", cx));
    assert_eq!(scene.closes.get(), 1);

    scene.act(cx, |window, cx| window.press("escape", cx));
    assert_eq!(scene.closes.get(), 1, "Escape put the window away");
}

#[gpui_kit::test]
fn the_recorder_binds_a_chord_keeps_the_binding_on_escape_and_clears_on_delete(
    cx: &mut TestAppContext,
) {
    let scene = open(cx);
    assert!(!scene.key(cx, COMMAND_K), "a key was taken while idle");
    assert!(scene.take_changes().is_empty());

    scene.click(cx, "record-show-launcher");
    assert_eq!(scene.take_changes(), [Change::Recording(true)]);

    // A bare letter is no shortcut: it goes nowhere and the recorder keeps waiting.
    assert!(scene.key(cx, bare(0)));
    assert!(scene.take_changes().is_empty());

    assert!(scene.key(cx, bare(53)));
    assert_eq!(scene.take_changes(), [Change::Recording(false)]);

    scene.click(cx, "record-show-launcher");
    assert!(scene.key(cx, COMMAND_K));
    assert_eq!(
        scene.take_changes(),
        [
            Change::Recording(true),
            Change::Shortcut(Some(COMMAND_K)),
            Change::Recording(false)
        ]
    );

    scene.click(cx, "record-show-launcher");
    assert!(scene.key(cx, bare(51)));
    assert_eq!(
        scene.take_changes(),
        [
            Change::Recording(true),
            Change::Shortcut(None),
            Change::Recording(false)
        ]
    );
}

#[gpui_kit::test]
fn a_second_click_or_a_click_elsewhere_ends_a_recording(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.click(cx, "record-show-launcher");
    scene.click(cx, "record-show-launcher");
    assert_eq!(
        scene.take_changes(),
        [Change::Recording(true), Change::Recording(false)]
    );

    scene.click(cx, "record-show-launcher");
    scene.click(cx, "show-animations");
    let changes = scene.take_changes();
    assert!(changes.contains(&Change::Recording(false)), "{changes:?}");
    assert!(
        changes.contains(&Change::ShowAnimations(false)),
        "{changes:?}"
    );
}

#[gpui_kit::test]
fn leaving_the_page_ends_its_recording(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.click(cx, "record-show-launcher");
    scene.click(cx, "settings-tab-about");
    assert_eq!(
        scene.take_changes(),
        [Change::Recording(true), Change::Recording(false)]
    );

    scene.click(cx, "settings-tab-general");
    scene.click(cx, "record-show-launcher");
    scene.act(cx, |window, cx| {
        scene.settings.update(cx, |settings, cx| {
            settings.present(Some(Tab::About), true, window, cx);
        });
    });
    assert_eq!(
        scene.take_changes(),
        [Change::Recording(true), Change::Recording(false)]
    );
}

#[gpui_kit::test]
fn a_search_result_scrolls_to_the_secure_input_switch(cx: &mut TestAppContext) {
    use islandcast_core::hyper_key::{PhysicalKey, Preferences};

    use super::hyper_key::Snapshot;

    let scene = open(cx);
    scene.act(cx, |window, cx| {
        scene.general.update(cx, |general, cx| {
            let snapshot = Snapshot {
                preferences: Preferences {
                    key: PhysicalKey::CapsLock,
                    ..Preferences::default()
                },
                status: Default::default(),
                takeover: None,
                diagnostics: None,
            };
            general.set_hyper_key(snapshot, window, cx);
        });
    });
    scene.act(cx, |window, cx| window.press("cmd-f", cx));
    scene.act(cx, |window, cx| window.input("secure input", cx));
    scene.click(
        cx,
        "settings-result-General/Hyper Key/Secure Input Compatibility",
    );
    for _ in 0..3 {
        scene.act(cx, |_, _| {});
    }
    let offset = cx.update(|cx| scene.general.read(cx).scroll_handle().offset().y);
    assert!(offset < gpui_kit::px(0.0), "the page stayed at {offset:?}");
}

#[gpui_kit::test]
fn putting_the_window_away_puts_a_result_light_out(cx: &mut TestAppContext) {
    use crate::form::Mark;

    let scene = open(cx);
    scene.click(cx, "record-show-launcher");
    scene.act(cx, |_, cx| {
        scene
            .settings
            .update(cx, |settings, cx| settings.put_away(cx));
    });
    assert_eq!(
        scene.take_changes(),
        [Change::Recording(true), Change::Recording(false)]
    );

    scene.act(cx, |window, cx| window.press("cmd-f", cx));
    scene.act(cx, |window, cx| window.input("learned", cx));
    scene.click(cx, "settings-result-General/Search/Learned ranking");
    let lit = |cx: &mut TestAppContext| {
        cx.update_window(scene.window, |_, window, cx| Mark::lit(window, cx))
            .expect("the window is open")
    };
    assert!(lit(cx).is_some());

    scene.act(cx, |_, cx| {
        scene
            .settings
            .update(cx, |settings, cx| settings.put_away(cx));
    });
    assert_eq!(lit(cx), None);
    assert!(cx.update(|cx| scene.settings.read(cx).pulse.is_none()));
}

#[gpui_kit::test]
fn the_page_shows_what_it_is_given_and_reports_a_switch(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.click(cx, "show-animations");
    assert_eq!(scene.take_changes(), [Change::ShowAnimations(false)]);

    // The page holds no setting itself: until the app answers, the switch still reads on.
    scene.click(cx, "show-animations");
    assert_eq!(scene.take_changes(), [Change::ShowAnimations(false)]);

    scene.act(cx, |window, cx| {
        scene.general.update(cx, |general, cx| {
            let mut values = values();
            values.preferences.animations_enabled = false;
            general.set_values(values, window, cx);
        });
    });
    scene.click(cx, "show-animations");
    assert_eq!(scene.take_changes(), [Change::ShowAnimations(true)]);
}

#[gpui_kit::test]
fn a_link_on_the_about_page_asks_for_its_address(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.click(cx, "settings-tab-about");
    scene.click(cx, "about-link-source");
    assert_eq!(
        scene.links.borrow().as_slice(),
        ["https://github.com/Kaczor-Labs/islandcast"]
    );
}

/// Does with General's changes what the app does: keeps them in a launcher, then shows the
/// page what the launcher now holds.
fn settle(scene: &Scene, cx: &mut TestAppContext, launcher: &mut Palette) {
    for change in scene.take_changes() {
        match change {
            Change::CompactMode(compact) => launcher.set_compact_mode(compact),
            Change::CompactShortcut(edit) => launcher.edit_compact_bar(edit),
            other => panic!("General sent {other:?}"),
        }
    }
    let mut values = values();
    values.compact_mode = launcher.compact_mode();
    values.compact_bar = launcher.compact_bar().clone();
    scene.act(cx, |window, cx| {
        scene
            .general
            .update(cx, |general, cx| general.set_values(values, window, cx));
    });
}

impl Scene {
    fn finds(&self, cx: &mut TestAppContext, id: &'static str) -> Option<ElementSnapshot> {
        cx.update_window(self.window, |_, window, _| window.try_find(id))
            .expect("the window is open")
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.act(cx, |window, cx| window.press(key, cx));
    }

    /// Presses `key` until the control `id` has the keyboard focus.
    fn focus_with(&self, cx: &mut TestAppContext, key: &str, id: &'static str) {
        for _ in 0..200 {
            if self.finds(cx, id).and_then(|control| control.focused()) == Some(true) {
                return;
            }
            self.press(cx, key);
        }
        panic!("{key} never reached {id}");
    }
}

#[gpui_kit::test]
fn window_mode_changes_from_the_keyboard_and_compact_shortcuts_follow_it(cx: &mut TestAppContext) {
    let scene = open(cx);
    let mut launcher = Palette::new(Index::default());
    assert!(scene.finds(cx, "compact-shortcut-add").is_some());

    scene.focus_with(cx, "tab", "window-mode-expanded");
    scene.press(cx, "enter");
    settle(&scene, cx, &mut launcher);
    assert!(!launcher.compact_mode(), "Return chose Expanded");
    assert!(scene.finds(cx, "compact-shortcut-add").is_none());
    assert!(
        scene.finds(cx, "show-suggestions").is_some(),
        "suggestions stay in both modes"
    );

    scene.focus_with(cx, "shift-tab", "window-mode-compact");
    scene.press(cx, "space");
    settle(&scene, cx, &mut launcher);
    assert!(launcher.compact_mode(), "Space chose Compact");
    assert!(scene.finds(cx, "compact-shortcut-add").is_some());
}

#[gpui_kit::test]
fn compact_shortcuts_move_and_go_in_the_launcher(cx: &mut TestAppContext) {
    let scene = open(cx);
    let mut launcher = Palette::new(Index::default());
    scene.click(cx, "compact-shortcut-up:command:search-emoji");
    settle(&scene, cx, &mut launcher);
    // The first shortcut has nowhere higher to go.
    scene.click(cx, "compact-shortcut-up:command:search-emoji");
    scene.click(cx, "compact-shortcut-remove:command:search-quicklinks");
    settle(&scene, cx, &mut launcher);
    assert_eq!(
        launcher.compact_bar().commands(),
        [
            Command::SearchEmoji,
            Command::ClipboardHistory,
            Command::SearchFiles,
        ]
    );
    assert!(
        scene
            .finds(cx, "compact-shortcut-remove:command:search-quicklinks")
            .is_none()
    );
}
