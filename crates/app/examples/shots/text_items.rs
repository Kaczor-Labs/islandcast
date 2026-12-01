use std::rc::Rc;

use gpui_kit::{
    AnyView, AnyWindowHandle, App, AppContext, Entity, HeadlessAppContext, Window,
    test::TestWindowExt,
};
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::settings::tab::Tab;
use islandcast_core::text_items::{
    placeholders::Arguments,
    quicklinks::{self, Quicklinks},
    snippets::{self, Snippets},
};
use islandcast_ui::settings::text_items::TextItemsSettings;
use islandcast_ui::text_items::{Item, Library, LibraryKind, Screen, TextItems};

use super::{capture, images};
use islandcast_ui::launcher::Launcher;
use std::path::Path;

fn library(cx: &mut App) -> Entity<Library> {
    let directory = tempfile::tempdir().expect("sample storage");
    let mut quicklinks = Quicklinks::open(directory.path()).expect("sample quicklinks");
    let quicklinks = quicklinks
        .create(
            &quicklinks::Draft {
                name: "Look Up a Planet".into(),
                link: "https://example.com/search?q={argument name=\"Planet\"}".into(),
                pinned: true,
                ..Default::default()
            },
            1_767_225_600_000,
        )
        .expect("sample quicklink");
    let snippets = Snippets::open(&directory.path().join("Snippets")).expect("sample snippets");
    let snippets = snippets
        .create(&snippets::Draft {
            name: "Meeting Notes".into(),
            keyword: Some("!meeting".into()),
            body:
                "# Meeting Notes — {date}\n\nAttendees: {argument name=\"Attendees\"}\n\n{cursor}"
                    .into(),
            ..Default::default()
        })
        .expect("sample snippet");
    cx.new(|_| Library {
        links: vec![Item::Link(quicklinks)],
        snippets: vec![Item::Snippet(snippets)],
        quicklinks: quicklinks::Preferences {
            enabled: true,
            ..Default::default()
        },
        snippets_enabled: true,
        snippets_in_launcher: true,
        needs_accessibility: true,
        snippet_folder: Path::new("~/Library/Application Support/Islandcast/Snippets").into(),
        ..Default::default()
    })
}

pub(super) fn panes(window: &mut Window, cx: &mut App) -> Vec<(Tab, AnyView)> {
    let library = library(cx);
    [
        (Tab::Quicklinks, LibraryKind::Quicklinks),
        (Tab::Snippets, LibraryKind::Snippets),
    ]
    .into_iter()
    .map(|(tab, kind)| {
        let view = cx.new(|cx| {
            TextItemsSettings::new(
                kind,
                library.clone(),
                Rc::new(|_, _| {}),
                images(),
                window,
                cx,
            )
        });
        (tab, view.into())
    })
    .collect()
}

pub(super) fn launcher(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    launcher: &Entity<Launcher>,
    folder: &Path,
) {
    let library = cx.update(library);
    let screens = cx.update(|cx| {
        let demo = library.read(cx);
        let Item::Link(link) = &demo.links[0] else {
            unreachable!()
        };
        let Item::Snippet(snippet) = &demo.snippets[0] else {
            unreachable!()
        };
        let snippet_arguments = snippets::Snapshot {
            records: vec![snippet.clone()],
            ..Default::default()
        };
        let prepared = snippet_arguments
            .prepare(
                &snippet.id,
                islandcast_core::text_items::placeholders::TextContext::default(),
                islandcast_mac::text_items::Clock::at_unix_seconds(1_767_225_600.0),
            )
            .expect("sample snippet expands");
        [
            (
                "20-quicklinks-browser.png",
                Screen::Browse(LibraryKind::Quicklinks),
            ),
            (
                "21-quicklink-editor.png",
                Screen::EditLink(Some(link.clone())),
            ),
            (
                "22-quicklink-arguments.png",
                Screen::Arguments(
                    link.draft.name.clone(),
                    link.template().arguments(),
                    Arguments::new(),
                    "Open Quicklink",
                ),
            ),
            (
                "23-snippets-browser.png",
                Screen::Browse(LibraryKind::Snippets),
            ),
            (
                "24-snippet-editor.png",
                Screen::EditSnippet(Some(snippet.clone())),
            ),
            (
                "25-delete-snippet.png",
                Screen::Confirm(
                    "Delete “Meeting Notes”?".into(),
                    "This action cannot be undone.".into(),
                    "Delete",
                ),
            ),
            ("26-create-quicklink.png", Screen::EditLink(None)),
            ("27-create-snippet.png", Screen::EditSnippet(None)),
            (
                "28-snippet-arguments.png",
                Screen::Arguments(
                    snippet.draft.name.clone(),
                    prepared.missing_arguments(&Arguments::new()),
                    Arguments::new(),
                    "Paste Snippet",
                ),
            ),
        ]
    });
    for (name, screen) in screens {
        cx.update_window(window, |_, window, cx| {
            let view = cx.new(|cx| {
                TextItems::new(
                    screen,
                    library.clone(),
                    Rc::new(|_, _| {}),
                    images(),
                    window,
                    cx,
                )
            });
            launcher.update(cx, |launcher, cx| {
                launcher.set_text_items(Some(view), window, cx)
            });
        })
        .expect("the scene is open");
        capture(cx, window, folder, name);
        if name == "20-quicklinks-browser.png" {
            cx.update_window(window, |_, window, cx| window.press("cmd-k", cx))
                .expect("the browser is open");
            capture(cx, window, folder, "29-quicklink-actions.png");
        }
    }
    cx.update_window(window, |_, window, cx| {
        launcher.update(cx, |launcher, cx| launcher.set_text_items(None, window, cx));
    })
    .expect("the scene is open");
    let samples = cx.update(|cx| {
        let demo = library.read(cx);
        [
            (&demo.links[0], Kind::Quicklink),
            (&demo.snippets[0], Kind::Snippet),
        ]
        .map(|(row, kind)| {
            let mut entry = Entry::new(row.key(), row.name(), kind);
            entry.subtitle = row.detail().map(str::to_owned);
            entry.text_item_menu = Some(row.menu(false));
            (kind, entry)
        })
    });
    cx.update_window(window, |_, window, cx| {
        launcher.update(cx, |launcher, cx| {
            for (kind, entry) in samples {
                launcher.palette_mut().index.replace_kind(kind, vec![entry]);
            }
            launcher.present(window, cx);
        });
        window.render_frame(cx);
        window.input("planet", cx);
    })
    .expect("the launcher is open");
    capture(cx, window, folder, "30-quicklink-root.png");
    cx.update_window(window, |_, window, cx| {
        launcher.update(cx, |launcher, cx| launcher.present(window, cx));
        window.render_frame(cx);
        window.input("meeting notes", cx);
    })
    .expect("the launcher is open");
    capture(cx, window, folder, "31-snippet-root.png");
    cx.update_window(window, |_, window, cx| {
        launcher.update(cx, |launcher, cx| {
            for kind in [Kind::Quicklink, Kind::Snippet] {
                launcher.palette_mut().index.replace_kind(kind, vec![]);
            }
            launcher.present(window, cx);
        });
    })
    .expect("the launcher is open");
}
