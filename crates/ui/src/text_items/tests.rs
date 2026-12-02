// Ported from Tinycast, Tests/QuicklinkCoordinatorTests.swift and Tests/SnippetsTests.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
use islandcast_core::text_items::placeholders::{Argument, Arguments};

use super::{Dispatch, Library, Page, Request, Screen, TextItems, editor::Editor};
use crate::images::Images;

pub(super) fn open(
    screen: Screen,
    cx: &mut TestAppContext,
) -> (
    AnyWindowHandle,
    Entity<TextItems>,
    Rc<RefCell<Vec<Request>>>,
) {
    cx.update(gpui_kit::init);
    let events = Rc::new(RefCell::new(Vec::new()));
    let dispatch: Dispatch = {
        let events = events.clone();
        Rc::new(move |request, _| events.borrow_mut().push(request))
    };
    let (window, view) = cx
        .update(|cx| {
            let library = cx.new(|_| Library::default());
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| TextItems::new(screen, library, dispatch, Images::none(), window, cx))
            })
        })
        .expect("the text items view opens");
    (window, view, events)
}

#[gpui_kit::test]
fn an_argument_prompt_submits_the_typed_value_for_the_named_field(cx: &mut TestAppContext) {
    let (window, _, events) = open(
        Screen::Arguments(
            "Planet search".into(),
            vec![Argument {
                name: "Planet".into(),
                options: vec![],
                default: None,
                required: true,
            }],
            Arguments::new(),
            "Open Quicklink",
        ),
        cx,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("Saturn", cx);
        window.press("enter", cx);
    })
    .expect("the prompt is open");
    let events = events.borrow();
    let [Request::Submit(values)] = events.as_slice() else {
        panic!("one answer should be sent");
    };
    assert_eq!(values.get("Planet").map(String::as_str), Some("Saturn"));
}

#[gpui_kit::test]
fn a_quicklink_editor_keeps_its_draft_after_a_failed_save(cx: &mut TestAppContext) {
    let (window, view, events) = open(Screen::EditLink(None), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("https://example.com", cx);
        let Page::Edit(Editor::Link { name, .. }) = &view.read(cx).page else {
            panic!("the quicklink editor is open");
        };
        let name = name.clone();
        name.update(cx, |input, cx| input.focus(window, cx));
        window.input("Example", cx);
        window.render_frame(cx);
        window.click("save-text-item", cx);
        view.update(cx, |view, cx| view.set_error("Could not save.".into(), cx));
        window.render_frame(cx);
        window.click("save-text-item", cx);
    })
    .expect("the editor is open");
    let events = events.borrow();
    let [
        Request::SaveLink(None, before),
        Request::SaveLink(None, after),
    ] = events.as_slice()
    else {
        panic!("each save should send a new-link draft");
    };
    assert_eq!(before.link, "https://example.com");
    assert_eq!(before.name, "Example");
    assert_eq!(before, after);
}

#[gpui_kit::test]
fn snippet_argument_prompt_keeps_an_explicit_empty_value(cx: &mut TestAppContext) {
    let (window, _, events) = open(
        Screen::Arguments(
            "Meeting notes".into(),
            vec![Argument {
                name: "Attendees".into(),
                options: vec![],
                default: Some("Team".into()),
                required: false,
            }],
            Arguments::new(),
            "Paste Snippet",
        ),
        cx,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let select_all = if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        };
        window.press(select_all, cx);
        window.press("backspace", cx);
        window.press("enter", cx);
    })
    .expect("the prompt is open");
    let events = events.borrow();
    let [Request::Submit(values)] = events.as_slice() else {
        panic!("one answer should be sent");
    };
    assert_eq!(values.get("Attendees").map(String::as_str), Some(""));
}

/// Snippets saved in a fresh folder, which is removed again; the records stay usable.
fn saved_snippets(tag: &str, drafts: &[(&str, Option<&str>, bool)]) -> Vec<super::Item> {
    use islandcast_core::text_items::snippets;

    let folder = std::env::temp_dir().join(format!("islandcast-{tag}-{}", std::process::id()));
    let library = snippets::Snippets::open(&folder).expect("a fresh snippet folder");
    let items = drafts
        .iter()
        .map(|&(name, keyword, pinned)| {
            let snippet = library
                .create(&snippets::Draft {
                    name: name.into(),
                    keyword: keyword.map(str::to_owned),
                    body: "Best regards".into(),
                    pinned,
                    ..snippets::Draft::default()
                })
                .expect("a snippet in a fresh folder");
            super::Item::Snippet(snippet)
        })
        .collect();
    std::fs::remove_dir_all(&folder).expect("remove the test folder");
    items
}

#[test]
fn a_launcher_snippet_is_found_by_its_keyword_and_return_pastes_it() {
    use islandcast_core::launcher::index::{Index, Kind};
    use islandcast_core::launcher::palette::{Environment, Palette};

    let items = saved_snippets(
        "launcher-snippet",
        &[("Email signature", Some("zqx"), false)],
    );
    let mut palette = Palette::new(Index::new(Vec::new(), Vec::new()));
    palette.index.replace_kind(
        Kind::Snippet,
        items.iter().map(super::Item::entry).collect(),
    );
    palette.set_query("zqx");
    let running = Default::default();
    let environment = Environment {
        now: 0.0,
        running: &running,
        version: "1.0",
    };
    let found = palette
        .selected_entry(environment)
        .map(|entry| entry.name.clone());
    assert_eq!(found.as_deref(), Some("Email signature"));
    let screen = palette.screen(environment);
    assert_eq!(
        screen.primary_action_title(&palette.index, palette.selection(&screen)),
        "Paste Snippet"
    );
}

#[test]
fn settings_lists_snippets_by_name_while_the_browser_keeps_pins_first() {
    let library = super::Library {
        snippets: saved_snippets(
            "settings-order",
            &[("beta", None, true), ("Alpha", None, false)],
        ),
        ..super::Library::default()
    };
    let settings: Vec<_> = library
        .settings_items(super::LibraryKind::Snippets)
        .into_iter()
        .map(super::Item::name)
        .collect();
    assert_eq!(settings, ["Alpha", "beta"]);
    let browser: Vec<_> = library
        .items(super::LibraryKind::Snippets)
        .iter()
        .map(super::Item::name)
        .collect();
    assert_eq!(browser, ["beta", "Alpha"]);
}

#[gpui_kit::test]
fn snippet_choice_clamps_its_default_and_accepts_a_dropdown_selection(cx: &mut TestAppContext) {
    let (window, _, events) = open(
        Screen::Arguments(
            "Status".into(),
            vec![Argument {
                name: "Mood".into(),
                options: vec!["calm".into(), "busy".into()],
                default: Some("undeclared".into()),
                required: true,
            }],
            Arguments::new(),
            "Paste Snippet",
        ),
        cx,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("arbitrary text", cx);
        window.press("enter", cx);
        window.click("argument-options-Mood", cx);
        assert!(window.within("popup-menu").find(1usize).visible());
        window.within("popup-menu").click(1usize, cx);
        window.click("submit-arguments", cx);
    })
    .expect("the prompt is open");
    let events = events.borrow();
    let [Request::Submit(initial), Request::Submit(changed)] = events.as_slice() else {
        panic!("both submissions should be sent");
    };
    assert_eq!(initial.get("Mood").map(String::as_str), Some("calm"));
    assert_eq!(changed.get("Mood").map(String::as_str), Some("busy"));
}

#[gpui_kit::test]
fn return_while_composing_stays_with_the_input_method(cx: &mut TestAppContext) {
    use gpui_kit::EntityInputHandler;

    let planet = Argument {
        name: "Planet".into(),
        options: vec![],
        default: None,
        required: true,
    };
    let (window, view, events) = open(
        Screen::Arguments(
            "Planet search".into(),
            vec![planet.clone()],
            Arguments::new(),
            "Open Quicklink",
        ),
        cx,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let Page::Arguments(_, fields, _) = &view.read(cx).page else {
            panic!("the prompt is open");
        };
        let input = super::editor::first_field_of(fields, &[planet]).expect("the field");
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "ka", None, window, cx)
        });
        window.press("enter", cx);
    })
    .expect("the prompt is open");
    assert!(
        events.borrow().is_empty(),
        "Return confirms the candidate only"
    );
}

#[gpui_kit::test]
fn the_browser_highlight_follows_a_snippet_the_library_moves(cx: &mut TestAppContext) {
    let mut items = saved_snippets(
        "browser-follow",
        &[
            ("Alpha", None, false),
            ("Beta", None, false),
            ("Gamma", None, false),
        ],
    );
    let (window, view, events) = open(Screen::Browse(super::LibraryKind::Snippets), cx);
    let library = cx.update(|cx| view.read(cx).library.clone());
    let publish = |items: Vec<super::Item>, cx: &mut TestAppContext| {
        library.update(cx, |library, cx| {
            library.snippets = items;
            cx.notify();
        });
    };
    publish(items.clone(), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("down", cx);
        window.press("down", cx);
    })
    .expect("the browser is open");
    // Pinning Gamma moves it to the top, as the app republishes pins first.
    items.rotate_right(1);
    publish(items, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .expect("the browser is open");
    let events = events.borrow();
    let [Request::Item(item, _)] = events.as_slice() else {
        panic!("Return should act on one row");
    };
    assert_eq!(item.name(), "Gamma");
}

#[gpui_kit::test]
fn a_snippet_created_from_a_selection_saves_that_text(cx: &mut TestAppContext) {
    let (window, view, events) = open(Screen::CreateSnippet("Kind regards,\nAda".into()), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let Page::Edit(Editor::Snippet { name, .. }) = &view.read(cx).page else {
            panic!("the snippet editor is open");
        };
        let name = name.clone();
        name.update(cx, |input, cx| input.focus(window, cx));
        window.input("Sign-off", cx);
        window.press("cmd-enter", cx);
    })
    .expect("the editor is open");
    let events = events.borrow();
    let [Request::SaveSnippet(None, draft), ..] = events.as_slice() else {
        panic!(
            "the new snippet should be saved, got {} requests",
            events.len()
        );
    };
    assert_eq!(draft.body, "Kind regards,\nAda");
}

#[gpui_kit::test]
fn a_quicklink_choice_starts_blank(cx: &mut TestAppContext) {
    let (window, _, events) = open(
        Screen::Arguments(
            "Status".into(),
            vec![Argument {
                name: "Mood".into(),
                options: vec!["calm".into(), "busy".into()],
                default: None,
                required: true,
            }],
            Arguments::new(),
            "Open Quicklink",
        ),
        cx,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .expect("the prompt is open");
    let events = events.borrow();
    let [Request::Submit(values)] = events.as_slice() else {
        panic!("one answer should be sent");
    };
    assert_eq!(values.get("Mood").map(String::as_str), Some(""));
}
