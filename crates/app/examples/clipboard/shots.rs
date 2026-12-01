//! The clipboard's screens for the shots example: the History screen in the launcher, the notice
//! under the island and the two Settings pages. Every sample is made up.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyView, App, AppContext, Entity, HeadlessAppContext, Window};
use islandcast::images;
use islandcast_core::clipboard::{
    Calendar, Command, CommandSettings, Content, Details, Entry, EntryId, FileKind, Settings,
    Shortcut, Switch,
};
use islandcast_core::settings::tab::Tab;
use islandcast_mac::clipboard as mac;
use islandcast_ui::clipboard::notice::{Notice, SIZE as NOTICE, Tone};
use islandcast_ui::clipboard::{History, Inspection, Presented, Request};
use islandcast_ui::island::{Morph, Outline};
use islandcast_ui::settings::clipboard::{Excluded, Kind, Page, Values};
use islandcast_ui::settings::{Settings as SettingsView, WINDOW};

use super::{PILL, SETTINGS_STAGE, STAGE, Stage, capture, choose_tab, launcher, options, palette};

const HOUR: i64 = 3_600_000;
/// A fixed moment, so the sections never depend on the day the shots are taken.
const NOW: i64 = 1_700_000_000_000;

fn entry(number: i64, content: Content, age: i64, source: &str, pinned: bool) -> Entry {
    Entry {
        id: EntryId::detached(number),
        content,
        copied_at: NOW - age,
        source: Some(source.to_owned()),
        pinned_at: pinned.then_some(NOW - age),
    }
}

fn samples() -> Vec<Entry> {
    let text = |text: &str| Content::Text(text.to_owned());
    vec![
        entry(
            1,
            text("hello@example.com"),
            50 * HOUR,
            "com.apple.mail",
            true,
        ),
        entry(
            2,
            text(
                "The quick brown fox jumps over the lazy dog.\n\nPack my box with five dozen \
                 liquor jugs, then check the list twice.",
            ),
            HOUR / 6,
            "com.apple.Notes",
            false,
        ),
        entry(
            3,
            Content::Image("sample.png".into()),
            HOUR / 2,
            "com.apple.Preview",
            false,
        ),
        entry(
            4,
            text("https://example.com/articles/42"),
            HOUR,
            "com.apple.Safari",
            false,
        ),
        entry(5, text("#4F46E5"), 2 * HOUR, "com.apple.Notes", false),
        entry(
            6,
            Content::File("/Users/sam/Documents/Quarterly plan.pdf".into()),
            26 * HOUR,
            "com.apple.finder",
            false,
        ),
        entry(
            7,
            text("cargo test --workspace"),
            30 * HOUR,
            "com.apple.Terminal",
            false,
        ),
        entry(
            8,
            text("Meeting moved to Thursday at 10:00"),
            80 * HOUR,
            "com.apple.mail",
            false,
        ),
    ]
}

fn calendar() -> Calendar {
    Calendar {
        today: NOW - 6 * HOUR,
        yesterday: NOW - 30 * HOUR,
        this_week: NOW - 72 * HOUR,
        this_month: NOW - 400 * HOUR,
    }
}

fn details(entry: &Entry) -> Inspection {
    let mut details = Details {
        source: Some(
            match entry.source.as_deref() {
                Some("com.apple.mail") => "Mail",
                Some("com.apple.Safari") => "Safari",
                Some("com.apple.Preview") => "Preview",
                Some("com.apple.finder") => "Finder",
                Some("com.apple.Terminal") => "Terminal",
                _ => "Notes",
            }
            .to_owned(),
        ),
        home: "/Users/sam".to_owned(),
        copied: "14 November 2023 at 22:13".to_owned(),
        ..Details::default()
    };
    let mut is_missing = false;
    match &entry.content {
        Content::Text(_) => {}
        Content::Image(_) => {
            details.pixel_size = Some((2_000, 1_280));
            details.file_bytes = Some(184_320);
        }
        Content::File(_) => {
            details.file_kind = FileKind::Pdf;
            details.type_name = Some("PDF document".to_owned());
            is_missing = true;
        }
    }
    Inspection {
        details,
        source_icon: None,
        is_missing,
    }
}

/// The History screen over made-up entries, answering its own requests the way the app would.
fn history(cx: &mut HeadlessAppContext, folder: &Path) {
    let scene = launcher(cx, palette());
    let (window, morph, view) = (scene.window, scene.morph, scene.view);
    // A picture this example drew itself stands in for a copied image.
    let picture = std::fs::read(folder.join("01-pill.png")).unwrap_or_default();
    let screen: Entity<History> = cx
        .update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.present(window, cx));
            morph.update(cx, |morph, cx| morph.open(cx));
            let screen = cx.new(|cx| History::new(images(), mac::file_kind, window, cx));
            cx.subscribe(&screen, move |screen, request: &Request, cx| {
                let entries = samples();
                match request {
                    Request::Search { query, .. } => {
                        let query = query.to_lowercase();
                        let found: Vec<Entry> = entries
                            .into_iter()
                            .filter(|entry| match &entry.content {
                                Content::Text(text) => text.to_lowercase().contains(&query),
                                Content::File(path) | Content::Image(path) => {
                                    path.to_string_lossy().to_lowercase().contains(&query)
                                }
                            })
                            .collect();
                        let landing = found
                            .iter()
                            .find(|entry| entry.pinned_at.is_none())
                            .map(|entry| entry.id);
                        screen.update(cx, |screen, cx| {
                            screen.set_results(found, landing, calendar(), cx);
                        });
                    }
                    Request::Inspect(id) => {
                        let Some(entry) = entries.iter().find(|entry| entry.id == *id) else {
                            return;
                        };
                        let (id, picture) = (*id, picture.clone());
                        let is_image = matches!(entry.content, Content::Image(_));
                        screen.update(cx, |screen, cx| {
                            screen.set_inspection(id, details(entry), cx);
                            if is_image {
                                screen.set_preview(id, picture, cx);
                            }
                        });
                    }
                    Request::Thumbnails(ids) => {
                        for id in ids {
                            let picture = picture.clone();
                            screen.update(cx, |screen, cx| screen.set_thumbnail(*id, picture, cx));
                        }
                    }
                    _ => {}
                }
            })
            .detach();
            let presented = Presented {
                target: Some("Notes".to_owned()),
                ..Presented::default()
            };
            screen.update(cx, |screen, cx| screen.present(presented, window, cx));
            let page: AnyView = screen.clone().into();
            view.update(cx, |view, cx| view.show_page(page, cx));
            screen
        })
        .expect("the window is open");
    cx.advance_clock(Duration::from_millis(500));

    let act = |cx: &mut HeadlessAppContext, name: &str, act: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(window, |_, window, cx| act(window, cx))
            .expect("the window is open");
        capture(cx, window, folder, name);
    };
    act(cx, "clipboard-01-history.png", &|_, _| {});
    act(cx, "clipboard-02-image.png", &|window, cx| {
        window.press("down", cx);
    });
    act(cx, "clipboard-03-colour.png", &|window, cx| {
        window.press("down", cx);
        window.press("down", cx);
    });
    act(cx, "clipboard-04-missing-file.png", &|window, cx| {
        window.press("down", cx);
    });
    act(cx, "clipboard-05-actions.png", &|window, cx| {
        window.press("up", cx);
        window.press("up", cx);
        window.press("up", cx);
        window.press("up", cx);
        window.press("cmd-k", cx);
    });
    act(cx, "clipboard-06-filter.png", &|window, cx| {
        window.press("escape", cx);
        window.press("cmd-p", cx);
    });
    act(cx, "clipboard-07-edit.png", &|window, cx| {
        window.press("escape", cx);
        screen.update(cx, |screen, cx| {
            if let Some(id) = screen.selected() {
                screen.edit(id, window, cx);
            }
        });
    });
    act(cx, "clipboard-08-delete-all.png", &|window, cx| {
        window.press("escape", cx);
        window.press("ctrl-shift-x", cx);
    });
    act(cx, "clipboard-09-search.png", &|window, cx| {
        window.press("escape", cx);
        window.input("example", cx);
    });
    act(cx, "clipboard-10-empty.png", &|window, cx| {
        window.input("zzqqx", cx);
    });
}

fn notice(cx: &mut HeadlessAppContext, folder: &Path) {
    for (name, message, tone) in [
        ("clipboard-11-notice.png", "Copied path", Tone::Info),
        (
            "clipboard-12-notice-failed.png",
            "Allow Accessibility access to paste.",
            Tone::Danger,
        ),
    ] {
        let (window, _) = cx
            .update(|cx| {
                gpui_kit::open_window(options(STAGE), cx, move |_, cx| {
                    let notice = cx.new(|cx| {
                        let mut notice = Notice::new(images());
                        notice.show(message, tone, cx);
                        notice
                    });
                    cx.new(|_| Stage {
                        size: STAGE,
                        outline: Rc::new(Cell::new(Outline {
                            x: 0.0,
                            y: 0.0,
                            width: NOTICE.0,
                            height: NOTICE.1,
                            radius: NOTICE.1 / 2.0,
                        })),
                        surface: notice.into(),
                        surface_size: NOTICE,
                    })
                })
            })
            .expect("the stage opens");
        cx.simulate_window_scale_factor_change(window, 2.0);
        capture(cx, window, folder, name);
    }
}

fn values() -> Values {
    let mut settings = Settings::default();
    settings.switches.extend(Switch::CLIPBOARD);
    settings.switches.extend(Switch::FINDER);
    settings.commands.insert(
        Command::History,
        CommandSettings {
            alias: "ch".to_owned(),
            // ⌥⌘V.
            shortcut: Some(Shortcut {
                key_code: 9,
                modifiers: 0x0100 | 0x0800,
            }),
            show_in_launcher: true,
        },
    );
    let excluded: Vec<Excluded> = [
        (
            "com.apple.Passwords",
            "Passwords",
            "/System/Applications/Passwords.app",
        ),
        (
            "com.apple.Terminal",
            "Terminal",
            "/System/Applications/Utilities/Terminal.app",
        ),
    ]
    .into_iter()
    .map(|(bundle_id, name, path)| Excluded {
        bundle_id: bundle_id.to_owned(),
        name: name.to_owned(),
        path: Some(path.to_owned()),
    })
    .collect();
    settings
        .excluded_apps
        .extend(excluded.iter().map(|app| app.bundle_id.clone()));
    Values {
        settings,
        excluded,
        refused: [Command::CopyPath].into(),
        is_trusted: false,
    }
}

/// The two Settings pages, with history on and off.
fn settings(cx: &mut HeadlessAppContext, folder: &Path) {
    let slot = Rc::new(Cell::new(None));
    let (window, _) = cx
        .update(|cx| {
            let slot = slot.clone();
            gpui_kit::open_window(options(SETTINGS_STAGE), cx, move |window, cx| {
                let outline = Rc::new(Cell::new(Outline {
                    x: (WINDOW.0 - PILL.0) / 2.0,
                    y: 0.0,
                    width: PILL.0,
                    height: PILL.1,
                    radius: PILL.1 / 2.0,
                }));
                let mut page = |kind| cx.new(|cx| Page::new(kind, values(), images(), window, cx));
                let (history, files) = (page(Kind::History), page(Kind::Files));
                let panes = vec![
                    (Tab::Clipboard, history.clone().into()),
                    (Tab::ClipboardFiles, files.into()),
                ];
                let view = cx.new(|cx| SettingsView::new(panes, images(), window, cx));
                let report = outline.clone();
                let morph = cx.new(|_| {
                    Morph::new(
                        view.into(),
                        PILL,
                        WINDOW,
                        move |outline, _: &mut App| report.set(outline),
                        |_| {},
                    )
                });
                slot.set(Some((morph.clone(), history)));
                cx.new(|_| Stage {
                    size: SETTINGS_STAGE,
                    outline,
                    surface: morph.into(),
                    surface_size: WINDOW,
                })
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    let (morph, history): (Entity<Morph>, Entity<Page>) = slot.take().expect("the views exist");
    cx.update_window(window, |_, _, cx| {
        morph.update(cx, |morph, cx| morph.open(cx))
    })
    .expect("the window is open");
    cx.advance_clock(Duration::from_millis(400));

    let act = |cx: &mut HeadlessAppContext, name: &str, act: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(window, |_, window, cx| act(window, cx))
            .expect("the window is open");
        capture(cx, window, folder, name);
    };
    act(cx, "clipboard-13-settings.png", &|window, cx| {
        choose_tab(window, cx, "clipboard");
    });
    act(cx, "clipboard-14-settings-recording.png", &|window, cx| {
        window.click(("record-shortcut", Command::History as usize), cx);
    });
    act(cx, "clipboard-15-settings-clear.png", &|window, cx| {
        history.update(cx, |page, cx| page.stop_recording(cx));
        window.click("clear-history", cx);
    });
    act(cx, "clipboard-16-settings-off.png", &|window, cx| {
        window.press("escape", cx);
        let mut values = values();
        values.settings.history_enabled = false;
        history.update(cx, |page, cx| page.set_values(values, window, cx));
    });
    act(cx, "clipboard-17-settings-files.png", &|window, cx| {
        choose_tab(window, cx, "clipboard-files");
    });
}

pub fn shots(cx: &mut HeadlessAppContext, folder: &Path) {
    history(cx, folder);
    notice(cx, folder);
    settings(cx, folder);
}
