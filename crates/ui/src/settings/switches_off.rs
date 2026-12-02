//! Every feature switch, turned off: what it governs stays on its page and takes no click or key,
//! while the switch itself stays live.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use gpui_kit::test::{ElementSnapshot, TestQueryExt, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, ElementId, Entity, EventEmitter, InputEvent,
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Point, SharedString, TestAppContext,
    Window, WindowBounds, WindowOptions, prelude::*, px, size,
};
use islandcast_core::launcher::index::{Entry, Index, Kind, system_action_entries};
use islandcast_core::launcher::palette::{Effect, Palette};
use islandcast_core::settings::tab::Tab;

use super::{capture, clipboard, display_sound, downloads_extras, general, island, keyboard_mouse};
use super::{text_items::TextItemsSettings, window_management};
use crate::form;
use crate::images::Images;
use crate::launcher::Launcher;
use crate::text_items::{Dispatch, Library, LibraryKind};

/// One feature switch, off, on its page.
struct Off {
    page: &'static str,
    window: AnyWindowHandle,
    /// Everything the page asked the app for.
    asked: Rc<Cell<usize>>,
    switch: ElementId,
    governed: Vec<ElementId>,
}

fn ids(ids: &[&'static str]) -> Vec<ElementId> {
    ids.iter().copied().map(ElementId::from).collect()
}

/// Tall enough that every control a test reaches is on screen.
fn tall() -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            Point::default(),
            size(px(900.0), px(4000.0)),
        ))),
        ..WindowOptions::default()
    }
}

fn open<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    cx.update(|cx| gpui_kit::open_window(tall(), cx, build))
        .expect("the page opens")
}

fn count<V: EventEmitter<E>, E: 'static>(
    cx: &mut TestAppContext,
    entity: &Entity<V>,
    asked: &Rc<Cell<usize>>,
) {
    let asked = asked.clone();
    cx.update(|cx| {
        cx.subscribe(entity, move |_, _: &E, _| asked.set(asked.get() + 1))
            .detach();
    });
}

fn text_items(cx: &mut TestAppContext, kind: LibraryKind) -> Off {
    let asked = Rc::new(Cell::new(0));
    let dispatch: Dispatch = {
        let asked = asked.clone();
        Rc::new(move |_, _| asked.set(asked.get() + 1))
    };
    let (window, _) = open(cx, move |window, cx| {
        let mut library = Library::default();
        library.quicklinks.enabled = false;
        library.quicklinks.show_in_launcher = true;
        library.snippets_enabled = false;
        library.snippets_in_launcher = true;
        let library = cx.new(|_| library);
        cx.new(|cx| TextItemsSettings::new(kind, library, dispatch, Images::none(), window, cx))
    });
    match kind {
        LibraryKind::Quicklinks => Off {
            page: "Quicklinks",
            window,
            asked,
            switch: "quicklinks-enabled".into(),
            governed: ids(&[
                "quicklinks-in-launcher",
                "add-quicklink",
                "new-window",
                "import-quicklinks",
            ]),
        },
        LibraryKind::Snippets => Off {
            page: "Snippets",
            window,
            asked,
            switch: "snippets-enabled".into(),
            governed: ids(&[
                "snippets-in-launcher",
                "add-snippet",
                "choose-snippet-folder",
            ]),
        },
    }
}

fn application() -> Entry {
    let mut entry = Entry::new("/Applications/Mail.app", "Mail", Kind::Application);
    entry.bundle_id = Some("com.example.mail".into());
    entry.build_search_profile();
    entry
}

fn launcher(cx: &mut TestAppContext, asked: &Rc<Cell<usize>>) -> Entity<Launcher> {
    let (_, launcher) = open(cx, |window, cx| {
        cx.new(|cx| {
            let index = Index::new(vec![application()], system_action_entries());
            let mut palette = Palette::new(index);
            for kind in [Kind::SystemAction, Kind::Application] {
                palette.visibility.set_kind_enabled(false, kind);
            }
            Launcher::new(palette, Images::none(), "1.0", || 0.0, window, cx)
        })
    });
    count::<_, Effect>(cx, &launcher, asked);
    launcher
}

fn launcher_pages(cx: &mut TestAppContext) -> Vec<Off> {
    let mut pages = Vec::new();

    for kind in [Kind::SystemAction, Kind::Application] {
        let asked = Rc::new(Cell::new(0));
        let model = launcher(cx, &asked);
        let (window, page) = open(cx, move |window, cx| {
            cx.new(|cx| {
                crate::launcher::settings::Items::new(model, kind, Images::none(), window, cx)
            })
        });
        count::<_, crate::launcher::settings::HotkeyChange>(cx, &page, &asked);
        count::<_, crate::launcher::settings::ScopesChange>(cx, &page, &asked);
        let (page, switch, first) = match kind {
            Kind::SystemAction => (
                "System Actions",
                "enable-system-actions",
                system_action_entries()[0].preference_key().to_owned(),
            ),
            _ => (
                "Applications",
                "enable-applications",
                application().preference_key().to_owned(),
            ),
        };
        pages.push(Off {
            page,
            window,
            asked,
            switch: switch.into(),
            governed: vec![SharedString::from(format!("show-{first}")).into()],
        });
    }

    let asked = Rc::new(Cell::new(0));
    let model = launcher(cx, &asked);
    let (window, page) = open(cx, move |window, cx| {
        let values = window_management::Values::new(
            islandcast_core::window_management::Settings {
                enabled: false,
                ..Default::default()
            },
            Vec::new(),
            Vec::new(),
        );
        cx.new(|cx| {
            window_management::WindowManagement::new(model, values, Images::none(), window, cx)
        })
    });
    count::<_, window_management::Change>(cx, &page, &asked);
    pages.push(Off {
        page: "Window Management",
        window,
        asked,
        switch: "enable-window-management".into(),
        governed: ids(&[
            "show-window-management",
            "wrap-window-displays",
            "new-custom-size",
        ]),
    });

    let asked = Rc::new(Cell::new(0));
    let model = launcher(cx, &asked);
    let (window, page) = open(cx, move |window, cx| {
        let values = crate::file_search::SettingsValues {
            preferences: islandcast_core::file_search::Preferences {
                enabled: false,
                ..Default::default()
            },
            granted: true,
            status: islandcast_core::file_search::Status::Off,
            built_label: None,
            shortcut: None,
            shortcut_note: None,
            missing: HashSet::new(),
            volume_name: None,
        };
        cx.new(|cx| crate::file_search::Settings::new(model, values, Images::none(), window, cx))
    });
    count::<_, crate::file_search::SettingsRequest>(cx, &page, &asked);
    pages.push(Off {
        page: "File Search",
        window,
        asked,
        switch: "file-search-enabled".into(),
        governed: ids(&[
            "file-search-in-launcher",
            "file-search-hidden",
            "file-search-add-scope",
        ]),
    });
    pages
}

fn clipboard_pages(cx: &mut TestAppContext) -> Vec<Off> {
    use islandcast_core::clipboard::{Command, Settings, Storage, Switch};
    let values = || clipboard::Values {
        settings: Settings {
            history_enabled: false,
            ..Settings::default()
        },
        excluded: Vec::new(),
        refused: BTreeSet::new(),
        is_trusted: true,
        storage: Storage::Persistent,
    };
    let mut pages = Vec::new();
    let command = |command: Command| ElementId::from(("show-command", command as usize));
    let position = |switches: &[Switch], switch: Switch| {
        switches
            .iter()
            .position(|each| *each == switch)
            .expect("the switch is on the page")
    };
    let files: [(&'static str, &[Switch], Switch, ElementId); 4] = [
        (
            "Clipboard",
            &Switch::CLIPBOARD,
            Switch::PastePlainText,
            command(Command::PastePlainText),
        ),
        (
            "Clipboard",
            &Switch::CLIPBOARD,
            Switch::CopyPath,
            command(Command::CopyPath),
        ),
        (
            "Clipboard",
            &Switch::CLIPBOARD,
            Switch::CleanCopiedLinks,
            ("link-rule", 0_usize).into(),
        ),
        (
            "Finder",
            &Switch::FINDER,
            Switch::FinderRename,
            command(Command::RenameInFinder),
        ),
    ];
    let asked = Rc::new(Cell::new(0));
    let (window, page) = open(cx, move |window, cx| {
        cx.new(|cx| {
            clipboard::Page::new(
                clipboard::Kind::History,
                values(),
                Images::none(),
                window,
                cx,
            )
        })
    });
    count::<_, clipboard::Change>(cx, &page, &asked);
    pages.push(Off {
        page: "Clipboard",
        window,
        asked,
        switch: "enable-clipboard-history".into(),
        governed: vec![
            "clipboard-index-text".into(),
            "exclude-application".into(),
            command(Command::History),
        ],
    });
    for (header, switches, switch, governed) in files {
        let asked = Rc::new(Cell::new(0));
        let (window, page) = open(cx, move |window, cx| {
            cx.new(|cx| {
                clipboard::Page::new(clipboard::Kind::Files, values(), Images::none(), window, cx)
            })
        });
        count::<_, clipboard::Change>(cx, &page, &asked);
        pages.push(Off {
            page: "Clipboard & Files",
            window,
            asked,
            switch: (header, position(switches, switch)).into(),
            governed: vec![governed],
        });
    }
    let asked = Rc::new(Cell::new(0));
    let mut archives = crate::archives::Snapshot::default();
    archives.settings.enabled = false;
    cx.update(|cx| cx.set_global(archives));
    let (window, page) = open(cx, |window, cx| {
        cx.new(|cx| crate::archives::SettingsSection::new(window, cx))
    });
    count::<_, crate::archives::Change>(cx, &page, &asked);
    pages.push(Off {
        page: "Clipboard & Files",
        window,
        asked,
        switch: "Archives".into(),
        governed: ids(&["Extract in place"]),
    });
    pages
}

fn islandcast_pages(cx: &mut TestAppContext) -> Vec<Off> {
    use islandcast_core::display_sound::{Switch, Toggle};
    let mut pages = Vec::new();

    let asked = Rc::new(Cell::new(0));
    let (window, page) = open(cx, |window, cx| {
        cx.new(|cx| {
            // Day on, so only the alarm switch dims rows on the page.
            let day = island::DayValues {
                settings: islandcast_core::day::DaySettings {
                    enabled: true,
                    ..Default::default()
                },
                ..Default::default()
            };
            island::Island::new(
                true,
                Default::default(),
                Default::default(),
                day,
                window,
                cx,
            )
        })
    });
    cx.update(|cx| page.update(cx, |page, cx| page.set_alarms(false, true, cx)));
    count::<_, island::AlarmsChange>(cx, &page, &asked);
    pages.push(Off {
        page: "Island",
        window,
        asked,
        switch: "alarms-enabled".into(),
        governed: ids(&["alarm-sound"]),
    });

    let asked = Rc::new(Cell::new(0));
    let (window, page) = open(cx, |window, cx| {
        cx.new(|cx| {
            let day = island::DayValues {
                settings: islandcast_core::day::DaySettings {
                    enabled: false,
                    ..Default::default()
                },
                calendar: islandcast_core::day::agenda::CalendarAccess {
                    authorized: false,
                    ..Default::default()
                },
            };
            island::Island::new(
                true,
                Default::default(),
                Default::default(),
                day,
                window,
                cx,
            )
        })
    });
    cx.update(|cx| page.update(cx, |page, cx| page.set_alarms(true, true, cx)));
    count::<_, island::DayChange>(cx, &page, &asked);
    pages.push(Off {
        page: "Island",
        window,
        asked,
        switch: "day-enabled".into(),
        governed: ids(&["day-city", "day-symbols", "day-calendar-access"]),
    });

    let asked = Rc::new(Cell::new(0));
    let (window, page) = open(cx, |window, cx| {
        let mut settings = islandcast_core::keyboard_mouse::Settings::default();
        settings.set_switch(
            islandcast_core::keyboard_mouse::Feature::QuitProtection,
            islandcast_core::keyboard_mouse::Switch::Off,
        );
        let values = keyboard_mouse::Values::new(settings);
        cx.new(|cx| keyboard_mouse::KeyboardMouse::new(values, window, cx))
    });
    count::<_, keyboard_mouse::Change>(cx, &page, &asked);
    pages.push(Off {
        page: "Keyboard & Mouse",
        window,
        asked,
        switch: "quit-protection".into(),
        governed: ids(&["quit-confirmation-mode"]),
    });

    for (switch, governed) in [
        (Toggle::DisplayBrightness, Toggle::ExtraDimming),
        (Toggle::StopMusicOpening, Toggle::ResumeLastPlayer),
    ] {
        let asked = Rc::new(Cell::new(0));
        let mut options = display_sound::Options::default();
        options.set(switch, Switch::Off);
        let controls = cx.new(|_| display_sound::Controls::new(options, Some(Vec::new())));
        count::<_, display_sound::Change>(cx, &controls, &asked);
        let (window, _) = open(cx, move |window, cx| {
            cx.new(|cx| display_sound::DisplaySound::new(controls, Images::none(), window, cx))
        });
        pages.push(Off {
            page: "Display & Sound",
            window,
            asked,
            switch: switch.label().into(),
            governed: vec![governed.label().into()],
        });
    }

    let capture: [(&str, &[&'static str]); 3] = [
        (
            "screenshots-enabled",
            &["edit-after-capture", "screenshot-destination"],
        ),
        (
            "recording-enabled",
            &["record-system-audio", "recording-codec"],
        ),
        ("color-picker-enabled", &["color-format"]),
    ];
    for (switch, governed) in capture {
        let asked = Rc::new(Cell::new(0));
        let (window, page) = open(cx, |window, cx| {
            let mut preferences = islandcast_core::capture::Preferences {
                screenshots: false,
                color_picker: false,
                ..Default::default()
            };
            preferences.recording.enabled = false;
            let values = capture::Values {
                preferences,
                commands: Vec::new(),
                recent: Vec::new(),
            };
            cx.new(|cx| capture::CapturePage::new(values, Images::none(), window, cx))
        });
        count::<_, capture::Change>(cx, &page, &asked);
        pages.push(Off {
            page: "Capture",
            window,
            asked,
            switch: switch.into(),
            governed: ids(governed),
        });
    }

    let asked = Rc::new(Cell::new(0));
    let (window, page) = open(cx, |window, cx| {
        cx.new(|cx| crate::dictation::Settings::new(Default::default(), window, cx))
    });
    count::<_, crate::dictation::Change>(cx, &page, &asked);
    pages.push(Off {
        page: "Dictation",
        window,
        asked,
        switch: "enable-dictation".into(),
        governed: ids(&[
            "dictation-shortcut",
            "dictation-clear",
            "dictation-mode",
            "dictation-destination",
            "dictation-model",
            "dictation-accessibility",
        ]),
    });

    let mut snapshot = crate::downloads_extras::Snapshot::default();
    let settings = &mut snapshot.settings;
    (settings.downloads, settings.distill, settings.torrents) = (false, false, false);
    (settings.small_tools, settings.scripts, settings.timer) = (false, false, false);
    cx.update(|cx| cx.set_global(snapshot));
    let downloads: [(Tab, &str, &[&'static str]); 6] = [
        (
            Tab::Downloads,
            "Downloads",
            &["Fast Downloads with aria2c", "Builtin(Video)-shown"],
        ),
        (
            Tab::Downloads,
            "Distill",
            &["Distill Timestamps", "choose-markdown", "run-distill"],
        ),
        (Tab::Downloads, "Torrents", &["Builtin(TorrentFile)-shown"]),
        (Tab::SmallTools, "Small Tools", &["Builtin(Password)-shown"]),
        (
            Tab::SmallTools,
            "Island Timer",
            &["Builtin(StartTimer)-shown"],
        ),
        (
            Tab::ScriptCommands,
            "Enable custom commands",
            &["new-script"],
        ),
    ];
    for (tab, switch, governed) in downloads {
        let asked = Rc::new(Cell::new(0));
        let (window, page) = open(cx, move |window, cx| {
            cx.new(|cx| downloads_extras::Page::new(tab, window, cx))
        });
        count::<_, crate::downloads_extras::Intent>(cx, &page, &asked);
        pages.push(Off {
            page: tab.title(),
            window,
            asked,
            switch: switch.into(),
            governed: ids(governed),
        });
    }

    pages
}

fn transcription_page(cx: &mut TestAppContext) -> Off {
    let asked = Rc::new(Cell::new(0));
    let (window, page) = open(cx, |window, cx| {
        cx.new(|cx| crate::transcription_server::Page::new(Default::default(), window, cx))
    });
    count::<_, crate::transcription_server::Intent>(cx, &page, &asked);
    Off {
        page: Tab::Transcription.title(),
        window,
        asked,
        switch: "share-local-transcription".into(),
        governed: ids(&[
            "transcription-server-port",
            "apply-transcription-port",
            "copy-transcription-url",
            "copy-transcription-token",
            "regenerate-transcription-token",
        ]),
    }
}

fn general_page(cx: &mut TestAppContext) -> Off {
    let asked = Rc::new(Cell::new(0));
    let (window, page) = open(cx, |window, cx| {
        cx.new(|cx| general::General::new(super::tests::values(), Images::none(), window, cx))
    });
    count::<_, general::Change>(cx, &page, &asked);
    Off {
        page: "General",
        window,
        asked,
        switch: "hyper-key".into(),
        governed: ids(&["hyper-include-shift"]),
    }
}

fn dimmed(element: &ElementSnapshot) -> bool {
    element.path().contains(&ElementId::from(form::GATED_OFF))
}

/// Clicks the middle of every element in a dimmed part that only the layer over it keeps from
/// the pointer; returns those that asked the app for something.
fn clicks_reach_nothing(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    asked: &Rc<Cell<usize>>,
) -> Vec<String> {
    let targets: Vec<_> = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window
                .elements()
                .into_iter()
                .filter(|element| {
                    dimmed(element) && element.visible() && element.disabled() != Some(true)
                })
                .map(|element| (element.path().last().cloned(), element.bounds().center()))
                .collect()
        })
        .expect("the page is open");
    let mut took = Vec::new();
    for (name, center) in targets {
        // Raw events on the frame rendered above: a click the layer stops changes nothing to draw.
        cx.update_window(window, |_, window, cx| {
            let (button, position, modifiers) = (MouseButton::Left, center, Modifiers::default());
            let down = MouseDownEvent {
                button,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            };
            window.dispatch_event(down.to_platform_input(), cx);
            let up = MouseUpEvent {
                button,
                position,
                modifiers,
                click_count: 1,
            };
            window.dispatch_event(up.to_platform_input(), cx);
        })
        .expect("the page is open");
        if asked.replace(0) > 0 {
            took.push(format!("{name:?} took a click"));
        }
    }
    took
}

/// Tabs through the page once and gives every stop in a dimmed part Space, Return and typing;
/// returns the stops that are not disabled or that asked the app for something.
fn keys_reach_nothing(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    asked: &Rc<Cell<usize>>,
) -> Vec<String> {
    let mut seen = Vec::new();
    let mut live_stops = Vec::new();
    while seen.len() < 500 {
        let stop = cx
            .update_window(window, |_, window, cx| {
                window.focus_next(cx);
                window.render_frame(cx);
                let focused = window.focused(cx)?;
                if seen.contains(&focused) {
                    return None;
                }
                seen.push(focused);
                let at = window
                    .elements()
                    .into_iter()
                    .find(|element| element.focused() == Some(true));
                let live = at.as_ref().is_some_and(|element| !dimmed(element));
                let disabled = at.as_ref().and_then(|element| element.disabled());
                let name = at.and_then(|element| element.path().last().cloned());
                Some((live, disabled, name))
            })
            .expect("the page is open");
        let Some((live, disabled, at)) = stop else {
            break;
        };
        if live {
            continue;
        }
        if disabled != Some(true) {
            live_stops.push(format!("{at:?} is not disabled"));
        }
        cx.update_window(window, |_, window, cx| {
            window.press("space", cx);
            window.press("enter", cx);
            window.input("x", cx);
            window.press("enter", cx);
            window.render_frame(cx);
        })
        .expect("the page is open");
        if asked.replace(0) > 0 {
            live_stops.push(format!("{at:?} took a key"));
        }
    }
    live_stops
}

#[gpui_kit::test]
fn every_feature_switch_that_is_off_keeps_what_it_governs_on_the_page_and_inert(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let mut pages = vec![
        text_items(cx, LibraryKind::Quicklinks),
        text_items(cx, LibraryKind::Snippets),
        general_page(cx),
    ];
    pages.extend(launcher_pages(cx));
    pages.extend(clipboard_pages(cx));
    pages.extend(islandcast_pages(cx));
    assert_eq!(pages.len(), 28, "every feature switch is walked");
    let mut took_keys = Vec::new();
    let mut took_clicks = Vec::new();
    // Outside the count above, so the count stays the one other switches change.
    pages.push(transcription_page(cx));

    for off in pages {
        let Off {
            page,
            window,
            asked,
            switch,
            governed,
        } = off;
        for control in governed {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let found = window.try_find(control.clone());
                assert!(
                    found.is_some_and(|element| dimmed(&element)),
                    "{page}: {control:?} is on the page and dimmed while {switch:?} is off"
                );
                window.click(control.clone(), cx);
            })
            .expect("the page is open");
            assert_eq!(
                asked.get(),
                0,
                "{page}: {control:?} takes no click while {switch:?} is off"
            );
        }
        for control in clicks_reach_nothing(cx, window, &asked) {
            took_clicks.push(format!("{page} ({switch:?} off): {control}"));
        }
        for stop in keys_reach_nothing(cx, window, &asked) {
            took_keys.push(format!("{page} ({switch:?} off): {stop}"));
        }
        // A picker takes its choice from the keyboard; a switch ignores the keys.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(switch.clone(), cx);
            window.press("down", cx);
            window.press("enter", cx);
        })
        .expect("the page is open");
        assert!(asked.get() > 0, "{page}: {switch:?} stays live");
    }
    assert!(
        took_clicks.is_empty(),
        "dimmed controls took clicks:\n{}",
        took_clicks.join("\n")
    );
    assert!(
        took_keys.is_empty(),
        "dimmed controls took keys:\n{}",
        took_keys.join("\n")
    );
}
